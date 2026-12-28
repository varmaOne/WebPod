//! Finds a website's best icon.
//!
//! The page lists what it declares (touch icons, favicons, its web app
//! manifest); candidates are tried largest first until one is sharp enough for
//! an app icon. Nothing is bundled: the icon always comes from the site itself.

use crate::ui::{self, ns};
use crate::{icon, net, web};
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadOnly};
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSData, NSURLRequest, NSURL};
use objc2_web_kit::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Sharp enough to fill an app icon without visible blur.
const GOOD_PIXELS: isize = 128;
const MAX_TRIES: usize = 8;

type Done = Rc<dyn Fn(Option<Retained<NSImage>>)>;

fn absolute(reference: &str, base: &str) -> Option<String> {
    let base = unsafe { NSURL::URLWithString(&ns(base)) }?;
    let url = unsafe { NSURL::URLWithString_relativeToURL(&ns(reference), Some(&base)) }?;
    unsafe { url.absoluteString() }.map(|s| s.to_string())
}

fn largest_size(sizes: &str) -> u32 {
    sizes.split_whitespace().filter_map(|s| s.split(['x', 'X']).next()?.parse().ok()).max().unwrap_or(0)
}

/// Icons listed in a web app manifest, as `(url, pixel size)`.
fn manifest_icons(json: &[u8], manifest_url: &str) -> Vec<(String, u32)> {
    let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    let icons = manifest["icons"].as_array().cloned().unwrap_or_default();
    icons
        .iter()
        .filter_map(|icon| {
            let url = absolute(icon["src"].as_str()?, manifest_url)?;
            Some((url, largest_size(icon["sizes"].as_str().unwrap_or("")).max(192)))
        })
        .collect()
}

/// How good a candidate is: sharp and in colour beats sharp, which beats anything else by size.
fn score(image: &NSImage) -> (bool, bool, isize) {
    let pixels = icon::pixel_width(image);
    let sharp = pixels >= GOOD_PIXELS;
    (sharp && icon::is_colourful(image), sharp, pixels)
}

/// Try candidates in order and keep the best. Stops early at a sharp icon in
/// colour; a sharp one-colour icon is kept in case nothing better turns up
/// (some sites list a monochrome version first, some brands simply are monochrome).
fn fetch_best(urls: Rc<Vec<String>>, index: usize, best: Option<Retained<NSImage>>, done: Done) {
    let Some(url) = urls.get(index).cloned() else { return done(best) };
    net::fetch(&url, move |result| {
        let image = result.ok().and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&bytes)));
        let image = image.filter(|i| icon::pixel_width(i) > 0);
        let best = match (image, best) {
            (Some(new), Some(old)) if score(&new) <= score(&old) => Some(old),
            (Some(new), _) => Some(new),
            (None, old) => old,
        };
        if best.as_ref().is_some_and(|b| score(b).0) {
            done(best)
        } else {
            fetch_best(urls, index + 1, best, done)
        }
    });
}

/// Find the best icon of the page loaded in `view`.
pub fn find(view: &WKWebView, done: impl Fn(Option<Retained<NSImage>>) + 'static) {
    let done: Done = Rc::new(done);
    web::eval(view, "window.__webpod ? window.__webpod.icons() : null", move |json| {
        let page: serde_json::Value = json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let mut candidates: Vec<(String, u32)> = page["icons"]
            .as_array()
            .map(|icons| icons.iter().filter_map(|i| Some((i["url"].as_str()?.to_string(), i["size"].as_u64()? as u32))).collect())
            .unwrap_or_default();
        let done = done.clone();
        let finish = move |mut candidates: Vec<(String, u32)>| {
            candidates.retain(|(url, _)| url.starts_with("http"));
            candidates.sort_by_key(|c| std::cmp::Reverse(c.1)); // stable: declaration order breaks ties
            candidates.dedup_by(|a, b| a.0 == b.0);
            let urls: Vec<String> = candidates.into_iter().map(|(url, _)| url).take(MAX_TRIES).collect();
            fetch_best(Rc::new(urls), 0, None, done.clone());
        };
        match page["manifest"].as_str().map(str::to_string) {
            Some(manifest) => net::fetch(&manifest.clone(), move |result| {
                if let Ok(json) = result {
                    candidates.extend(manifest_icons(&json, &manifest));
                }
                finish(std::mem::take(&mut candidates));
            }),
            None => finish(candidates),
        }
    });
}

