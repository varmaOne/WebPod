//! Application delegate shared by the Hub and standalone Pods.

use crate::ui::mtm;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSAppearance, NSApplication, NSApplicationDelegate};
use objc2_foundation::NSNotification;
use std::cell::Cell;

pub struct Hooks {
    /// Quit when the last window closes (a Pod that should not linger in the background).
    pub quit_with_last_window: Cell<bool>,
    /// The Dock icon was clicked.
    pub reopen: Box<dyn Fn()>,
    /// The app became active (true) or inactive (false).
    pub active: Box<dyn Fn(bool)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPAppDelegate"]
    #[ivars = Hooks]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn quit_after_last_window(&self, _app: &NSApplication) -> bool {
            self.ivars().quit_with_last_window.get()
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            (self.ivars().reopen)();
            false
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn became_active(&self, _n: &NSNotification) {
            (self.ivars().active)(true)
        }

        #[unsafe(method(applicationDidResignActive:))]
        fn resigned_active(&self, _n: &NSNotification) {
            (self.ivars().active)(false)
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_state(&self, _app: &NSApplication) -> bool {
            true
        }
    }
);

/// Install the delegate for the life of the process.
pub fn install(hooks: Hooks) -> Retained<AppDelegate> {
    let delegate = AppDelegate::alloc(mtm()).set_ivars(hooks);
    let delegate: Retained<AppDelegate> = unsafe { msg_send![super(delegate), init] };
    NSApplication::sharedApplication(mtm()).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    std::mem::forget(delegate.clone()); // NSApplication holds its delegate weakly
    delegate
}

/// `system`, `light` or `dark`.
pub fn apply_appearance(choice: &str) {
    let name = match choice {
        "light" => Some(unsafe { objc2_app_kit::NSAppearanceNameAqua }),
        "dark" => Some(unsafe { objc2_app_kit::NSAppearanceNameDarkAqua }),
        _ => None,
    };
    let appearance = name.and_then(NSAppearance::appearanceNamed);
    NSApplication::sharedApplication(mtm()).setAppearance(appearance.as_deref());
}
