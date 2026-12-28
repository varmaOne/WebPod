//! Small AppKit helpers so the rest of the app reads like plain Rust.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSString, NSTimer};
use std::cell::Cell;
use std::ffi::c_void;

/// The 4-point spacing grid. Layout code uses these, never bare numbers.
pub mod sp {
    pub const XS: f64 = 4.0;
    pub const S: f64 = 8.0;
    pub const M: f64 = 12.0;
    pub const L: f64 = 16.0;
    pub const XL: f64 = 20.0;
    pub const XXL: f64 = 24.0;
}

/// Every form in the app (Settings panes, the Pod sheets) shares these columns,
/// so labels and controls start at the same place everywhere.
pub const FORM_LABEL_WIDTH: f64 = 170.0;
pub const FORM_CONTROL_WIDTH: f64 = 380.0;

pub fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("UI code runs on the main thread")
}

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

define_class!(
    /// Target/action trampoline: lets any control, menu item or toolbar item call a closure.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPTarget"]
    #[ivars = Box<dyn Fn(&AnyObject)>]
    pub struct Target;

    impl Target {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: &AnyObject) {
            (self.ivars())(sender)
        }
    }
);

static TARGET_KEY: u8 = 0;

/// Run `f` when `obj` (an NSControl, NSMenuItem or NSToolbarItem) fires its action.
/// The closure lives as long as `obj`; do not capture `obj` itself (use the sender).
pub fn on<T: Message>(obj: &T, f: impl Fn(&AnyObject) + 'static) {
    let target = Target::alloc(mtm()).set_ivars(Box::new(f) as Box<dyn Fn(&AnyObject)>);
    let target: Retained<Target> = unsafe { msg_send![super(target), init] };
    let obj = obj as *const T as *mut AnyObject;
    unsafe {
        let _: () = msg_send![obj, setTarget: &*target];
        let _: () = msg_send![obj, setAction: sel!(fire:)];
        objc2::ffi::objc_setAssociatedObject(
            obj,
            &TARGET_KEY as *const u8 as *const c_void,
            Retained::as_ptr(&target) as *mut AnyObject,
            objc2::ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
    }
}

/// Run `f` once on the main thread after `seconds`.
pub fn after(seconds: f64, f: impl FnOnce() + 'static) {
    let f = Cell::new(Some(f));
    let block = RcBlock::new(move |_timer| {
        if let Some(f) = f.take() {
            f()
        }
    });
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(seconds, false, &block) };
}

/// Run `f` every `seconds` until it returns false.
pub fn every(seconds: f64, f: impl Fn() -> bool + 'static) {
    let block = RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
        if !f() {
            unsafe { timer.as_ref().invalidate() }
        }
    });
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(seconds, true, &block) };
}

/// Upcast any NSView subclass.
pub fn view<T: Message>(v: &T) -> Retained<NSView> {
    unsafe { Retained::retain(v as *const T as *mut NSView).unwrap() }
}

pub fn symbol(name: &str) -> Retained<NSImage> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None).unwrap_or_else(|| unsafe { NSImage::new() })
}

/// A font in one of the system text styles (never a hard-coded size).
pub fn font(style: &NSFontTextStyle, bold: bool) -> Retained<NSFont> {
    unsafe {
        let font = NSFont::preferredFontForTextStyle_options(style, &objc2_foundation::NSDictionary::new());
        if !bold {
            return font;
        }
        let descriptor = font.fontDescriptor().fontDescriptorWithSymbolicTraits(NSFontDescriptorSymbolicTraits::TraitBold);
        NSFont::fontWithDescriptor_size(&descriptor, 0.0).unwrap_or(font)
    }
}

pub fn label(text: &str) -> Retained<NSTextField> {
    unsafe { NSTextField::labelWithString(&ns(text), mtm()) }
}

/// A screen or sheet title.
pub fn title(text: &str, style: &NSFontTextStyle) -> Retained<NSTextField> {
    let label = label(text);
    label.setFont(Some(&font(style, true)));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label
}

/// One line of secondary text.
pub fn secondary(text: &str) -> Retained<NSTextField> {
    let label = label(text);
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    label
}

