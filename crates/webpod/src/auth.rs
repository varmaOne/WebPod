//! Touch ID lock: a blurred cover over a Pod (or the Hub) until the user
//! authenticates. Falls back to the login password where Touch ID is missing.

use crate::ui::{self, mtm, ns};
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::Bool;
use objc2_app_kit::*;
use objc2_foundation::{NSError, NSOperationQueue};
use objc2_local_authentication::{LAContext, LAPolicy};
use std::cell::Cell;
use std::rc::Rc;

const COVER_ID: &str = "one.varma.webpod.lock";

/// Ask for Touch ID / password; `done(success)` runs on the main thread.
pub fn authenticate(reason: &str, done: impl FnOnce(bool) + 'static) {
    let done = Rc::new(Cell::new(Some(done)));
    let reply = RcBlock::new(move |ok: Bool, _error: *mut NSError| {
        // The reply arrives on a private queue; only touch `done` on the main queue.
        let (done, ok) = (done.clone(), ok.as_bool());
        let main = RcBlock::new(move || {
            if let Some(done) = done.take() {
                done(ok)
            }
        });
        unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&main) };
    });
    unsafe {
        let context = LAContext::new();
        context.evaluatePolicy_localizedReason_reply(LAPolicy::DeviceOwnerAuthentication, &ns(reason), &reply);
    }
}

fn cover_of(parent: &NSView) -> Option<Retained<NSView>> {
    parent.subviews().iter().find(|v| v.identifier().is_some_and(|i| i.to_string() == COVER_ID))
}

pub fn is_locked(parent: &NSView) -> bool {
    cover_of(parent).is_some()
}

/// Cover `parent` until the user unlocks `name`, then run `unlocked`.
/// A no-op if it is already covered.
pub fn lock(parent: &NSView, name: &str, unlocked: impl Fn() + 'static) {
    if is_locked(parent) {
        return;
    }
    unsafe {
        let cover = NSVisualEffectView::new(mtm());
        cover.setMaterial(NSVisualEffectMaterial::FullScreenUI);
        cover.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        cover.setState(NSVisualEffectState::Active);
        cover.setIdentifier(Some(&ns(COVER_ID)));

        let icon = NSImageView::imageViewWithImage(&ui::symbol("lock.fill"), mtm());
        icon.setSymbolConfiguration(Some(&NSImageSymbolConfiguration::configurationWithPointSize_weight(44.0, NSFontWeightRegular)));
        icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        let title = ui::title(&format!("{name} Is Locked"), NSFontTextStyleTitle1);

        let weak = Weak::from_retained(&cover);
        let reason = format!("unlock {name}");
        let unlocked = Rc::new(unlocked);
        let unlock = Rc::new(move || {
            let (weak, unlocked) = (weak.clone(), unlocked.clone());
            authenticate(&reason, move |ok| {
                if let (true, Some(cover)) = (ok, weak.load()) {
                    cover.removeFromSuperview();
                    unlocked();
                }
            });
        });
        let again = unlock.clone();
        let button = ui::button("Unlock…", move |_| again());
        button.setKeyEquivalent(&ns("\r"));
        button.setControlSize(NSControlSize::Large);

        let stack = ui::vstack(&[ui::view(&*icon), ui::view(&*title), ui::view(&*button)], ui::sp::M);
        stack.setAlignment(NSLayoutAttribute::CenterX);
        ui::fill(parent, &cover, 0.0);
        ui::center(&cover, &stack);
        unlock();
    }
}
