//! The Settings window: native toolbar-style panes, declared as rows bound to
//! setting keys.

use crate::{hub, state, ui, updates};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use serde_json::{json, Value};
use std::cell::RefCell;
use webpod_core::profile;

const PANE_WIDTH: f64 = 820.0;
const SIZE_WIDTH: f64 = 72.0;

thread_local! {
    static WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
}

fn apply(key: &str, value: Value) {
    let result = state::with(|a| a.store.settings.set(key, value).and_then(|()| a.store.save_settings()));
    if let Err(e) = result {
        ui::alert("Could not save the setting", &e.to_string());
    }
    hub::settings_changed();
}

/// Change one setting, save, and re-apply settings across the Hub.
///
/// While the Hub is locked with Touch ID, changing the lock itself (turning it
/// off, or changing how soon it locks again) asks for Touch ID first.
pub fn set(key: &str, value: Value) {
    let guarded = matches!(key, "lock_hub" | "relock_minutes") && state::with(|a| a.store.settings.lock_hub);
    if !guarded {
        return apply(key, value);
    }
    let key = key.to_string();
    crate::auth::authenticate("change WebPod’s lock settings", move |ok| {
        if ok {
            apply(&key, value.clone());
        } else if WINDOW.with(|w| w.borrow().is_some()) {
            show(); // put the control back to the saved value
        }
    });
}

fn get(key: &str) -> Value {
    state::with(|a| a.store.settings.get(key))
}

use ui::{sp, Row};

fn row(label: &str, control: Retained<NSView>) -> Row {
    (label.to_string(), control)
}

fn toggle(label: &str, key: &'static str, title: &str) -> Row {
    row(label, ui::view(&*ui::checkbox(title, get(key) == true, move |on| set(key, on.into()))))
}

fn choice(label: &str, key: &'static str, options: &[(&str, Value)]) -> Row {
    let current = get(key);
    let titles: Vec<&str> = options.iter().map(|o| o.0).collect();
    let values: Vec<Value> = options.iter().map(|o| o.1.clone()).collect();
    let selected = values.iter().position(|v| *v == current).unwrap_or(0);
    row(label, ui::view(&*ui::popup(&titles, selected, move |i| set(key, values[i].clone()))))
}

fn note(text: &str) -> Row {
    row("", ui::view(&*ui::note(text)))
}

fn button(label: &str, title: &str, f: impl Fn() + 'static) -> Row {
    row(label, ui::view(&*ui::button(title, move |_| f())))
}

/// A pane: the shared form, centred in a pane of fixed width so every pane's
/// labels and controls start at the same place.
fn pane(sections: Vec<Vec<Row>>) -> Retained<NSView> {
    let form = ui::form(sections);
    let container = NSView::new(ui::mtm());
    form.setTranslatesAutoresizingMaskIntoConstraints(false);
    container.addSubview(&form);
    form.topAnchor().constraintEqualToAnchor_constant(&container.topAnchor(), sp::XXL).setActive(true);
    form.bottomAnchor().constraintEqualToAnchor_constant(&container.bottomAnchor(), -sp::XXL).setActive(true);
    form.centerXAnchor().constraintEqualToAnchor_constant(&container.centerXAnchor(), -sp::XXL).setActive(true);
    container
}

/// One form row per Pod: its name as the label, then its size on disk and Erase.
fn storage_rows() -> Vec<Row> {
    let paths = state::paths();
    let pods = state::with(|a| a.store.pods.clone());
    if pods.is_empty() {
        return vec![row("Pods:", ui::view(&*ui::secondary("No Pods yet")))];
    }
    let mut rows: Vec<Row> = pods
        .into_iter()
        .map(|pod| {
            let size = ui::label(&profile::format_size(profile::size(&paths, &pod.id)));
            ui::fix_size(&size, Some(SIZE_WIDTH), None);
            let label = format!("{}:", pod.name);
            let erase = ui::button("Erase…", move |_| {
                let id = pod.id.clone();
                let text = "This signs the Pod out and removes its cookies, storage and caches. The Pod itself stays.";
                ui::confirm_then(&format!("Erase the data of “{}”?", pod.name), text, "Erase", true, move || {
                    match profile::erase(&state::paths(), &id) {
                        Ok(()) => show(), // rebuild with fresh sizes
                        Err(e) => ui::alert("Could not erase", &e.to_string()),
                    }
                });
            });
            row(&label, ui::view(&*ui::hstack(&[ui::view(&*size), ui::view(&*erase)], sp::M)))
        })
        .collect();
    rows.push(note("Quit a Pod before erasing its data."));
    rows
}

