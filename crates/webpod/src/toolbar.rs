//! A closure-driven NSToolbar.

use crate::ui::{self, mtm, ns};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSString};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Item {
    pub id: String,
    pub label: String,
    pub symbol: String,
    /// Sits with the back/forward controls at the leading edge.
    pub navigational: bool,
    /// A control to show instead of an icon button.
    pub view: Option<Retained<NSView>>,
    /// An item AppKit provides (space, sidebar toggle, separators).
    system: bool,
    pub action: Rc<dyn Fn()>,
}

impl Item {
    pub fn new(id: &str, label: &str, symbol: &str, action: impl Fn() + 'static) -> Item {
        Item {
            id: id.into(),
            label: label.into(),
            symbol: symbol.into(),
            navigational: false,
            view: None,
            system: false,
            action: Rc::new(action),
        }
    }
    /// A standard AppKit item, by its identifier.
    pub fn system(identifier: &NSString) -> Item {
        Item { system: true, ..Item::new(&identifier.to_string(), "", "", || {}) }
    }
    /// A flexible gap between groups of items.
    pub fn space() -> Item {
        Item::system(unsafe { NSToolbarFlexibleSpaceItemIdentifier })
    }
    /// An item that shows `view` (a segmented control, say) instead of an icon button.
    pub fn with_view(id: &str, label: &str, view: &NSView) -> Item {
        use objc2::Message;
        Item { view: Some(view.retain()), ..Item::new(id, label, "", || {}) }
    }
    pub fn navigational(mut self) -> Item {
        self.navigational = true;
        self
    }
}

pub struct State {
    items: Vec<Item>,
    made: RefCell<HashMap<String, Retained<NSToolbarItem>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPToolbarDelegate"]
    #[ivars = State]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSToolbarDelegate for Delegate {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _toolbar: &NSToolbar, identifier: &NSString, _inserting: bool) -> Option<Retained<NSToolbarItem>> {
            self.make(identifier)
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn default_items(&self, _toolbar: &NSToolbar) -> Retained<NSArray<NSString>> {
            self.identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed_items(&self, _toolbar: &NSToolbar) -> Retained<NSArray<NSString>> {
            self.identifiers()
        }
    }
);

impl Delegate {
    fn make(&self, identifier: &NSString) -> Option<Retained<NSToolbarItem>> {
        let state = self.ivars();
        let spec = state.items.iter().find(|i| i.id == identifier.to_string() && !i.system)?;
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm()), identifier);
        // The label is also the item's accessibility name and its text in the overflow menu.
        item.setLabel(&ns(&spec.label));
        item.setPaletteLabel(&ns(&spec.label));
        item.setToolTip(Some(&ns(&spec.label)));
        item.setNavigational(spec.navigational);
        item.setAutovalidates(false);
        match &spec.view {
            Some(view) => item.setView(Some(view)),
            None => {
                item.setImage(Some(&ui::symbol(&spec.symbol)));
                item.setBordered(true);
                let action = spec.action.clone();
                ui::on(&*item, move |_| action());
            }
        }
        state.made.borrow_mut().insert(spec.id.clone(), item.clone());
        Some(item)
    }

    fn identifiers(&self) -> Retained<NSArray<NSString>> {
        let ids: Vec<_> = self.ivars().items.iter().map(|i| ns(&i.id)).collect();
        NSArray::from_retained_slice(&ids)
    }
}

pub struct Toolbar {
    pub toolbar: Retained<NSToolbar>,
    delegate: Retained<Delegate>,
}

impl Toolbar {
    pub fn new(identifier: &str, items: Vec<Item>) -> Toolbar {
        let delegate = Delegate::alloc(mtm()).set_ivars(State { items, made: RefCell::default() });
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm()), &ns(identifier));
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        Toolbar { toolbar, delegate }
    }

    pub fn item(&self, id: &str) -> Option<Retained<NSToolbarItem>> {
        self.delegate.ivars().made.borrow().get(id).cloned()
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) {
        if let Some(item) = self.item(id) {
            item.setEnabled(enabled);
        }
    }

    /// Show or hide an item (macOS 15 and later; earlier systems disable it instead).
    pub fn set_hidden(&self, id: &str, hidden: bool) {
        if let Some(item) = self.item(id) {
            if item.respondsToSelector(objc2::sel!(setHidden:)) {
                item.setHidden(hidden);
            } else {
                item.setEnabled(!hidden);
            }
        }
    }
}