/// Secondary, wrapping explanatory text, as wide as a form's control column.
pub fn note(text: &str) -> Retained<NSTextField> {
    unsafe {
        let field = NSTextField::wrappingLabelWithString(&ns(text), mtm());
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
        field.setFont(Some(&font(NSFontTextStyleSubheadline, false)));
        field.setSelectable(false);
        field.setPreferredMaxLayoutWidth(FORM_CONTROL_WIDTH);
        field
    }
}

/// One form row: a label (may be empty) and its control.
pub type Row = (String, Retained<NSView>);

/// The app's one form layout: right-aligned labels in a fixed column, controls
/// beside them, related rows close together and a wider gap between sections.
pub fn form(sections: Vec<Vec<Row>>) -> Retained<NSGridView> {
    form_with(FORM_LABEL_WIDTH, sections)
}

/// [`form`] with a narrower label column, for sheets whose labels are all short.
pub fn form_with(label_width: f64, sections: Vec<Vec<Row>>) -> Retained<NSGridView> {
    let mut cells = Vec::new();
    let mut section_starts = Vec::new();
    for section in &sections {
        section_starts.push(cells.len() as isize);
        for (text, control) in section {
            let label = label(text);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
            cells.push(NSArray::from_retained_slice(&[view(&*label), control.clone()]));
        }
    }
    let grid = NSGridView::gridViewWithViews(&NSArray::from_retained_slice(&cells), mtm());
    grid.columnAtIndex(0).setXPlacement(NSGridCellPlacement::Trailing);
    grid.columnAtIndex(0).setWidth(label_width);
    grid.columnAtIndex(1).setWidth(FORM_CONTROL_WIDTH);
    grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
    grid.setRowSpacing(sp::S);
    grid.setColumnSpacing(sp::S);
    for start in section_starts.into_iter().skip(1) {
        grid.rowAtIndex(start).setTopPadding(sp::M);
    }
    grid
}

pub fn button(title: &str, f: impl Fn(&AnyObject) + 'static) -> Retained<NSButton> {
    let button = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), None, None, mtm()) };
    on(&*button, f);
    button
}

pub fn checkbox(title: &str, checked: bool, f: impl Fn(bool) + 'static) -> Retained<NSButton> {
    unsafe {
        let button = NSButton::checkboxWithTitle_target_action(&ns(title), None, None, mtm());
        button.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff });
        on(&*button, move |sender| {
            let state: isize = msg_send![sender, state];
            f(state == NSControlStateValueOn)
        });
        button
    }
}

pub fn popup(items: &[&str], selected: usize, f: impl Fn(usize) + 'static) -> Retained<NSPopUpButton> {
    unsafe {
        let popup = NSPopUpButton::new(mtm());
        for item in items {
            popup.addItemWithTitle(&ns(item));
        }
        popup.selectItemAtIndex(selected as isize);
        on(&*popup, move |sender| {
            let index: isize = msg_send![sender, indexOfSelectedItem];
            f(index.max(0) as usize)
        });
        popup
    }
}

pub fn text_field(value: &str, placeholder: &str) -> Retained<NSTextField> {
    unsafe {
        let field = NSTextField::textFieldWithString(&ns(value), mtm());
        field.setPlaceholderString(Some(&ns(placeholder)));
        field
    }
}

pub fn text_of(field: &NSTextField) -> String {
    unsafe { field.stringValue().to_string() }
}

fn stack(views: &[Retained<NSView>], orientation: NSUserInterfaceLayoutOrientation, spacing: f64) -> Retained<NSStackView> {
    unsafe {
        let stack = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(views), mtm());
        stack.setOrientation(orientation);
        stack.setSpacing(spacing);
        stack
    }
}

pub fn vstack(views: &[Retained<NSView>], spacing: f64) -> Retained<NSStackView> {
    let stack = stack(views, NSUserInterfaceLayoutOrientation::Vertical, spacing);
    unsafe { stack.setAlignment(NSLayoutAttribute::Leading) };
    stack
}

