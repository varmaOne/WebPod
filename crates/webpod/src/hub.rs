//! WebPod Hub: create and manage Pods, and optionally use them as tabs in one
//! unified window. The sidebar is the Pod list; what selecting a Pod shows
//! depends on the mode (its live page when unified, its info page otherwise).

use crate::toolbar::{Item, Toolbar};
use crate::ui::sp;
use crate::web::{OpenError, PodWeb, WebEvent};
use crate::{app, auth, icon, ipc, menu, notify, pod_sheet, settings, state, ui, updates, web};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSIndexSet, NSNotification};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use webpod_core::{bundle, profile, unread, Pod};

const SIDEBAR_MIN: f64 = 180.0;
const SIDEBAR_DEFAULT: f64 = 220.0;
const SIDEBAR_MAX: f64 = 300.0;
const SIDEBAR_ICON: f64 = 26.0;
const SIDEBAR_ROW: f64 = 34.0;
const PAGE_ICON: f64 = 112.0;
const ROW_TYPE: &str = "one.varma.webpod.sidebar-row";

struct Widgets {
    window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    content: Retained<NSView>,
    toolbar: Toolbar,
    mode: Retained<NSSegmentedControl>,
    pods_menu: Retained<NSMenu>,
    _source: Retained<SidebarSource>,
}

/// A Pod loaded in the unified workspace.
struct Tab {
    web: PodWeb,
    last_active: Instant,
}

thread_local! {
    static WIDGETS: OnceCell<Widgets> = const { OnceCell::new() };
    static TABS: RefCell<HashMap<String, Tab>> = RefCell::new(HashMap::new());
    static UNREAD: RefCell<HashMap<String, u32>> = RefCell::new(HashMap::new());
    static SELECTED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Locked Pods the user has unlocked in the Hub, and when.
    static UNLOCKED: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
}

fn widgets<R>(f: impl FnOnce(&Widgets) -> R) -> Option<R> {
    WIDGETS.with(|w| w.get().map(f))
}

fn pods() -> Vec<Pod> {
    state::with(|a| a.store.pods.clone())
}

fn selected() -> Option<Pod> {
    let id = SELECTED.with(|s| s.borrow().clone())?;
    state::with(|a| a.store.pod(&id).cloned())
}

fn unified() -> bool {
    state::with(|a| a.store.settings.unified_mode)
}

// ---------------------------------------------------------------- sidebar

