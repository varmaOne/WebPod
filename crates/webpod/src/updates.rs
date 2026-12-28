//! Updates, all managed by the Hub:
//!
//! - the app itself, through Sparkle (signed appcast, background download,
//!   verified install, stable and beta channels);
//! - service configurations, fetched separately and verified with the same key;
//! - developer mode: build from source, test, verify and install.
//!
//! Sparkle is loaded at runtime from the Hub's bundle, so Pod apps (which share
//! this binary but have no frameworks) never depend on it.

use crate::{net, state, ui};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSBundle, NSSet, NSString};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc;
use webpod_core::{devmode, Catalog};

thread_local! {
    static CONTROLLER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPUpdaterDelegate"]
    struct UpdaterDelegate;

    unsafe impl NSObjectProtocol for UpdaterDelegate {}

    impl UpdaterDelegate {
        /// SPUUpdaterDelegate: which non-default channels this user accepts.
        #[unsafe(method_id(allowedChannelsForUpdater:))]
        fn allowed_channels(&self, _updater: &AnyObject) -> Retained<NSSet<NSString>> {
            if state::with(|a| a.store.settings.beta_channel) {
                NSSet::from_retained_slice(&[ui::ns("beta")])
            } else {
                NSSet::new()
            }
        }
    }
);

/// The public Ed25519 key updates must be signed with (set at packaging time).
fn public_key() -> Option<String> {
    state::info("SUPublicEDKey")
}

/// The folder the update feed lives in; service configurations are published beside it.
fn feed_base() -> Option<String> {
    let feed = state::info("SUFeedURL")?;
    feed.starts_with("https://").then(|| feed.rsplit_once('/').map(|(base, _)| base.to_string())).flatten()
}

/// Whether this build can update itself.
pub fn available() -> bool {
    public_key().is_some() && state::info("SUFeedURL").is_some()
}

/// Start the updater (if this build is configured for updates) and refresh service configs.
pub fn start() {
    if available() {
        let frameworks = NSBundle::mainBundle().privateFrameworksPath().map(|p| p.to_string()).unwrap_or_default();
        let loaded = NSBundle::bundleWithPath(&ui::ns(&format!("{frameworks}/Sparkle.framework"))).is_some_and(|b| unsafe { b.load() });
        if let (true, Some(class)) = (loaded, AnyClass::get(c"SPUStandardUpdaterController")) {
            let delegate: Retained<UpdaterDelegate> = unsafe { msg_send![UpdaterDelegate::alloc(ui::mtm()), init] };
            let controller: Retained<AnyObject> = unsafe {
                let alloc: Allocated<AnyObject> = msg_send![class, alloc];
                msg_send![alloc, initWithStartingUpdater: true, updaterDelegate: &*delegate, userDriverDelegate: std::ptr::null::<AnyObject>()]
            };
            std::mem::forget(delegate); // Sparkle holds its delegate weakly
            CONTROLLER.with(|c| *c.borrow_mut() = Some(controller));
            apply_settings();
        }
    }
    if state::with(|a| a.store.settings.auto_update_services) {
        update_services(false);
    }
}

pub fn apply_settings() {
    let s = state::with(|a| a.store.settings.clone());
    CONTROLLER.with(|c| {
        if let Some(controller) = c.borrow().as_ref() {
            unsafe {
                let updater: Retained<AnyObject> = msg_send![&**controller, updater];
                let _: () = msg_send![&*updater, setAutomaticallyChecksForUpdates: s.auto_update];
                let _: () = msg_send![&*updater, setAutomaticallyDownloadsUpdates: s.auto_download];
            }
        }
    });
}

pub fn check_now() {
    let controller = CONTROLLER.with(|c| c.borrow().clone());
    match controller {
        Some(controller) => unsafe {
            let _: () = msg_send![&*controller, checkForUpdates: std::ptr::null::<AnyObject>()];
        },
        None => ui::alert("Updates aren’t set up in this build", "Release builds of WebPod update themselves. This build was made locally; use Developer mode in Settings to rebuild from source."),
    }
}

/// Fetch the service catalog and its signature, verify, and install it if it is newer.
/// `interactive` reports the outcome; background checks stay silent.
pub fn update_services(interactive: bool) {
    let report = move |title: &str, text: &str| {
        if interactive {
            ui::alert(title, text)
        }
    };
    let (Some(key), Some(base)) = (public_key(), feed_base()) else {
        return report(
            "Service updates aren’t set up in this build",
            "They are verified with the update key, which only release builds include.",
        );
    };
    net::fetch(&format!("{base}/services.json"), move |catalog| {
        let Ok(catalog) = catalog else {
            return report("Could not check for service updates", "Check your internet connection and try again.");
        };
        net::fetch(&format!("{base}/services.json.sig"), move |signature| {
            let signature = String::from_utf8(signature.unwrap_or_default()).unwrap_or_default();
            match Catalog::install_update(&state::paths(), &catalog, &signature, &key) {
                Ok(version) => {
                    state::with(|a| a.catalog = Catalog::load(&a.store.paths));
                    report(
                        "Services updated",
                        &format!("Service integrations are now at version {version}. Pods pick this up the next time they open."),
                    );
                }
                Err(e) => report("Services are up to date", &format!("Nothing was installed: {e}.")),
            }
        });
    });
}

