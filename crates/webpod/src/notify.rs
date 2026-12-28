//! Native macOS notifications for web notifications raised inside Pods.

use crate::state;
use crate::ui::ns;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{NSError, NSOperationQueue};
use objc2_user_notifications::*;
use std::cell::RefCell;

type ClickHandler = Box<dyn Fn(&str)>;

thread_local! {
    static ON_CLICK: RefCell<Option<ClickHandler>> = const { RefCell::new(None) };
}

define_class!(
    // The system may call this delegate off the main thread, so it holds no state
    // and forwards clicks to the main queue.
    #[unsafe(super(NSObject))]
    #[name = "WPNotifyDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            let identifier = response.notification().request().identifier().to_string();
            let block = RcBlock::new(move || {
                ON_CLICK.with(|c| {
                    if let Some(f) = c.borrow().as_ref() {
                        f(&identifier)
                    }
                })
            });
            unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
            done.call(());
        }
    }
);

/// Notifications need a bundled, signed app; `cargo run` builds have neither.
pub fn available() -> bool {
    state::bundle_id().is_some()
}

/// Ask for permission and route notification clicks to `on_click(identifier)`.
pub fn start(on_click: impl Fn(&str) + 'static) {
    if !available() {
        return;
    }
    ON_CLICK.with(|c| *c.borrow_mut() = Some(Box::new(on_click)));
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    std::mem::forget(delegate); // the center holds its delegate weakly
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge;
    let done = RcBlock::new(|granted: Bool, error: *mut NSError| {
        if !granted.as_bool() {
            let reason = unsafe { error.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "not allowed in System Settings".into());
            eprintln!("webpod: notifications are off: {reason}");
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(options, &done);
}

pub fn post(identifier: &str, title: &str, subtitle: &str, body: &str, sound: bool) {
    if !available() {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&ns(title));
    content.setSubtitle(&ns(subtitle));
    content.setBody(&ns(body));
    if sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&ns(identifier), &content, None);
    let done = RcBlock::new(|error: *mut NSError| {
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!("webpod: could not show a notification: {}", error.localizedDescription());
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, Some(&done));
}

/// Debug builds only: print the authorization state and how many notifications were delivered.
#[cfg(debug_assertions)]
pub fn debug_report() {
    if !available() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.getNotificationSettingsWithCompletionHandler(&RcBlock::new(|settings: std::ptr::NonNull<UNNotificationSettings>| {
        eprintln!("debug_notify authorization={:?}", unsafe { settings.as_ref() }.authorizationStatus());
    }));
    center.getDeliveredNotificationsWithCompletionHandler(&RcBlock::new(
        |delivered: std::ptr::NonNull<objc2_foundation::NSArray<UNNotification>>| {
            eprintln!("debug_notify delivered={}", unsafe { delivered.as_ref() }.count());
        },
    ));
}
