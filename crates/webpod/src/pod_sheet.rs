//! The New Pod / Edit Pod sheet.
//!
//! New Pod: pick a service (or enter an address), sign in right there in the
//! Pod's own fresh profile, choose a name and icon, and WebPod generates the
//! app. Because the sign-in happens in the profile the app will use, the new
//! app starts already authenticated.

use crate::ui::sp;
use crate::web::{PodWeb, WebEvent};
use crate::{icon, site_icon, state, ui};
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use webpod_core::{bundle, profile, services, Pod};

struct Sheet {
    parent: Retained<NSWindow>,
    window: Retained<NSWindow>,
    original: Option<Pod>,
    pod: RefCell<Pod>,
    web: RefCell<Option<PodWeb>>,
    web_host: Retained<NSView>,
    name: Retained<NSTextField>,
    url: Retained<NSTextField>,
    icon_view: Retained<NSImageView>,
    icon_source: RefCell<Option<Retained<NSImage>>>,
    icon_chosen: Cell<bool>,
    auto_name: RefCell<String>,
    /// The address currently loaded in the sheet (New Pod only).
    loaded: RefCell<String>,
    primary: Retained<NSButton>,
    toggles: RefCell<Pod>,
    done: Box<dyn Fn(Option<Pod>)>,
}

thread_local! {
    /// The open sheet. Controls hold weak references, so closing it frees everything.
    static ACTIVE: RefCell<Option<Rc<Sheet>>> = const { RefCell::new(None) };
}

const NEW_SIZE: CGSize = CGSize::new(880.0, 680.0);
const ICON_SIZE: f64 = 44.0;
const EDIT_LABEL_WIDTH: f64 = 110.0;

fn stretch(view: &NSView) {
    view.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
}

impl Sheet {
    fn preview_icon(&self) {
        let source = self.icon_source.borrow().clone();
        let name = ui::text_of(&self.name);
        self.icon_view.setImage(Some(&icon::image(ICON_SIZE, &|| icon::draw_pod(source.as_deref(), &name))));
    }

    /// Load the address in a fresh, isolated profile so the user can sign in.
    fn load(self: &Rc<Self>) {
        let url = match services::normalize_url(&ui::text_of(&self.url)) {
            Ok(url) => url,
            Err(e) => return ui::alert("That address doesn’t look right", &e.to_string()),
        };
        self.discard_profile();
        let pod = state::with(|a| Pod { url: url.clone(), service: a.catalog.detect(&url).id.clone(), ..self.pod.borrow().clone() });
        let pod = Pod { id: Pod::default().id, ..pod };
        *self.pod.borrow_mut() = pod.clone();

        let weak = Rc::downgrade(self);
        let asked_icon = Cell::new(false);
        let events = move |event| {
            let (Some(sheet), WebEvent::Title(title)) = (weak.upgrade(), event) else { return };
            if title.is_empty() {
                return;
            }
            // Suggest the page title as the name until the user types their own.
            let current = ui::text_of(&sheet.name);
            if current.is_empty() || current == *sheet.auto_name.borrow() {
                let name = services::name_from_title(&title);
                sheet.name.setStringValue(&ui::ns(&name));
                *sheet.auto_name.borrow_mut() = name;
                sheet.preview_icon();
            }
            if !asked_icon.replace(true) {
                let weak = Rc::downgrade(&sheet);
                ui::after(1.5, move || {
                    if let Some(s) = weak.upgrade() {
                        s.fetch_site_icon()
                    }
                });
            }
        };
        match PodWeb::open(&pod, events) {
            Ok(web) => {
                for view in self.web_host.subviews().iter() {
                    view.removeFromSuperview();
                }
                ui::fill(&self.web_host, &web.view, 0.0);
                web.load_home();
                *self.web.borrow_mut() = Some(web);
                *self.loaded.borrow_mut() = url;
                self.primary.setTitle(&ui::ns("Create Pod"));
            }
            Err(_) => ui::alert("Could not open the page", "The profile for this Pod could not be created."),
        }
    }

