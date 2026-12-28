//! Messages between the Hub and standalone Pods (separate processes), sent as
//! distributed notifications:
//!
//! - `unread|<pod>|<count>`: a Pod's unread count changed (Hub shows sidebar badges)
//! - `release|<pod>|`: whoever has this Pod's profile open should let go of it,
//!   because the Pod is moving between standalone and unified mode
//!
//! Any local process can post these, so they only ever carry hints: the worst a
//! forged message does is close a Pod window or show a wrong badge.

use crate::ui::ns;
use block2::RcBlock;
use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSOperationQueue, NSString};

const NAME: &str = "one.varma.webpod.ipc";

pub fn post(kind: &str, pod_id: &str, value: &str) {
    unsafe {
        NSDistributedNotificationCenter::defaultCenter().postNotificationName_object_userInfo_deliverImmediately(
            &ns(NAME),
            Some(&ns(&format!("{kind}|{pod_id}|{value}"))),
            None,
            true,
        );
    }
}

/// Call `f(kind, pod_id, value)` on the main thread for every message, for the life of the process.
pub fn listen(f: impl Fn(&str, &str, &str) + 'static) {
    let block = RcBlock::new(move |notification: std::ptr::NonNull<NSNotification>| {
        let object = unsafe { notification.as_ref().object() };
        let Some(text) = object.and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string()) else { return };
        let mut parts = text.splitn(3, '|');
        if let (Some(kind), Some(id), Some(value)) = (parts.next(), parts.next(), parts.next()) {
            f(kind, id, value)
        }
    });
    let observer = unsafe {
        NSDistributedNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&ns(NAME)),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    std::mem::forget(observer);
}