pub fn hstack(views: &[Retained<NSView>], spacing: f64) -> Retained<NSStackView> {
    let stack = stack(views, NSUserInterfaceLayoutOrientation::Horizontal, spacing);
    unsafe { stack.setAlignment(NSLayoutAttribute::CenterY) };
    stack
}

/// Add `child` to `parent`, pinned to all edges with `inset`.
pub fn fill(parent: &NSView, child: &NSView, inset: f64) {
    unsafe {
        child.setTranslatesAutoresizingMaskIntoConstraints(false);
        parent.addSubview(child);
        child.leadingAnchor().constraintEqualToAnchor_constant(&parent.leadingAnchor(), inset).setActive(true);
        child.trailingAnchor().constraintEqualToAnchor_constant(&parent.trailingAnchor(), -inset).setActive(true);
        child.topAnchor().constraintEqualToAnchor_constant(&parent.topAnchor(), inset).setActive(true);
        child.bottomAnchor().constraintEqualToAnchor_constant(&parent.bottomAnchor(), -inset).setActive(true);
    }
}

/// Add `child` centred in `parent`.
pub fn center(parent: &NSView, child: &NSView) {
    unsafe {
        child.setTranslatesAutoresizingMaskIntoConstraints(false);
        parent.addSubview(child);
        child.centerXAnchor().constraintEqualToAnchor(&parent.centerXAnchor()).setActive(true);
        child.centerYAnchor().constraintEqualToAnchor(&parent.centerYAnchor()).setActive(true);
    }
}

pub fn fix_size(view: &NSView, width: Option<f64>, height: Option<f64>) {
    unsafe {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        if let Some(w) = width {
            view.widthAnchor().constraintEqualToConstant(w).setActive(true);
        }
        if let Some(h) = height {
            view.heightAnchor().constraintEqualToConstant(h).setActive(true);
        }
    }
}

fn make_alert(title: &str, text: &str) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(text));
    alert
}

fn front_window() -> Option<Retained<NSWindow>> {
    let app = NSApplication::sharedApplication(mtm());
    app.keyWindow().or_else(|| app.mainWindow()).filter(|w| w.isVisible())
}

/// Tell the user something. Shown as a sheet on the front window when there is one.
pub fn alert(title: &str, text: &str) {
    let alert = make_alert(title, text);
    match front_window() {
        Some(window) => alert.beginSheetModalForWindow_completionHandler(&window, None),
        None => {
            alert.runModal();
        }
    }
}

/// A blocking alert, for callers that must not continue until it is dismissed (JavaScript `alert`).
pub fn alert_modal(title: &str, text: &str) {
    make_alert(title, text).runModal();
}

fn make_confirm(title: &str, text: &str, action: &str, destructive: bool) -> Retained<NSAlert> {
    let alert = make_alert(title, text);
    alert.addButtonWithTitle(&ns(action)).setHasDestructiveAction(destructive);
    alert.addButtonWithTitle(&ns("Cancel"));
    alert
}

/// A blocking two-button question; true when the user picks `action`.
pub fn confirm(title: &str, text: &str, action: &str, destructive: bool) -> bool {
    make_confirm(title, text, action, destructive).runModal() == NSAlertFirstButtonReturn
}

/// Ask a two-button question as a sheet on the front window; `then` runs if the user picks `action`.
pub fn confirm_then(title: &str, text: &str, action: &str, destructive: bool, then: impl FnOnce() + 'static) {
    let alert = make_confirm(title, text, action, destructive);
    let Some(window) = front_window() else {
        if alert.runModal() == NSAlertFirstButtonReturn {
            then()
        }
        return;
    };
    let then = Cell::new(Some(then));
    let done = RcBlock::new(move |response: NSModalResponse| {
        if let (true, Some(then)) = (response == NSAlertFirstButtonReturn, then.take()) {
            then()
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
}

pub fn open_url(url: &str) {
    unsafe {
        if let Some(url) = objc2_foundation::NSURL::URLWithString(&ns(url)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }
}

pub fn open_path(path: &std::path::Path) {
    unsafe {
        let url = objc2_foundation::NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

pub fn reveal(path: &std::path::Path) {
    unsafe {
        let url = objc2_foundation::NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
    }
}