    /// Use the Pod's default icon (the service's native app icon, or the website's own), unless the user picked one.
    fn fetch_site_icon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let apply = move |image: Option<Retained<NSImage>>| {
            if let (Some(sheet), Some(image)) = (weak.upgrade(), image) {
                if !sheet.icon_chosen.get() {
                    *sheet.icon_source.borrow_mut() = Some(image);
                    sheet.preview_icon();
                }
            }
        };
        let url = self.pod.borrow().url.clone();
        if let Some(web) = self.web.borrow().as_ref() {
            site_icon::for_pod(&url, Some(&web.view), apply);
        }
    }

    /// Edit Pod: fetch the default icon again (without opening the Pod).
    fn refetch_site_icon(self: &Rc<Self>, button: &NSButton) {
        let Ok(url) = services::normalize_url(&ui::text_of(&self.url)) else {
            return ui::alert("That address doesn’t look right", "Enter a website address like example.com.");
        };
        button.setEnabled(false);
        let (weak, button) = (Rc::downgrade(self), button.retain());
        site_icon::for_pod(&url, None, move |image| {
            button.setEnabled(true);
            let Some(sheet) = weak.upgrade() else { return };
            match image {
                Some(image) => {
                    *sheet.icon_source.borrow_mut() = Some(image);
                    sheet.icon_chosen.set(true);
                    sheet.preview_icon();
                }
                None => ui::alert("No icon found", "This website doesn’t offer an icon. You can choose your own."),
            }
        });
    }

    fn choose_icon(&self) {
        let panel = NSOpenPanel::openPanel(ui::mtm());
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let image = panel.URL().and_then(|url| NSImage::initWithContentsOfURL(NSImage::alloc(), &url));
        match image {
            Some(image) => {
                *self.icon_source.borrow_mut() = Some(image);
                self.icon_chosen.set(true);
                self.preview_icon();
            }
            None => ui::alert("That file isn’t an image", ""),
        }
    }

    /// Throw away the sign-in profile of an abandoned attempt.
    fn discard_profile(&self) {
        if self.original.is_some() || self.web.borrow_mut().take().is_none() {
            return;
        }
        let pod = self.pod.borrow().clone();
        // After the page has shut down and released the profile.
        ui::after(2.5, move || drop(profile::delete(&state::paths(), &pod, &state::app_identifier())));
    }

    fn close(&self, result: Option<Pod>) {
        if result.is_none() {
            self.discard_profile();
        }
        self.web.borrow_mut().take();
        self.parent.endSheet(&self.window);
        self.window.orderOut(None);
        let sheet = ACTIVE.with(|a| a.borrow_mut().take());
        (self.done)(result);
        drop(sheet);
    }

    /// The sheet's one primary action. New Pod: load the address first (Continue),
    /// then create the Pod. Edit Pod: save.
    fn save(self: &Rc<Self>) {
        let is_new = self.original.is_none();
        if is_new {
            // Not loaded yet, or the address was changed since: (re)load instead of creating.
            let wanted = services::normalize_url(&ui::text_of(&self.url)).unwrap_or_default();
            if self.web.borrow().is_none() || wanted != *self.loaded.borrow() {
                return self.load();
            }
        }
        let name = ui::text_of(&self.name);
        if name.trim().is_empty() {
            return ui::alert("Give the Pod a name", "The name is what appears in the Dock, Spotlight and Finder.");
        }
        let mut pod = self.pod.borrow().clone();
        if !is_new {
            match services::normalize_url(&ui::text_of(&self.url)) {
                Ok(url) => pod.url = url,
                Err(e) => return ui::alert("That address doesn’t look right", &e.to_string()),
            }
        }
        let toggles = self.toggles.borrow();
        pod =
            Pod { notifications: toggles.notifications, badge: toggles.badge, keep_active: toggles.keep_active, lock: toggles.lock, ..pod };
        pod.name = state::with(|a| a.store.unique_name(&name, &pod.id));

        let paths = state::paths();
        let icns = if is_new || self.icon_chosen.get() {
            icon::save(&pod, self.icon_source.borrow().as_deref())
        } else {
            icon::icns_from_saved(&pod)
        };
        if let Some(old) = self.original.as_ref().filter(|old| old.name != pod.name) {
            let _ = bundle::remove(&paths, old); // renamed: the app is a different file now
        }
        let result = bundle::generate(&paths, &pod, &state::runtime_exe(), Some(&icns), state::version())
            .and_then(|_| state::with(|a| a.store.upsert(pod.clone())));
        match result {
            Ok(()) => self.close(Some(pod)),
            Err(e) => ui::alert("Could not create the app", &e.to_string()),
        }
    }
}

