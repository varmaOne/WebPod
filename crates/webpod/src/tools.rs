//! Headless commands used by packaging, tests and benchmarks.

use crate::web::{OpenError, PodWeb};
use crate::{icon, state};
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSDate, NSError, NSRunLoop, NSString};
use objc2_web_kit::WKContentWorld;
use std::cell::Cell;
use std::rc::Rc;
use webpod_core::{bundle, services, Pod};

fn spin(seconds: f64) {
    unsafe { NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(seconds)) };
}

fn fail(message: &str) -> ! {
    eprintln!("webpod: {message}");
    std::process::exit(1)
}

/// `--probe <pod-id> <url> <js>`: open the Pod's profile without UI, load `url`,
/// run async `js` (a function body) and print `RESULT <value>`.
/// `WEBPOD_PROBE_WAIT` seconds are waited after load, for pages that render late.
pub fn probe(pod_id: &str, url: &str, js: &str) {
    let mtm = crate::ui::mtm();
    let windowed = std::env::var_os("WEBPOD_PROBE_WINDOW").is_some();
    let policy = if windowed { NSApplicationActivationPolicy::Accessory } else { NSApplicationActivationPolicy::Prohibited };
    NSApplication::sharedApplication(mtm).setActivationPolicy(policy);
    let pod = state::with(|a| match a.store.pod(pod_id) {
        Some(pod) => pod.clone(),
        None => Pod { id: pod_id.into(), url: url.into(), service: a.catalog.detect(url).id.clone(), ..Pod::default() },
    });
    let web = match PodWeb::open(&pod, |_| {}) {
        Ok(web) => web,
        Err(OpenError::InUse) => fail("profile is in use"),
        Err(OpenError::Failed(e)) => fail(&e),
    };
    // Some pages only finish rendering when actually on screen.
    let _window = windowed.then(|| unsafe {
        let frame = objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(60.0, 60.0),
            objc2_core_foundation::CGSize::new(1100.0, 760.0),
        );
        let window = objc2_app_kit::NSWindow::initWithContentRect_styleMask_backing_defer(
            objc2::MainThreadOnly::alloc(mtm),
            frame,
            objc2_app_kit::NSWindowStyleMask::Titled,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window.setContentView(Some(&web.view));
        window.orderFront(None);
        window
    });
    web.load(url);
    spin(0.3);
    while unsafe { web.view.isLoading() } {
        spin(0.1);
    }
    spin(std::env::var("WEBPOD_PROBE_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0));
    let done = Rc::new(Cell::new(false));
    let flag = done.clone();
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        unsafe {
            if let Some(error) = error.as_ref() {
                println!("ERROR {}", error.localizedDescription());
            } else if let Some(result) = result.as_ref() {
                let text: Retained<NSString> = msg_send![result, description];
                println!("RESULT {text}");
            } else {
                println!("RESULT null");
            }
        }
        flag.set(true);
    });
    unsafe {
        web.view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(js),
            None,
            None,
            &WKContentWorld::pageWorld(mtm),
            Some(&block),
        );
    }
    while !done.get() {
        spin(0.1);
    }
    drop(web);
    spin(1.5); // let WebKit flush storage before the process exits
}

/// `--create-pod <name> <url>`: add a Pod and generate its app; prints `<id>\t<app path>`.
pub fn create_pod(name: &str, url: &str) {
    let url = services::normalize_url(url).unwrap_or_else(|e| fail(&e.to_string()));
    let pod = state::with(|a| Pod {
        name: a.store.unique_name(if name.is_empty() { "Pod" } else { name }, ""),
        service: a.catalog.detect(&url).id.clone(),
        url,
        ..Pod::default()
    });
    // The same icon the New Pod sheet would pick.
    NSApplication::sharedApplication(crate::ui::mtm()).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    let found: Rc<Cell<Option<Option<Retained<objc2_app_kit::NSImage>>>>> = Rc::default();
    let slot = found.clone();
    crate::site_icon::for_pod(&pod.url, None, move |image| slot.set(Some(image)));
    let source = loop {
        if let Some(image) = found.take() {
            break image;
        }
        spin(0.1);
    };
    let icns = icon::save(&pod, source.as_deref());
    let app = bundle::generate(&state::paths(), &pod, &state::runtime_exe(), Some(&icns), state::version())
        .unwrap_or_else(|e| fail(&e.to_string()));
    state::with(|a| a.store.upsert(pod.clone())).unwrap_or_else(|e| fail(&e.to_string()));
    println!("{}\t{}", pod.id, app.display());
}

/// `--render-icon <dir>`: write WebPod's own `AppIcon.icns` and a preview PNG into `dir`.
pub fn render_icon(dir: &str) {
    let dir = std::path::Path::new(dir);
    let write = |name: &str, bytes: Vec<u8>| std::fs::write(dir.join(name), bytes).unwrap_or_else(|e| fail(&e.to_string()));
    write("AppIcon.icns", icon::icns(&icon::draw_logo));
    write("AppIcon.png", icon::png(&icon::bitmap(1024, &icon::draw_logo)));
}

/// `--site-icon <url> <out.png> [name]`: find the icon a Pod for this website gets and write it.
pub fn site_icon(url: &str, out: &str, name: &str) {
    NSApplication::sharedApplication(crate::ui::mtm()).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    let url = services::normalize_url(url).unwrap_or_else(|e| fail(&e.to_string()));
    let done = Rc::new(Cell::new(false));
    let (flag, out, name) = (done.clone(), out.to_string(), name.to_string());
    crate::site_icon::for_pod(&url, None, move |image| {
        match &image {
            Some(image) => println!("source: {} px", icon::pixel_width(image)),
            None => println!("source: none (letter mark)"),
        }
        let png = icon::png(&icon::bitmap(512, &|| icon::draw_pod(image.as_deref(), &name)));
        std::fs::write(&out, png).unwrap_or_else(|e| fail(&e.to_string()));
        flag.set(true);
    });
    while !done.get() {
        spin(0.1);
    }
}