/// A standard source-list row: icon, name, and the unread count at the trailing edge (as in Mail).
fn row_view(pod: &Pod) -> Retained<NSView> {
    let mtm = ui::mtm();
    let cell = NSTableCellView::new(mtm);
    let image = NSImageView::imageViewWithImage(&icon::load(pod), mtm);
    image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    ui::fix_size(&image, Some(SIDEBAR_ICON), Some(SIDEBAR_ICON));
    let name = ui::label(&pod.name);
    name.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    name.setTranslatesAutoresizingMaskIntoConstraints(false);
    name.setContentCompressionResistancePriority_forOrientation(250.0, NSLayoutConstraintOrientation::Horizontal);
    cell.addSubview(&image);
    cell.addSubview(&name);
    unsafe {
        // Lets the system style the row (selection colour, sidebar text size).
        cell.setImageView(Some(&image));
        cell.setTextField(Some(&name));
    }
    image.leadingAnchor().constraintEqualToAnchor_constant(&cell.leadingAnchor(), sp::XS).setActive(true);
    image.centerYAnchor().constraintEqualToAnchor(&cell.centerYAnchor()).setActive(true);
    name.leadingAnchor().constraintEqualToAnchor_constant(&image.trailingAnchor(), sp::S).setActive(true);
    name.centerYAnchor().constraintEqualToAnchor(&cell.centerYAnchor()).setActive(true);

    let count = UNREAD.with(|u| u.borrow().get(&pod.id).copied().unwrap_or(0));
    let text = unread::badge(count);
    if !text.is_empty() && state::with(|a| a.store.settings.sidebar_badges) {
        let badge = ui::secondary(&text);
        badge.setAccessibilityLabel(Some(&ui::ns(&format!("{text} unread"))));
        badge.setTranslatesAutoresizingMaskIntoConstraints(false);
        cell.addSubview(&badge);
        badge.trailingAnchor().constraintEqualToAnchor_constant(&cell.trailingAnchor(), -sp::S).setActive(true);
        badge.centerYAnchor().constraintEqualToAnchor(&cell.centerYAnchor()).setActive(true);
        name.trailingAnchor().constraintLessThanOrEqualToAnchor_constant(&badge.leadingAnchor(), -sp::S).setActive(true);
    } else {
        name.trailingAnchor().constraintLessThanOrEqualToAnchor_constant(&cell.trailingAnchor(), -sp::S).setActive(true);
    }
    ui::view(&*cell)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPSidebarSource"]
    struct SidebarSource;

    unsafe impl NSObjectProtocol for SidebarSource {}

    unsafe impl NSTableViewDataSource for SidebarSource {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self, _table: &NSTableView) -> isize {
            state::with(|a| a.store.pods.len() as isize)
        }

        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn drag_item(&self, _table: &NSTableView, row: isize) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            let item = NSPasteboardItem::new();
            item.setString_forType(&ui::ns(&row.to_string()), &ui::ns(ROW_TYPE));
            Some(ProtocolObject::from_retained(item))
        }

        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn validate_drop(
            &self,
            _table: &NSTableView,
            _info: &ProtocolObject<dyn NSDraggingInfo>,
            _row: isize,
            operation: NSTableViewDropOperation,
        ) -> NSDragOperation {
            if operation == NSTableViewDropOperation::Above {
                NSDragOperation::Move
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn accept_drop(
            &self,
            _table: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: isize,
            _operation: NSTableViewDropOperation,
        ) -> bool {
            let from = info.draggingPasteboard().stringForType(&ui::ns(ROW_TYPE)).and_then(|s| s.to_string().parse::<usize>().ok());
            let moved = from.is_some_and(|from| state::with(|a| a.store.reorder(from, row.max(0) as usize)).is_ok());
            refresh_sidebar();
            moved
        }
    }

    unsafe impl NSControlTextEditingDelegate for SidebarSource {}

    unsafe impl NSTableViewDelegate for SidebarSource {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(&self, _table: &NSTableView, _column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            pods().get(row as usize).map(row_view)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn row_height(&self, _table: &NSTableView, _row: isize) -> f64 {
            SIDEBAR_ROW
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, notification: &NSNotification) {
            let Some(table) = notification.object().and_then(|o| o.downcast::<NSTableView>().ok()) else { return };
            let id = pods().get(table.selectedRow().max(-1) as usize).map(|p| p.id.clone());
            if id != SELECTED.with(|s| s.borrow().clone()) {
                select(id);
            }
        }
    }
);

/// Reload the sidebar (order, icons, badges), the Pods menu and the Hub's Dock badge.
pub fn refresh_sidebar() {
    let Some((table, pods_menu)) = widgets(|w| (w.table.clone(), w.pods_menu.clone())) else { return };
    let pods = pods();
    table.reloadData();
    let row = SELECTED.with(|s| s.borrow().clone()).and_then(|id| pods.iter().position(|p| p.id == id));
    match row {
        Some(row) => table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false),
        None => unsafe { table.deselectAll(None) },
    }

    pods_menu.removeAllItems();
    for (i, pod) in pods.iter().enumerate() {
        let id = pod.id.clone();
        let key = if i < 9 { (i + 1).to_string() } else { String::new() };
        menu::item(&pods_menu, &pod.name, &key, move || select(Some(id.clone())));
    }

    // The Hub's Dock icon counts unread in its own tabs; standalone Pods badge themselves.
    let total: u32 = TABS.with(|t| t.borrow().keys().map(|id| UNREAD.with(|u| u.borrow().get(id).copied().unwrap_or(0))).sum());
    let badge = if state::with(|a| a.store.settings.dock_badge) { unread::badge(total) } else { String::new() };
    let label = (!badge.is_empty()).then(|| ui::ns(&badge));
    NSApplication::sharedApplication(ui::mtm()).dockTile().setBadgeLabel(label.as_deref());
}