/// Show the sheet on `parent`. `existing` edits that Pod; `None` creates one.
/// `done` receives the saved Pod, or `None` if cancelled.
pub fn present(parent: &NSWindow, existing: Option<Pod>, done: impl Fn(Option<Pod>) + 'static) {
    if ACTIVE.with(|a| a.borrow().is_some()) {
        return;
    }
    let mtm = ui::mtm();
    let is_new = existing.is_none();
    let (catalog, settings) = state::with(|a| (a.catalog.clone(), a.store.settings.clone()));
    let pod = existing.clone().unwrap_or_else(|| Pod {
        keep_active: settings.default_keep_active,
        notifications: settings.default_notifications,
        ..Pod::default()
    });

    let style = NSWindowStyleMask::Titled | if is_new { NSWindowStyleMask::Resizable } else { NSWindowStyleMask::empty() };
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            CGRect::new(CGPoint::ZERO, NEW_SIZE),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };

    let name = ui::text_field(&pod.name, "Name");
    let url = ui::text_field(&pod.url, "example.com");
    let icon_view = NSImageView::new(mtm);
    icon_view.setAccessibilityLabel(Some(&ui::ns("Pod icon")));
    ui::fix_size(&icon_view, Some(ICON_SIZE), Some(ICON_SIZE));
    let web_host = NSView::new(mtm);
    web_host.setWantsLayer(true);
    if let Some(layer) = web_host.layer() {
        layer.setCornerRadius(sp::S);
        layer.setMasksToBounds(true);
        layer.setBorderWidth(1.0);
        layer.setBorderColor(Some(&NSColor::separatorColor().CGColor()));
    }
    let primary = ui::button(if is_new { "Continue" } else { "Save" }, |_| {});
    primary.setKeyEquivalent(&ui::ns("\r"));

    let sheet = Rc::new(Sheet {
        parent: parent.retain(),
        window: window.clone(),
        original: existing.clone(),
        pod: RefCell::new(pod.clone()),
        web: RefCell::new(None),
        web_host: web_host.clone(),
        name: name.clone(),
        url: url.clone(),
        icon_view: icon_view.clone(),
        icon_source: RefCell::new(None),
        icon_chosen: Cell::new(false),
        auto_name: RefCell::default(),
        loaded: RefCell::default(),
        primary: primary.clone(),
        toggles: RefCell::new(pod.clone()),
        done: Box::new(done),
    });
    use objc2::Message;
    let weak = || Rc::downgrade(&sheet);
    let with = |f: fn(&Rc<Sheet>)| {
        let weak: Weak<Sheet> = weak();
        move |_: &objc2::runtime::AnyObject| {
            if let Some(s) = weak.upgrade() {
                f(&s)
            }
        }
    };
    ui::on(&*primary, with(|s| s.save()));
    ui::on(&*name, with(|s| s.preview_icon()));
    let choose = ui::button("Choose Icon…", with(|s| s.choose_icon()));
    let cancel = ui::button("Cancel", with(|s| s.close(None)));
    cancel.setKeyEquivalent(&ui::ns("\u{1b}"));
    let spacer = NSView::new(mtm);
    stretch(&spacer);

    let heading = ui::title(if is_new { "New Pod" } else { "Edit Pod" }, unsafe { NSFontTextStyleTitle2 });
    let mut rows: Vec<Retained<NSView>> = vec![ui::view(&*heading)];
    if is_new {
        // What to open.
        let known: Vec<_> = catalog.services.iter().filter(|s| s.id != "generic").cloned().collect();
        let mut names: Vec<&str> = known.iter().map(|s| s.name.as_str()).collect();
        names.push("Other Website");
        let known_for_picker = known.clone();
        let picker_weak = weak();
        let picker = ui::popup(&names, names.len() - 1, move |index| {
            let Some(sheet) = picker_weak.upgrade() else { return };
            match known_for_picker.get(index) {
                Some(service) => {
                    sheet.url.setStringValue(&ui::ns(&service.url));
                    sheet.name.setStringValue(&ui::ns(&service.name));
                    *sheet.auto_name.borrow_mut() = service.name.clone();
                    sheet.load();
                }
                None => sheet.url.setStringValue(&ui::ns("")),
            }
        });
        picker.setAccessibilityLabel(Some(&ui::ns("Website")));
        stretch(&url);
        rows.push(ui::view(&*ui::hstack(&[ui::view(&*picker), ui::view(&*url)], sp::S)));

        // The site itself, for signing in.
        let hint = ui::note("Choose a website or enter its address, then press Continue and sign in here.\nThe sign-in is kept in this Pod only, and the Pod opens already signed in.");
        hint.setAlignment(NSTextAlignment::Center);
        ui::center(&web_host, &hint);
        web_host.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
        web_host.heightAnchor().constraintGreaterThanOrEqualToConstant(360.0).setActive(true);
        rows.push(ui::view(&*web_host));

        // Identity and actions on one line: what it will be called, then what to do.
        ui::fix_size(&name, Some(240.0), None);
        let name_label = ui::label("Name:");
        let bar = [
            ui::view(&*icon_view),
            ui::view(&*name_label),
            ui::view(&*name),
            ui::view(&*choose),
            ui::view(&*spacer),
            ui::view(&*cancel),
            ui::view(&*primary),
        ];
        rows.push(ui::view(&*ui::hstack(&bar, sp::S)));
    } else {
        ui::fix_size(&name, Some(ui::FORM_CONTROL_WIDTH), None);
        ui::fix_size(&url, Some(ui::FORM_CONTROL_WIDTH), None);
        let toggle = |title: &str, on: bool, set: fn(&mut Pod, bool)| {
            let weak = weak();
            ui::view(&*ui::checkbox(title, on, move |value| {
                if let Some(s) = weak.upgrade() {
                    set(&mut s.toggles.borrow_mut(), value)
                }
            }))
        };
        let row = |label: &str, control: Retained<NSView>| (label.to_string(), control);
        let icon_weak = weak();
        let website_icon = ui::button("Use Default Icon", move |sender| {
            if let (Some(sheet), Some(button)) = (icon_weak.upgrade(), sender.downcast_ref::<NSButton>()) {
                sheet.refetch_site_icon(button)
            }
        });
        let form = ui::form_with(
            EDIT_LABEL_WIDTH,
            vec![
                vec![
                    row("Icon:", ui::view(&*ui::hstack(&[ui::view(&*icon_view), ui::view(&*choose), ui::view(&*website_icon)], sp::S))),
                    row("Name:", ui::view(&*name)),
                    row("Address:", ui::view(&*url)),
                ],
                vec![
                    row("Notifications:", toggle("Show notifications", pod.notifications, |p, v| p.notifications = v)),
                    row("", toggle("Show the unread count on the Dock icon", pod.badge, |p, v| p.badge = v)),
                ],
                vec![
                    row("Background:", toggle("Keep running for notifications", pod.keep_active, |p, v| p.keep_active = v)),
                    row("", ui::view(&*ui::note("When off, the Pod quits completely when its window closes."))),
                ],
                vec![row("Touch ID:", toggle("Require Touch ID to open", pod.lock, |p, v| p.lock = v))],
            ],
        );
        // The icon is taller than a line of text; centre its row instead of aligning baselines.
        form.rowAtIndex(0).setRowAlignment(NSGridRowAlignment::None);
        form.rowAtIndex(0).setYPlacement(NSGridCellPlacement::Center);
        rows.push(ui::view(&*form));
        rows.push(ui::view(&*ui::hstack(&[ui::view(&*spacer), ui::view(&*cancel), ui::view(&*primary)], sp::S)));
    }

    let stack = ui::vstack(&rows, sp::L);
    let content = NSView::new(mtm);
    ui::fill(&content, &stack, sp::XL);
    for row in &rows {
        row.widthAnchor().constraintEqualToAnchor(&stack.widthAnchor()).setActive(true);
    }
    window.setContentView(Some(&content));
    if is_new {
        window.setContentSize(NEW_SIZE);
        window.setContentMinSize(CGSize::new(640.0, 520.0));
    } else {
        window.setContentSize(content.fittingSize());
    }

    if let Some(existing) = &existing {
        icon_view.setImage(Some(&icon::load(existing)));
    } else {
        sheet.preview_icon();
    }
    ACTIVE.with(|a| *a.borrow_mut() = Some(sheet));
    parent.beginSheet_completionHandler(&window, None);
}

/// Debug builds only: type `url` into the open New Pod sheet and load it; `create` also saves.
#[cfg(debug_assertions)]
pub fn debug_fill(url: &str, create: bool) {
    let Some(sheet) = ACTIVE.with(|a| a.borrow().clone()) else { return };
    sheet.url.setStringValue(&ui::ns(url));
    sheet.load();
    if create {
        ui::after(5.0, move || sheet.save());
    }
}
