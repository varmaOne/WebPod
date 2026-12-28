//! Process-wide state. Everything here is main-thread only.

use objc2_foundation::{NSBundle, NSProcessInfo, NSString};
use std::cell::RefCell;
use std::path::PathBuf;
use webpod_core::{Catalog, Paths, Store};

pub struct App {
    pub store: Store,
    pub catalog: Catalog,
}

thread_local! {
    static APP: RefCell<App> = RefCell::new({
        let paths = Paths::from_env();
        App { catalog: Catalog::load(&paths), store: Store::load(paths) }
    });
}

/// Borrow the app state. Keep the closure short and never call UI code from
/// inside it: UI callbacks re-enter here.
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|app| f(&mut app.borrow_mut()))
}

pub fn paths() -> Paths {
    with(|a| a.store.paths.clone())
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The shared runtime executable that Pod apps are cloned from: this binary.
pub fn runtime_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

pub fn bundle_id() -> Option<String> {
    NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string())
}

/// What WebKit keys this app's data by: the bundle id, or the process name when unbundled.
pub fn app_identifier() -> String {
    bundle_id().unwrap_or_else(|| NSProcessInfo::processInfo().processName().to_string())
}

/// A string from the main bundle's Info.plist.
pub fn info(key: &str) -> Option<String> {
    let value = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key))?;
    value.downcast::<NSString>().ok().map(|s| s.to_string()).filter(|s| !s.is_empty())
}

/// The installed `.app` this process runs from, if it is bundled.
pub fn bundle_path() -> Option<PathBuf> {
    let path = PathBuf::from(NSBundle::mainBundle().bundlePath().to_string());
    (path.extension().is_some_and(|e| e == "app")).then_some(path)
}