fn panes() -> Vec<(&'static str, &'static str, Vec<Vec<Row>>)> {
    let minutes = |m: u32| json!(m);
    let paths = state::paths();
    let total: u64 = state::with(|a| a.store.pods.clone()).iter().map(|p| profile::size(&paths, &p.id)).sum();
    let source = {
        let field = ui::text_field(get("source_dir").as_str().unwrap_or(""), &updates::default_source_dir().to_string_lossy());
        ui::fix_size(&field, Some(ui::FORM_CONTROL_WIDTH), None);
        ui::on(&*field, |sender| {
            let text: Retained<NSString> = unsafe { objc2::msg_send![sender, stringValue] };
            set("source_dir", text.to_string().into());
        });
        ui::view(&*field)
    };
    let update_status = if updates::available() {
        "Updates are checked against WebPod’s signing key before they are installed."
    } else {
        "This build has no update key, so it cannot update itself. Release builds include one."
    };
    vec![
        ("General", "gearshape", vec![
            vec![
                toggle("Unified Mode:", "unified_mode", "Open Pods as tabs in this window"),
                note("When off, each Pod opens as its own app. A Pod stays signed in either way, so you can switch at any time."),
            ],
            vec![toggle("New Pods:", "open_after_create", "Open a Pod as soon as it is created")],
        ]),
        ("Pods", "square.grid.2x2", vec![
            vec![
                toggle("New Pods:", "default_notifications", "Show notifications"),
                toggle("", "default_keep_active", "Keep running in the background"),
                note("These apply to Pods you create from now on. To change an existing Pod, Control-click it in the sidebar and choose Edit."),
            ],
            vec![toggle("Pod windows:", "pod_toolbar", "Show the navigation toolbar")],
        ]),
        ("Appearance", "paintbrush", vec![
            vec![choice("Appearance:", "appearance", &[("Match System", json!("system")), ("Light", json!("light")), ("Dark", json!("dark"))])],
            vec![toggle("Sidebar:", "sidebar_badges", "Show unread counts")],
        ]),
        ("Notifications", "bell.badge", vec![
            vec![
                toggle("Notifications:", "notifications", "Allow Pods to show notifications"),
                toggle("", "notification_sound", "Play a sound"),
                note("macOS asks once per Pod whether it may show notifications."),
            ],
            vec![toggle("Dock:", "dock_badge", "Show unread counts on Dock icons")],
            vec![button("", "Open Notification Settings…", || ui::open_url("x-apple.systempreferences:com.apple.Notifications-Settings.extension"))],
        ]),
        ("Privacy", "hand.raised", vec![
            vec![toggle("Notifications:", "hide_notification_content", "Hide message text")],
            vec![
                toggle("Touch ID:", "lock_hub", "Require Touch ID to open WebPod"),
                choice("Require again:", "relock_minutes", &[("Immediately", minutes(0)), ("After 1 minute", minutes(1)), ("After 5 minutes", minutes(5)), ("After 15 minutes", minutes(15)), ("After 1 hour", minutes(60))]),
                note("To lock a single Pod, Control-click it in the sidebar and choose Edit. Without Touch ID, your login password is used."),
            ],
            vec![note("Every Pod has its own cookies and storage; nothing is shared between Pods. Links that leave a Pod’s website open in your browser.")],
        ]),
        ("Storage", "internaldrive", vec![
            vec![row("All website data:", ui::view(&*ui::label(&profile::format_size(total))))],
            storage_rows(),
            vec![button("Pod apps:", "Show in Finder", || ui::open_path(&state::paths().apps))],
        ]),
        ("Performance", "gauge.with.dots.needle.33percent", vec![
            vec![
                choice("Suspend idle tabs:", "suspend_minutes", &[("Never", minutes(0)), ("After 5 minutes", minutes(5)), ("After 15 minutes", minutes(15)), ("After 30 minutes", minutes(30)), ("After 1 hour", minutes(60))]),
                note("In Unified Mode, a tab loads the first time you open it. A suspended tab frees its memory and reloads, still signed in, when you return."),
            ],
            vec![note("Pods set to keep running in the background are never suspended. Change that per Pod: Control-click it in the sidebar and choose Edit.")],
        ]),
        ("Updates", "arrow.down.circle", vec![
            vec![
                toggle("WebPod:", "auto_update", "Check for updates automatically"),
                toggle("", "auto_download", "Download updates in the background"),
                choice("Channel:", "beta_channel", &[("Stable", json!(false)), ("Beta", json!(true))]),
                button("", "Check Now", updates::check_now),
                note(update_status),
            ],
            vec![
                toggle("Services:", "auto_update_services", "Keep website integrations up to date"),
                row("Installed:", ui::view(&*ui::label(&format!("Version {}", state::with(|a| a.catalog.version))))),
                button("", "Update Now", || updates::update_services(true)),
            ],
        ]),
        ("Developer", "hammer", vec![
            vec![toggle("Web Inspector:", "web_inspector", "Allow Safari’s Web Inspector in Pods")],
            vec![
                toggle("Developer mode:", "developer_mode", "Build and install WebPod from source"),
                row("Source folder:", source),
                toggle("", "dev_update_deps", "Update Rust dependencies before building"),
                button("", "Fetch, Test, Build and Install", updates::dev_build),
                button("", "Restore Previous Build", updates::dev_restore),
                note("Needs git and a Rust toolchain. A build is installed only if its tests pass and it verifies; the previous build is kept so you can go back."),
            ],
        ]),
    ]
}