// ---------------------------------------------------------------- content

fn tab_events(pod: &Pod) -> Rc<dyn Fn(WebEvent)> {
    let pod = pod.clone();
    Rc::new(move |event| match event {
        WebEvent::Title(title) => {
            let count = unread::from_title(&title);
            if UNREAD.with(|u| u.borrow_mut().insert(pod.id.clone(), count)) != Some(count) {
                refresh_sidebar();
            }
        }
        WebEvent::NavState => update_toolbar(),
        WebEvent::Notify { id, title, body } => {
            let s = state::with(|a| a.store.settings.clone());
            if s.notifications && pod.notifications {
                let body = if s.hide_notification_content { "New notification".into() } else { body };
                notify::post(&format!("{}|{id}", pod.id), &title, &pod.name, &body, s.notification_sound);
            }
        }
    })
}

/// Make sure the Pod has a live tab. `take_over` pulls the session from a running standalone app.
fn ensure_tab(pod: &Pod, take_over: bool) -> Result<(), OpenError> {
    if TABS.with(|t| t.borrow().contains_key(&pod.id)) {
        return Ok(());
    }
    let events = tab_events(pod);
    let web = if take_over { PodWeb::open_taking_over(pod, events)? } else { PodWeb::open(pod, move |e| events(e))? };
    web.load_home(); // lazy: a tab loads the first time it is shown
    TABS.with(|t| t.borrow_mut().insert(pod.id.clone(), Tab { web, last_active: Instant::now() }));
    Ok(())
}