// ---------------------------------------------------------------- developer mode

pub fn default_source_dir() -> PathBuf {
    state::paths().root.join("Source")
}

fn source_dir() -> PathBuf {
    let dir = state::with(|a| a.store.settings.source_dir.clone());
    if dir.trim().is_empty() {
        default_source_dir()
    } else {
        PathBuf::from(dir.trim())
    }
}

fn installed_app() -> Option<PathBuf> {
    let app = state::bundle_path();
    if app.is_none() {
        ui::alert("WebPod isn’t running from an app", "Install a WebPod.app build first; developer builds replace that app.");
    }
    app
}

fn relaunch(app: &std::path::Path) {
    let _ = std::process::Command::new("/bin/sh").args(["-c", "sleep 1; /usr/bin/open \"$0\""]).arg(app).spawn();
    NSApplication::sharedApplication(ui::mtm()).terminate(None);
}

/// Fetch, (optionally) update dependencies, test, build, verify, then install and relaunch.
pub fn dev_build() {
    let s = state::with(|a| a.store.settings.clone());
    if !s.developer_mode {
        return ui::alert("Developer mode is off", "Turn on Developer mode first.");
    }
    let Some(target) = installed_app() else { return };
    let source = source_dir();
    let steps = devmode::steps(&source, s.dev_update_deps);
    if let Some(key) = public_key() {
        // Keep the installed app's update key, so a developer build can still receive updates.
        std::env::set_var("SPARKLE_PUBLIC_KEY", key);
    }

    let mtm = ui::mtm();
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
    let frame = CGRect::new(CGPoint::ZERO, CGSize::new(760.0, 460.0));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false)
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&ui::ns("Developer Build"));
    let scroll = NSTextView::scrollableTextView(mtm);
    let text = scroll.documentView().and_then(|v| v.downcast::<NSTextView>().ok()).expect("text view");
    text.setEditable(false);
    text.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(NSFont::smallSystemFontSize(), unsafe { NSFontWeightRegular })));
    window.setContentView(Some(&scroll));
    window.center();
    window.makeKeyAndOrderFront(None);

    // The pipeline runs off the main thread; lines come back over a channel.
    let (tx, rx) = mpsc::channel::<Result<String, Option<String>>>();
    std::thread::spawn(move || {
        let lines = tx.clone();
        let result = devmode::run(&steps, |line| drop(lines.send(Ok(line.to_string()))));
        let _ = tx.send(Err(result.err().map(|e| e.to_string())));
    });
    let log = RefCell::new(String::new());
    ui::every(0.2, move || {
        let mut finished = None;
        let mut changed = false;
        for message in rx.try_iter() {
            match message {
                Ok(line) => {
                    log.borrow_mut().push_str(&line);
                    log.borrow_mut().push('\n');
                    changed = true;
                }
                Err(outcome) => finished = Some(outcome),
            }
        }
        if changed {
            text.setString(&ui::ns(&log.borrow()));
            unsafe { text.scrollToEndOfDocument(None) };
        }
        match finished {
            None => true,
            Some(Some(error)) => {
                ui::alert("The build did not pass", &format!("{error}. Nothing was installed."));
                false
            }
            Some(None) => {
                if ui::confirm(
                    "Build verified",
                    "Tests passed and the build verified. Install it and relaunch WebPod?",
                    "Install and Relaunch",
                    false,
                ) {
                    match devmode::install(&devmode::built_app(&source), &target) {
                        Ok(()) => relaunch(&target),
                        Err(e) => ui::alert("Could not install the build", &e.to_string()),
                    }
                }
                false
            }
        }
    });
}

/// Go back to the build that was installed before the last developer build.
pub fn dev_restore() {
    let Some(target) = installed_app() else { return };
    if !ui::confirm(
        "Restore the previous build?",
        "WebPod will relaunch with the build that was installed before your last developer build.",
        "Restore",
        false,
    ) {
        return;
    }
    match devmode::restore_previous(&target) {
        Ok(()) => relaunch(&target),
        Err(e) => ui::alert("Could not restore", &e.to_string()),
    }
}
