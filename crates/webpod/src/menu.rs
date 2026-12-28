//! The main menu: standard macOS items plus web navigation.

use crate::ui::{self, mtm, ns};
use crate::web;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{sel, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};

pub struct Menus {
    pub main: Retained<NSMenu>,
    pub app: Retained<NSMenu>,
    pub file: Retained<NSMenu>,
    pub view: Retained<NSMenu>,
}

/// A menu item that sends `action` down the responder chain.
pub fn standard(menu: &NSMenu, title: &str, key: &str, action: Sel) -> Retained<NSMenuItem> {
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm()), &ns(title), Some(action), &ns(key)) };
    menu.addItem(&item);
    item
}

/// A menu item that runs a closure.
pub fn item(menu: &NSMenu, title: &str, key: &str, f: impl Fn() + 'static) -> Retained<NSMenuItem> {
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm()), &ns(title), None, &ns(key)) };
    ui::on(&*item, move |_| f());
    menu.addItem(&item);
    item
}

pub fn separator(menu: &NSMenu) {
    menu.addItem(&NSMenuItem::separatorItem(mtm()));
}

pub fn submenu(main: &NSMenu, title: &str) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm()), &ns(title));
    let holder = NSMenuItem::new(mtm());
    holder.setSubmenu(Some(&menu));
    main.addItem(&holder);
    menu
}

fn zoom(factor: f64) {
    if let Some(view) = web::current() {
        unsafe { view.setPageZoom(if factor == 0.0 { 1.0 } else { (view.pageZoom() * factor).clamp(0.5, 3.0) }) };
    }
}

/// Build and install the menu bar. `settings` opens settings (in a Pod: the Hub's).
pub fn install(app_name: &str, settings: impl Fn() + 'static) -> Menus {
    let app = NSApplication::sharedApplication(mtm());
    let main = NSMenu::new(mtm());

    let app_menu = submenu(&main, app_name);
    standard(&app_menu, &format!("About {app_name}"), "", sel!(orderFrontStandardAboutPanel:));
    separator(&app_menu);
    item(&app_menu, "Settings…", ",", settings);
    separator(&app_menu);
    standard(&app_menu, &format!("Hide {app_name}"), "h", sel!(hide:));
    standard(&app_menu, "Hide Others", "h", sel!(hideOtherApplications:))
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    standard(&app_menu, "Show All", "", sel!(unhideAllApplications:));
    separator(&app_menu);
    standard(&app_menu, &format!("Quit {app_name}"), "q", sel!(terminate:));

    let file = submenu(&main, "File");
    standard(&file, "Close Window", "w", sel!(performClose:));

    let edit = submenu(&main, "Edit");
    standard(&edit, "Undo", "z", sel!(undo:));
    standard(&edit, "Redo", "Z", sel!(redo:));
    separator(&edit);
    standard(&edit, "Cut", "x", sel!(cut:));
    standard(&edit, "Copy", "c", sel!(copy:));
    standard(&edit, "Paste", "v", sel!(paste:));
    standard(&edit, "Paste and Match Style", "V", sel!(pasteAsPlainText:));
    standard(&edit, "Select All", "a", sel!(selectAll:));

    let view = submenu(&main, "View");
    item(&view, "Reload Page", "r", || drop(web::current().map(|v| unsafe { v.reload() })));
    item(&view, "Back", "[", || drop(web::current().map(|v| unsafe { v.goBack() })));
    item(&view, "Forward", "]", || drop(web::current().map(|v| unsafe { v.goForward() })));
    separator(&view);
    item(&view, "Actual Size", "0", || zoom(0.0));
    item(&view, "Zoom In", "+", || zoom(1.1));
    item(&view, "Zoom Out", "-", || zoom(1.0 / 1.1));
    separator(&view);
    standard(&view, "Enter Full Screen", "f", sel!(toggleFullScreen:))
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);

    let window = submenu(&main, "Window");
    standard(&window, "Minimize", "m", sel!(performMiniaturize:));
    standard(&window, "Zoom", "", sel!(performZoom:));
    separator(&window);
    standard(&window, "Bring All to Front", "", sel!(arrangeInFront:));

    let help = submenu(&main, "Help");
    item(&help, "WebPod Help", "?", || ui::open_url(webpod_core::REPO_URL));

    app.setMainMenu(Some(&main));
    app.setWindowsMenu(Some(&window));
    Menus { main, app: app_menu, file, view }
}