fn close_tab(id: &str) {
    drop(TABS.with(|t| t.borrow_mut().remove(id)));
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// The page shown when no live web view is: a welcome, or a Pod's summary.
/// One layout for every state: icon, title, one line of detail, actions.
fn info_page(pod: Option<&Pod>, detail: &str, running_standalone: bool) -> Retained<NSView> {
    let mtm = ui::mtm();
    let image = match pod {
        Some(pod) => icon::load(pod),
        None => icon::image(PAGE_ICON, &icon::draw_logo),
    };
    let image = NSImageView::imageViewWithImage(&image, mtm);
    image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    ui::fix_size(&image, Some(PAGE_ICON), Some(PAGE_ICON));

    let large = |button: &NSButton| button.setControlSize(NSControlSize::Large);
    let (heading, detail, buttons): (String, String, Vec<Retained<NSButton>>) = match pod {
        None => {
            let create = ui::button("New Pod…", |_| new_pod());
            ("Welcome to WebPod".into(), "Turn any website into its own Mac app, with its own sign-in.".into(), vec![create])
        }
        Some(pod) => {
            let (open_pod, move_pod, edit_id) = (pod.clone(), pod.clone(), pod.id.clone());
            let open = ui::button(if running_standalone { "Bring to Front" } else { "Open" }, move |_| open_standalone(&open_pod));
            let edit = ui::button("Edit…", move |_| edit_pod(&edit_id));
            let mut buttons = vec![open, edit];
            if running_standalone && unified() {
                // Moving it here is what the user came to this window for.
                buttons.insert(
                    0,
                    ui::button("Move Here", move |_| {
                        if let Err(OpenError::Failed(e)) = ensure_tab(&move_pod, true) {
                            ui::alert("Could not move this Pod", &e);
                        }
                        show_content();
                    }),
                );
            }
            let detail = if detail.is_empty() { host(&pod.url).to_string() } else { detail.to_string() };
            (pod.name.clone(), detail, buttons)
        }
    };
    // The first button is the primary action: Return triggers it and it takes the accent colour.
    buttons[0].setKeyEquivalent(&ui::ns("\r"));
    buttons.iter().for_each(|b| large(b));
    let actions = ui::hstack(&buttons.iter().map(|b| ui::view(&**b)).collect::<Vec<_>>(), sp::S);

    let heading = ui::title(&heading, unsafe { NSFontTextStyleTitle1 });
    let detail = ui::secondary(&detail);
    let stack = ui::vstack(&[ui::view(&*image), ui::view(&*heading), ui::view(&*detail), ui::view(&*actions)], sp::S);
    stack.setAlignment(NSLayoutAttribute::CenterX);
    stack.setCustomSpacing_afterView(sp::L, &image);
    stack.setCustomSpacing_afterView(sp::XL, &detail);
    ui::view(&*stack)
}

/// Put the right thing in the content area for the current selection and mode.
pub fn show_content() {
    let Some(content) = widgets(|w| w.content.clone()) else { return };
    for view in content.subviews().iter() {
        view.removeFromSuperview();
    }
    web::set_current(None);

    let pod = selected();
    let page = match &pod {
        None => Some(info_page(None, "", false)),
        Some(pod) if unified() => match ensure_tab(pod, false) {
            Ok(()) => {
                TABS.with(|t| {
                    if let Some(tab) = t.borrow_mut().get_mut(&pod.id) {
                        tab.last_active = Instant::now();
                        let view = &tab.web.view;
                        view.setTranslatesAutoresizingMaskIntoConstraints(false);
                        content.addSubview(view);
                        // Below the toolbar, not under it.
                        view.topAnchor().constraintEqualToAnchor(&content.safeAreaLayoutGuide().topAnchor()).setActive(true);
                        view.bottomAnchor().constraintEqualToAnchor(&content.bottomAnchor()).setActive(true);
                        view.leadingAnchor().constraintEqualToAnchor(&content.leadingAnchor()).setActive(true);
                        view.trailingAnchor().constraintEqualToAnchor(&content.trailingAnchor()).setActive(true);
                        web::set_current(Some(view));
                    }
                });
                let relock = u64::from(state::with(|a| a.store.settings.relock_minutes)) * 60;
                let fresh = UNLOCKED.with(|u| u.borrow().get(&pod.id).is_some_and(|t| t.elapsed().as_secs() <= relock));
                if pod.lock && !fresh {
                    let id = pod.id.clone();
                    auth::lock(&content, &pod.name, move || {
                        UNLOCKED.with(|u| u.borrow_mut().insert(id.clone(), Instant::now()));
                    });
                }
                None
            }
            Err(OpenError::InUse) => Some(info_page(Some(pod), "Open as its own app", true)),
            Err(OpenError::Failed(e)) => Some(info_page(Some(pod), &e, false)),
        },
        Some(pod) => Some(info_page(Some(pod), "", false)),
    };
    if let Some(page) = page {
        ui::center(&content, &page);
    }
    // The window is named for what it shows.
    widgets(|w| w.window.setTitle(&ui::ns(pod.as_ref().map_or("WebPod", |p| &p.name))));
    update_toolbar();
}

fn update_toolbar() {
    widgets(|w| {
        let view = web::current();
        // Page controls only exist while a page is showing.
        for id in ["back", "forward", "reload"] {
            w.toolbar.set_hidden(id, view.is_none());
        }
        w.toolbar.set_enabled("back", view.as_ref().is_some_and(|v| unsafe { v.canGoBack() }));
        w.toolbar.set_enabled("forward", view.as_ref().is_some_and(|v| unsafe { v.canGoForward() }));
        w.toolbar.set_enabled("open", SELECTED.with(|s| s.borrow().is_some()));
        w.mode.setSelectedSegment(isize::from(unified()));
    });
}

pub fn select(id: Option<String>) {
    SELECTED.with(|s| *s.borrow_mut() = id);
    refresh_sidebar();
    show_content();
}

// ---------------------------------------------------------------- actions

fn new_pod() {
    let Some(window) = widgets(|w| w.window.clone()) else { return };
    pod_sheet::present(&window, None, |created| {
        refresh_sidebar();
        if let Some(pod) = created {
            let (open, unified) = state::with(|a| (a.store.settings.open_after_create, a.store.settings.unified_mode));
            select(Some(pod.id.clone()));
            if open && !unified {
                open_standalone(&pod);
            }
        }
    });
}

fn edit_pod(id: &str) {
    let (Some(window), Some(pod)) = (widgets(|w| w.window.clone()), state::with(|a| a.store.pod(id).cloned())) else { return };
    let present = move || {
        pod_sheet::present(&window, Some(pod.clone()), |_| {
            refresh_sidebar();
            show_content();
        })
    };
    // The Edit sheet can turn a Pod's lock off, so a locked Pod asks for Touch ID first.
    match state::with(|a| a.store.pod(id).map(|p| (p.lock, p.name.clone()))) {
        Some((true, name)) => auth::authenticate(&format!("edit {name}"), move |ok| {
            if ok {
                present()
            }
        }),
        _ => present(),
    }
}

/// Open the Pod as its own app (the default experience), regenerating its bundle if needed.
fn open_standalone(pod: &Pod) {
    close_tab(&pod.id); // hand the session over; the Pod app waits for the profile
    let paths = state::paths();
    let stamp = bundle::runtime_stamp(&state::runtime_exe(), state::version());
    if !bundle::is_current(&paths, pod, &stamp) {
        if let Err(e) = bundle::generate(&paths, pod, &state::runtime_exe(), Some(&icon::icns_from_saved(pod)), state::version()) {
            return ui::alert(&format!("Could not create the app for {}", pod.name), &e.to_string());
        }
    }
    ui::open_path(&bundle::path(&paths, pod));
    ui::after(2.0, show_content);
}

fn delete_pod(id: &str) {
    let Some(pod) = state::with(|a| a.store.pod(id).cloned()) else { return };
    let text = "Its app and all of its website data, including the sign-in, will be removed. This can’t be undone.";
    ui::confirm_then(&format!("Delete “{}”?", pod.name), text, "Delete", true, move || {
        close_tab(&pod.id);
        ipc::post("release", &pod.id, ""); // quits the standalone app if it is running
        SELECTED.with(|s| {
            let mut selected = s.borrow_mut();
            if selected.as_deref() == Some(&pod.id) {
                *selected = None;
            }
        });
        let paths = state::paths();
        let result = state::with(|a| a.store.remove(&pod.id)).and_then(|()| bundle::remove(&paths, &pod));
        UNREAD.with(|u| u.borrow_mut().remove(&pod.id));
        refresh_sidebar();
        show_content();
        if let Err(e) = result {
            ui::alert("Could not delete the Pod", &e.to_string());
        }
        // The profile is free once the page (here or in the Pod app) has shut down.
        ui::after(2.5, move || {
            let _ = std::fs::remove_file(paths.icon(&pod.id));
            if let Err(e) = profile::delete(&paths, &pod, &state::app_identifier()) {
                ui::alert(&format!("Could not erase the data of “{}”", pod.name), &e.to_string());
            }
        });
    });
}

fn toggle_unified() {
    settings::set("unified_mode", (!unified()).into());
}

/// Settings changed: re-apply everything that depends on them.
pub fn settings_changed() {
    let s = state::with(|a| a.store.settings.clone());
    app::apply_appearance(&s.appearance);
    if !s.unified_mode {
        TABS.with(|t| t.borrow_mut().clear());
    }
    refresh_sidebar();
    show_content();
    updates::apply_settings();
}

/// Bring Pod apps up to date with this runtime (after an update or a moved Hub).
fn sync_bundles() {
    let paths = state::paths();
    let stamp = bundle::runtime_stamp(&state::runtime_exe(), state::version());
    for pod in pods() {
        if !bundle::is_current(&paths, &pod, &stamp) {
            let _ = bundle::generate(&paths, &pod, &state::runtime_exe(), Some(&icon::icns_from_saved(&pod)), state::version());
        }
    }
}

/// Unload unified tabs that have been idle too long, to give their memory back.
fn suspend_idle_tabs() {
    let minutes = u64::from(state::with(|a| a.store.settings.suspend_minutes));
    if minutes == 0 {
        return;
    }
    let showing = SELECTED.with(|s| s.borrow().clone());
    let pods = pods();
    TABS.with(|t| {
        t.borrow_mut().retain(|id, tab| {
            let keep_active = pods.iter().find(|p| &p.id == id).is_none_or(|p| p.keep_active);
            keep_active || showing.as_ref() == Some(id) || tab.last_active.elapsed().as_secs() < minutes * 60
        })
    });
}

// ---------------------------------------------------------------- setup

fn context_menu(table: &NSTableView) -> Retained<NSMenu> {
    let menu = NSMenu::new(ui::mtm());
    let clicked = |table: &Retained<NSTableView>| pods().get(table.clickedRow().max(-1) as usize).cloned();
    let entry = |title: &str, f: fn(&Pod)| {
        let table = table.retain();
        menu::item(&menu, title, "", move || {
            if let Some(p) = clicked(&table) {
                f(&p)
            }
        });
    };
    use objc2::Message;
    entry("Open as App", open_standalone);
    entry("Open in Hub", |pod| {
        if !unified() {
            settings::set("unified_mode", true.into());
        }
        select(Some(pod.id.clone()));
    });
    menu::separator(&menu);
    entry("Edit…", |pod| edit_pod(&pod.id));
    entry("Show App in Finder", |pod| ui::reveal(&bundle::path(&state::paths(), pod)));
    menu::separator(&menu);
    entry("Delete…", |pod| delete_pod(&pod.id));
    menu
}

pub fn run() {
    let mtm = ui::mtm();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let s = state::with(|a| a.store.settings.clone());
    app::apply_appearance(&s.appearance);

    // Sidebar: a standard source list of Pods.
    let table = NSTableView::new(mtm);
    let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ui::ns("pod"));
    table.addTableColumn(&column);
    table.setHeaderView(None);
    table.setStyle(NSTableViewStyle::SourceList);
    table.setAccessibilityLabel(Some(&ui::ns("Pods")));
    let source: Retained<SidebarSource> = unsafe { msg_send![SidebarSource::alloc(mtm), init] };
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&*source)));
        table.setDelegate(Some(ProtocolObject::from_ref(&*source)));
    }
    table.registerForDraggedTypes(&NSArray::from_retained_slice(&[ui::ns(ROW_TYPE)]));
    table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
    unsafe { table.setMenu(Some(&context_menu(&table))) };
    ui::on(&*table, |sender| {
        // Double-click opens the Pod as its own app.
        let row: isize = unsafe { msg_send![sender, clickedRow] };
        if let Some(pod) = pods().get(row.max(-1) as usize) {
            open_standalone(pod);
        }
    });
    unsafe {
        table.setAction(None);
        table.setDoubleAction(Some(sel!(fire:)));
    }
    let scroll = NSScrollView::new(mtm);
    scroll.setDocumentView(Some(&table));
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(false);

    let content = NSView::new(mtm);
    let sidebar_controller = NSViewController::new(mtm);
    sidebar_controller.setView(&scroll);
    let content_controller = NSViewController::new(mtm);
    content_controller.setView(&content);
    let split = NSSplitViewController::new(mtm);
    let sidebar = NSSplitViewItem::sidebarWithViewController(&sidebar_controller);
    sidebar.setMinimumThickness(SIDEBAR_MIN);
    sidebar.setMaximumThickness(SIDEBAR_MAX);
    split.addSplitViewItem(&sidebar);
    split.addSplitViewItem(&NSSplitViewItem::splitViewItemWithViewController(&content_controller));

    let window = NSWindow::windowWithContentViewController(&split);
    window.setStyleMask(
        NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView,
    );
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&ui::ns("WebPod"));
    window.setContentSize(CGSize::new(1180.0, 780.0));
    window.setContentMinSize(CGSize::new(720.0, 480.0));
    window.center();
    window.setFrameAutosaveName(&ui::ns("HubWindow"));
    // A comfortable default width for names; after that the user's own width is remembered.
    split.splitView().setPosition_ofDividerAtIndex(SIDEBAR_DEFAULT, 0);
    split.splitView().setAutosaveName(Some(&ui::ns("HubSplit")));

    let on_web = |f: fn(&objc2_web_kit::WKWebView)| {
        move || {
            if let Some(v) = web::current() {
                f(&v)
            }
        }
    };
    // How Pods open: a labelled switch, centred like the view switchers in Calendar and Finder.
    let mode = unsafe {
        let labels = NSArray::from_retained_slice(&[ui::ns("Standalone"), ui::ns("Unified")]);
        NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
            &labels,
            NSSegmentSwitchTracking::SelectOne,
            None,
            None,
            mtm,
        )
    };
    mode.setSelectedSegment(isize::from(s.unified_mode));
    mode.setToolTip(Some(&ui::ns("Open Pods as their own apps, or as tabs in this window")));
    ui::on(&*mode, |sender| {
        let segment: isize = unsafe { msg_send![sender, selectedSegment] };
        settings::set("unified_mode", (segment == 1).into());
    });
    let toolbar = Toolbar::new(
        "HubToolbar",
        vec![
            Item::system(unsafe { NSToolbarToggleSidebarItemIdentifier }),
            Item::system(unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier }),
            Item::new("back", "Back", "chevron.backward", on_web(|v| drop(unsafe { v.goBack() }))).navigational(),
            Item::new("forward", "Forward", "chevron.forward", on_web(|v| drop(unsafe { v.goForward() }))).navigational(),
            Item::new("reload", "Reload", "arrow.clockwise", on_web(|v| drop(unsafe { v.reload() }))),
            Item::space(),
            Item::with_view("mode", "Mode", &mode),
            Item::space(),
            Item::new("open", "Open as App", "arrow.up.forward.app", || {
                if let Some(p) = selected() {
                    open_standalone(&p)
                }
            }),
            Item::new("new", "New Pod", "plus", new_pod),
        ],
    );
    toolbar.toolbar.setCenteredItemIdentifiers(&objc2_foundation::NSSet::from_retained_slice(&[ui::ns("mode")]));
    window.setToolbar(Some(&toolbar.toolbar));
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);

    let menus = menu::install("WebPod", settings::show);
    let check = menu::item(&menus.app, "Check for Updates…", "", updates::check_now);
    menus.app.removeItem(&check);
    menus.app.insertItem_atIndex(&check, 1);
    let new_item = menu::item(&menus.file, "New Pod…", "n", new_pod);
    menus.file.removeItem(&new_item);
    menus.file.insertItem_atIndex(&new_item, 0);
    menu::separator(&menus.view);
    menu::standard(&menus.view, "Show Sidebar", "s", sel!(toggleSidebar:))
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
    menu::item(&menus.view, "Unified Mode", "U", toggle_unified);
    let pods_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ui::ns("Pods"));
    let holder = NSMenuItem::new(mtm);
    holder.setSubmenu(Some(&pods_menu));
    menus.main.insertItem_atIndex(&holder, 4);

    let resigned: Rc<Cell<Option<Instant>>> = Rc::default();
    let lock_hub = |window: &NSWindow| {
        if let Some(view) = window.contentView() {
            auth::lock(&view, "WebPod", || {});
        }
    };
    let hooks = app::Hooks {
        quit_with_last_window: Cell::new(false),
        reopen: Box::new(|| {
            widgets(|w| w.window.makeKeyAndOrderFront(None));
        }),
        active: Box::new(move |active| {
            let s = state::with(|a| a.store.settings.clone());
            if !s.lock_hub {
                return;
            }
            if !active {
                resigned.set(Some(Instant::now()));
            } else if resigned.take().is_some_and(|t| t.elapsed().as_secs() >= u64::from(s.relock_minutes) * 60) {
                widgets(|w| lock_hub(&w.window));
            }
        }),
    };
    app::install(hooks);

    let _ = WIDGETS.with(|w| w.set(Widgets { window: window.clone(), table, content, toolbar, mode, pods_menu, _source: source }));

    ipc::listen(|kind, id, value| match kind {
        "unread" => {
            if let Ok(count) = value.parse::<u32>() {
                if UNREAD.with(|u| u.borrow_mut().insert(id.to_string(), count)) != Some(count) {
                    refresh_sidebar();
                }
            }
        }
        // A standalone Pod is starting and wants its profile: let go of the tab.
        "release" if TABS.with(|t| t.borrow().contains_key(id)) => {
            close_tab(id);
            ui::after(2.0, show_content);
        }
        _ => {}
    });
    notify::start(|identifier| {
        let mut parts = identifier.split('|');
        let (Some(pod_id), Some(notification)) = (parts.next(), parts.next().and_then(|n| n.parse::<i64>().ok())) else { return };
        widgets(|w| w.window.makeKeyAndOrderFront(None));
        select(Some(pod_id.to_string()));
        TABS.with(|t| {
            if let Some(tab) = t.borrow().get(pod_id) {
                tab.web.click_notification(notification)
            }
        });
    });

    select(pods().first().map(|p| p.id.clone()));
    if s.lock_hub {
        lock_hub(&window);
    }
    window.makeKeyAndOrderFront(None);
    if std::env::var_os("WEBPOD_BENCH").is_some() {
        eprintln!("launch_ms={} window={}", crate::START.get().map_or(0, |s| s.elapsed().as_millis()), window.windowNumber());
    }
    ui::after(0.5, || {
        sync_bundles();
        updates::start();
    });
    ui::every(60.0, || {
        suspend_idle_tabs();
        true
    });
    #[cfg(debug_assertions)]
    debug_show();
    app.run();
}