fn image_at(url: &str, done: impl FnOnce(Option<Retained<NSImage>>) + 'static) {
    net::fetch(url, move |result| {
        let image = result.ok().and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&bytes)));
        done(image.filter(|i| icon::pixel_width(i) > 0))
    });
}

/// The right icon for a Pod of the website at `url`.
///
/// A known service uses its official native app icon, fetched from the App
/// Store (or an icon its adapter names). Anything else, and any failure, uses
/// the website's own icon: from `view` if the page is already loaded there,
/// otherwise by loading it privately.
pub fn for_pod(url: &str, view: Option<&WKWebView>, done: impl Fn(Option<Retained<NSImage>>) + 'static) {
    use objc2::Message;
    let service = crate::state::with(|a| a.catalog.detect(url).clone());
    let done: Done = Rc::new(done);
    let (page, view) = (url.to_string(), view.map(|v| v.retain()));
    let from_site: Rc<dyn Fn()> = Rc::new({
        let done = done.clone();
        move || {
            let done = done.clone();
            match &view {
                Some(view) => find(view, move |image| done(image)),
                None => discover(&page, move |image| done(image)),
            }
        }
    });
    let or_site = move |image: Option<Retained<NSImage>>| match image {
        Some(image) => done(Some(image)),
        None => from_site(),
    };
    let lookup = service.app_store_id.as_deref().and_then(webpod_core::services::app_store_lookup_url);
    match (service.icon, lookup) {
        (Some(icon), _) => image_at(&icon, or_site),
        (None, Some(lookup)) => {
            net::fetch(&lookup, move |result| match result.ok().and_then(|json| webpod_core::services::app_store_icon(&json)) {
                Some(icon) => image_at(&icon, or_site),
                None => or_site(None),
            })
        }
        (None, None) => or_site(None),
    }
}

thread_local! {
    /// The throwaway web view used by `discover`, kept alive until it reports.
    static SCOUT: RefCell<Option<Retained<WKWebView>>> = const { RefCell::new(None) };
}

/// Find the best icon of the website at `url` without opening a Pod: loads the
/// page in a private, throwaway web view (no profile, nothing saved).
pub fn discover(url: &str, done: impl Fn(Option<Retained<NSImage>>) + 'static) {
    let mtm = ui::mtm();
    let Some(target) = (unsafe { NSURL::URLWithString(&ns(url)) }) else { return done(None) };
    let view = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.setApplicationNameForUserAgent(Some(&ns(&web::safari_token())));
        let shim = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &ns(include_str!("shim.js")),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        config.userContentController().addUserScript(&shim);
        let frame = CGRect::new(CGPoint::ZERO, CGSize::new(1000.0, 700.0));
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
        view.loadRequest(&NSURLRequest::requestWithURL(&target));
        view
    };
    SCOUT.with(|s| *s.borrow_mut() = Some(view.clone()));
    let done: Done = Rc::new(done);
    let ticks = Cell::new(0);
    ui::every(0.4, move || {
        ticks.set(ticks.get() + 1);
        if unsafe { view.isLoading() } && ticks.get() < 40 {
            return true;
        }
        let done = done.clone();
        find(&view, move |image| {
            SCOUT.with(|s| s.borrow_mut().take());
            done(image)
        });
        false
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_icons_resolve_against_the_manifest() {
        let json = br#"{"icons":[{"src":"/img/a-192.png","sizes":"192x192"},{"src":"b.png","sizes":"48x48 512x512"},{"src":"c.svg"},{"sizes":"1x1"}]}"#;
        let icons = manifest_icons(json, "https://example.com/app/manifest.json");
        assert_eq!(
            icons,
            vec![
                ("https://example.com/img/a-192.png".to_string(), 192),
                ("https://example.com/app/b.png".to_string(), 512),
                ("https://example.com/app/c.svg".to_string(), 192),
            ]
        );
        assert!(manifest_icons(b"not json", "https://example.com/").is_empty());
    }

    #[test]
    fn sizes() {
        assert_eq!(largest_size("16x16 180x180 32x32"), 180);
        assert_eq!(largest_size("any"), 0);
    }
}
