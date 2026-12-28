//! Small HTTP GET helper on NSURLSession (system proxy, TLS and trust settings).

use crate::ui::ns;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2_foundation::*;
use std::cell::Cell;

const MAX_BYTES: usize = 8 * 1024 * 1024;

thread_local! {
    // Completion handlers are delivered on the main queue, so callers may touch UI.
    static SESSION: Retained<NSURLSession> = unsafe {
        NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
            &NSURLSessionConfiguration::ephemeralSessionConfiguration(),
            None,
            Some(&NSOperationQueue::mainQueue()),
        )
    };
}

/// Fetch `url`; `done` runs on the main thread with the body or an error message.
pub fn fetch(url: &str, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
    let Some(url) = (url.starts_with("http")).then(|| unsafe { NSURL::URLWithString(&ns(url)) }).flatten() else {
        return done(Err("not a web address".into()));
    };
    let done = Cell::new(Some(done));
    let block = RcBlock::new(move |data: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
        let Some(done) = done.take() else { return };
        let result = unsafe {
            let status = response.as_ref().and_then(|r| r.downcast_ref::<NSHTTPURLResponse>()).map_or(200, |r| r.statusCode());
            match (data.as_ref(), error.as_ref()) {
                (_, Some(error)) => Err(error.localizedDescription().to_string()),
                (Some(data), None) if (200..300).contains(&status) && data.length() <= MAX_BYTES => Ok(data.to_vec()),
                _ => Err(format!("request failed (HTTP {status})")),
            }
        };
        done(result)
    });
    SESSION.with(|session| unsafe { session.dataTaskWithURL_completionHandler(&url, &block).resume() });
}