/// Debug builds only: `WEBPOD_DEBUG_SHOW=settings:3|new|edit|unified` opens a
/// screen at launch and prints every window id, so screens can be captured
/// for review without driving the mouse.
#[cfg(debug_assertions)]
fn debug_show() {
    let Ok(what) = std::env::var("WEBPOD_DEBUG_SHOW") else { return };
    ui::after(0.8, move || {
        let first = pods().first().map(|p| p.id.clone()).unwrap_or_default();
        match what.split(':').next().unwrap_or("") {
            "settings" => {
                settings::show();
                let tab = what.split(':').nth(1).and_then(|n| n.parse::<isize>().ok()).unwrap_or(0);
                settings::debug_select(tab);
            }
            "new" => {
                new_pod();
                if let Some(url) = what.strip_prefix("new:") {
                    pod_sheet::debug_fill(url.trim_start_matches("create:"), url.starts_with("create:"));
                }
            }
            "edit" => edit_pod(&first),
            "move" => {
                // Same as pressing Move Here on a Pod that runs standalone.
                let index = what.split(':').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                if let Some(pod) = pods().get(index) {
                    SELECTED.with(|s| *s.borrow_mut() = Some(pod.id.clone()));
                    let _ = ensure_tab(pod, true);
                    refresh_sidebar();
                    show_content();
                }
            }
            "select" => {
                let index = what.split(':').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                select(pods().get(index).map(|p| p.id.clone()));
            }
            "unified" => settings::set("unified_mode", true.into()),
            _ => {}
        }
        ui::after(1.2, || {
            for window in NSApplication::sharedApplication(ui::mtm()).windows().iter() {
                eprintln!("debug_window={} title={}", window.windowNumber(), window.title());
            }
        });
    });
}