/// Show the Settings window (rebuilt each time, so sizes and versions are current).
pub fn show() {
    let mtm = ui::mtm();
    let previous_tab = WINDOW.with(|w| w.borrow_mut().take()).map(|old| {
        let index =
            old.contentViewController().and_then(|c| c.downcast::<NSTabViewController>().ok()).map_or(0, |t| t.selectedTabViewItemIndex());
        old.orderOut(None);
        index
    });
    let tabs = NSTabViewController::new(mtm);
    tabs.setTabStyle(NSTabViewControllerTabStyle::Toolbar);
    for (label, symbol, rows) in panes() {
        let view = pane(rows);
        let controller = NSViewController::new(mtm);
        controller.setView(&view);
        controller.setTitle(Some(&ui::ns(label)));
        // One width for every pane (enough for the nine toolbar tabs); only the height changes.
        controller.setPreferredContentSize(CGSize::new(PANE_WIDTH, view.fittingSize().height));
        let item = NSTabViewItem::tabViewItemWithViewController(&controller);
        item.setLabel(&ui::ns(label));
        item.setImage(Some(&ui::symbol(symbol)));
        tabs.addTabViewItem(&item);
    }
    if let Some(index) = previous_tab {
        tabs.setSelectedTabViewItemIndex(index);
    }
    let window = NSWindow::windowWithContentViewController(&tabs);
    window.setStyleMask(NSWindowStyleMask::Titled | NSWindowStyleMask::Closable);
    unsafe { window.setReleasedWhenClosed(false) };
    window.setToolbarStyle(NSWindowToolbarStyle::Preference);
    if previous_tab.is_none() {
        window.center();
    }
    window.makeKeyAndOrderFront(None);
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
}

#[cfg(debug_assertions)]
pub fn debug_select(tab: isize) {
    WINDOW.with(|w| {
        let controller = w.borrow().as_ref().and_then(|w| w.contentViewController()).and_then(|c| c.downcast::<NSTabViewController>().ok());
        if let Some(tabs) = controller {
            tabs.setSelectedTabViewItemIndex(tab);
        }
    });
}
