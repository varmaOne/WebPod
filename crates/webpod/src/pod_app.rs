//! A standalone Pod: its own app, Dock icon, window, badge and lifecycle.
//! Runs with or without the Hub.

use crate::toolbar::{Item, Toolbar};
use crate::web::{OpenError, PodWeb, WebEvent};
use crate::{app, auth, ipc, menu, notify, state, ui, web};
use objc2::rc::Retained;
use objc2::MainThreadOnly;
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use webpod_core::{unread, HUB_BUNDLE_ID};

struct Running {
    window: Retained<NSWindow>,
    holder: Retained<NSView>,
    web: PodWeb,
    toolbar: Option<Toolbar>,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

fn running<R>(f: impl FnOnce(&Running) -> R) -> Option<R> {
    RUNNING.with(|r| r.try_borrow().ok().and_then(|r| r.as_ref().map(f)))
}

fn show_window() {
    // No explicit activate: the system activates an app the user launched or clicked,
    // and one started in the background should not steal focus.
    running(|r| r.window.makeKeyAndOrderFront(None));
}

fn open_hub() {
    // The Hub owns settings; ask LaunchServices for it by bundle id.
    let _ = std::process::Command::new("/usr/bin/open").args(["-b", HUB_BUNDLE_ID]).spawn();
}

pub fn run(pod_id: &str) {
    let mtm = ui::mtm();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let Some(pod) = state::with(|a| a.store.pod(pod_id).cloned()) else {
        ui::alert("This Pod no longer exists", "It was removed in WebPod. You can delete this app.");
        return;
    };
    let settings = state::with(|a| a.store.settings.clone());
    app::apply_appearance(&settings.appearance);

    // Page events: unread badge, toolbar state, notifications.
    let last_unread = Cell::new(u32::MAX);
    let events: Rc<dyn Fn(WebEvent)> = Rc::new({
        let (pod, settings) = (pod.clone(), settings.clone());
        move |event| match event {
            WebEvent::Title(title) => {
                let count = unread::from_title(&title);
                if last_unread.replace(count) != count {
                    if settings.dock_badge && pod.badge {
                        let badge = unread::badge(count);
                        let label = (!badge.is_empty()).then(|| ui::ns(&badge));
                        NSApplication::sharedApplication(ui::mtm()).dockTile().setBadgeLabel(label.as_deref());
                    }
                    ipc::post("unread", &pod.id, &count.to_string());
                }
            }
            WebEvent::NavState => {
                running(|r| {
                    if let Some(toolbar) = &r.toolbar {
                        toolbar.set_enabled("back", unsafe { r.web.view.canGoBack() });
                        toolbar.set_enabled("forward", unsafe { r.web.view.canGoForward() });
                    }
                });
            }
            WebEvent::Notify { id, title, body } => {
                if settings.notifications && pod.notifications {
                    let body = if settings.hide_notification_content { "New notification".into() } else { body };
                    notify::post(&format!("{}|{id}", pod.id), &title, "", &body, settings.notification_sound);
                }
            }
        }
    });

    // The Hub may have this Pod open as a unified tab; it hands the session over.
    let web = match PodWeb::open_taking_over(&pod, events) {
        Ok(web) => web,
        Err(OpenError::InUse) => {
            ui::alert(&format!("{} is open somewhere else", pod.name), "Close it in WebPod Hub, then open this app again.");
            return;
        }
        Err(OpenError::Failed(e)) => {
            ui::alert(&format!("{} could not be opened", pod.name), &e);
            return;
        }
    };

    let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1100.0, 760.0));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false)
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&ui::ns(&pod.name));
    window.setContentMinSize(CGSize::new(480.0, 360.0));
    window.center();
    window.setFrameAutosaveName(&ui::ns("PodWindow"));
    let holder = NSView::new(mtm);
    window.setContentView(Some(&holder));
    ui::fill(&holder, &web.view, 0.0);
    web::set_current(Some(&web.view));

    // Native navigation: back/forward/reload plus the service's own destinations.
    let service = state::with(|a| a.catalog.get(&pod.service).clone());
    let go = |url: String| {
        move || {
            running(|r| r.web.load(&url));
        }
    };
    let toolbar = settings.pod_toolbar.then(|| {
        let mut items = vec![
            Item::new("back", "Back", "chevron.backward", || drop(running(|r| unsafe { r.web.view.goBack() }))).navigational(),
            Item::new("forward", "Forward", "chevron.forward", || drop(running(|r| unsafe { r.web.view.goForward() }))).navigational(),
            Item::new("reload", "Reload", "arrow.clockwise", || drop(running(|r| unsafe { r.web.view.reload() }))),
            Item::space(),
        ];
        for nav in &service.nav {
            items.push(Item::new(&format!("nav.{}", nav.path), &nav.title, &nav.symbol, go(service.nav_url(&pod.url, nav))));
        }
        let toolbar = Toolbar::new("PodToolbar", items);
        window.setToolbar(Some(&toolbar.toolbar));
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
        toolbar.set_enabled("back", false);
        toolbar.set_enabled("forward", false);
        toolbar
    });

    let menus = menu::install(&pod.name, open_hub);
    menu::item(&menus.app, "Open WebPod Hub", "", open_hub);
    menu::separator(&menus.view);
    menu::item(&menus.view, "Home", "H", go(pod.url.clone()));
    if !service.nav.is_empty() {
        let go_menu = menu::submenu(&menus.main, "Go");
        for (i, nav) in service.nav.iter().enumerate() {
            menu::item(&go_menu, &nav.title, &(i + 1).to_string(), go(service.nav_url(&pod.url, nav)));
        }
    }

    // Lifecycle: stay alive for notifications, or quit with the window.
    let resigned: Rc<Cell<Option<Instant>>> = Rc::default();
    let (lock, name, relock_minutes) = (pod.lock, pod.name.clone(), settings.relock_minutes);
    let hooks = app::Hooks {
        quit_with_last_window: Cell::new(!pod.keep_active),
        reopen: Box::new(show_window),
        active: Box::new(move |active| {
            if !lock {
                return;
            }
            if !active {
                resigned.set(Some(Instant::now()));
            } else if resigned.take().is_some_and(|t| t.elapsed().as_secs() >= u64::from(relock_minutes) * 60) {
                running(|r| auth::lock(&r.holder, &name, || {}));
            }
        }),
    };
    app::install(hooks);

    let id = pod.id.clone();
    ipc::listen(move |kind, pod_id, _| {
        if kind == "release" && pod_id == id {
            // Moving into the Hub's unified workspace: close so it can open the profile.
            NSApplication::sharedApplication(ui::mtm()).terminate(None);
        }
    });
    notify::start(|identifier| {
        show_window();
        if let Some(id) = identifier.split('|').nth(1).and_then(|n| n.parse().ok()) {
            running(|r| r.web.click_notification(id));
        }
    });

    web.load_home();
    if pod.lock {
        auth::lock(&holder, &pod.name, || {});
    }
    RUNNING.with(|r| *r.borrow_mut() = Some(Running { window, holder, web, toolbar }));
    show_window();
    if std::env::var_os("WEBPOD_BENCH").is_some() {
        let window = running(|r| r.window.windowNumber()).unwrap_or(0);
        eprintln!("launch_ms={} window={window}", crate::START.get().map_or(0, |s| s.elapsed().as_millis()));
        #[cfg(debug_assertions)]
        ui::after(5.0, notify::debug_report);
    }
    app.run();
}
