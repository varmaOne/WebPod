//! The Pod runtime's web layer: a WKWebView bound to one Pod's isolated,
//! persistent profile, plus the delegates that give it native behaviour
//! (external links, downloads, file pickers, notifications, unread counts).
//! Used identically by standalone Pods, unified tabs and the New Pod sheet.

use crate::state;
use crate::ui::{mtm, ns};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::*;
use objc2_web_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use webpod_core::profile::{self, ProfileLock};
use webpod_core::services::{self, External};
use webpod_core::{Pod, Service};

pub enum WebEvent {
    /// The page title changed (carries the unread count for most services).
    Title(String),
    /// Back/forward availability changed.
    NavState,
    /// The page raised a web notification.
    Notify { id: i64, title: String, body: String },
}

pub struct DelegateState {
    master_key: Vec<u8>,
    pod_url: String,
    service: Service,
    events: Box<dyn Fn(WebEvent)>,
    last_download: RefCell<String>,
}

const OBSERVED: [&str; 3] = ["title", "canGoBack", "canGoForward"];

thread_local! {
    /// The web view menu commands (Reload, Back, Zoom...) act on.
    static CURRENT: RefCell<Option<Retained<WKWebView>>> = const { RefCell::new(None) };
    /// Profile locks of views closed a moment ago; see `Drop for PodWeb`.
    static LINGERING: RefCell<HashMap<String, ProfileLock>> = RefCell::new(HashMap::new());
}

pub fn current() -> Option<Retained<WKWebView>> {
    CURRENT.with(|c| c.borrow().clone())
}

pub fn set_current(view: Option<&WKWebView>) {
    CURRENT.with(|c| *c.borrow_mut() = view.map(|v| v.retain()));
}

fn url_string(request: &NSURLRequest) -> String {
    unsafe { request.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default() }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WPWebDelegate"]
    #[ivars = DelegateState]
    pub struct WebDelegate;

    unsafe impl NSObjectProtocol for WebDelegate {}

    impl WebDelegate {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(&self, key_path: *mut NSString, object: *mut AnyObject, _change: *mut AnyObject, _context: *mut c_void) {
            let (Some(key), false) = (unsafe { key_path.as_ref() }, object.is_null()) else { return };
            if key.to_string() == "title" {
                let title: Option<Retained<NSString>> = unsafe { msg_send![object, title] };
                (self.ivars().events)(WebEvent::Title(title.map(|t| t.to_string()).unwrap_or_default()));
            } else {
                (self.ivars().events)(WebEvent::NavState);
            }
        }
    }

    impl WebDelegate {
        /// WebKit asks its navigation delegate for the WebCrypto master key before
        /// falling back to a per-app key in the login keychain. See `profile::master_key`.
        #[unsafe(method_id(_webCryptoMasterKeyForWebView:))]
        fn web_crypto_master_key(&self, _web: &WKWebView) -> Retained<NSData> {
            NSData::with_bytes(&self.ivars().master_key)
        }
    }

    unsafe impl WKNavigationDelegate for WebDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(&self, _web: &WKWebView, action: &WKNavigationAction, decide: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let state = self.ivars();
            let url = unsafe { url_string(&action.request()) };
            let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
            let main_frame = unsafe { action.targetFrame().is_none_or(|f| f.isMainFrame()) };
            let policy = if unsafe { action.shouldPerformDownload() } {
                WKNavigationActionPolicy::Download
            } else if !matches!(scheme.as_str(), "http" | "https" | "about" | "blob" | "data") {
                // A link out of the web (mailto:, another app). A page must not be able to
                // open local files or arbitrary apps on its own, so this is never automatic.
                let clicked = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
                match services::external_scheme(&scheme) {
                    External::Open if clicked && main_frame => crate::ui::open_url(&url),
                    External::Open | External::Ask if main_frame => {
                        let shown: String = url.chars().take(120).collect();
                        let target = url.clone();
                        crate::ui::confirm_then("This website wants to open another app", &shown, "Open", false, move || crate::ui::open_url(&target));
                    }
                    _ => {}
                }
                WKNavigationActionPolicy::Cancel
            } else if main_frame
                && unsafe { action.navigationType() } == WKNavigationType::LinkActivated
                && scheme.starts_with("http")
                && !state.service.is_internal(&state.pod_url, &url)
            {
                // A link the user clicked that leaves the service opens in their browser.
                crate::ui::open_url(&url);
                WKNavigationActionPolicy::Cancel
            } else {
                WKNavigationActionPolicy::Allow
            };
            decide.call((policy,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(&self, _web: &WKWebView, response: &WKNavigationResponse, decide: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            let showable = unsafe { response.canShowMIMEType() };
            decide.call((if showable { WKNavigationResponsePolicy::Allow } else { WKNavigationResponsePolicy::Download },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, _web: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, _web: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            // -999: cancelled, 102: turned into a download. Neither is a failure to show.
            let code = unsafe { error.code() };
            if code == -999 || code == 102 {
                return;
            }
            let url = unsafe {
                error.userInfo().objectForKey(ns("NSErrorFailingURLStringKey").as_ref()).and_then(|v| v.downcast::<NSString>().ok())
            };
            let url = url.map(|u| u.to_string()).unwrap_or_else(|| self.ivars().pod_url.clone());
            let html = format!(
                r#"<meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark">
<body style="font:-apple-system-body;display:flex;height:90vh;align-items:center;justify-content:center;text-align:center">
<div><h2 style="font-weight:600">Can’t open this page</h2><p style="opacity:.6">{}</p>
<p><a href="{}" style="text-decoration:none">Try Again</a></p></div></body>"#,
                esc(&unsafe { error.localizedDescription() }.to_string()),
                esc(&url)
            );
            unsafe { web.loadHTMLString_baseURL(&ns(&html), None) };
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn content_process_died(&self, web: &WKWebView) {
            unsafe { web.reload() };
        }
    }

    unsafe impl WKUIDelegate for WebDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(&self, web: &WKWebView, _config: &WKWebViewConfiguration, action: &WKNavigationAction, _features: &WKWindowFeatures) -> Option<Retained<WKWebView>> {
            // target=_blank / window.open: stay in this view for the service's own pages, otherwise use the browser.
            let state = self.ivars();
            let request = unsafe { action.request() };
            let url = url_string(&request);
            if state.service.is_internal(&state.pod_url, &url) {
                unsafe { web.loadRequest(&request) };
            } else if url.starts_with("http") {
                crate::ui::open_url(&url);
            }
            None
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn js_alert(&self, _web: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &block2::DynBlock<dyn Fn()>) {
            crate::ui::alert_modal(&message.to_string(), "");
            done.call(());
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn js_confirm(&self, _web: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &block2::DynBlock<dyn Fn(Bool)>) {
            done.call((Bool::new(crate::ui::confirm(&message.to_string(), "", "OK", false)),));
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_permission(&self, _web: &WKWebView, origin: &WKSecurityOrigin, _frame: &WKFrameInfo, _kind: WKMediaCaptureType, decide: &block2::DynBlock<dyn Fn(WKPermissionDecision)>) {
            // The service itself may use camera/mic (macOS still asks the user once per app);
            // embedded third parties get an explicit prompt.
            let state = self.ivars();
            let host = unsafe { origin.host() }.to_string();
            let own = state.service.is_internal(&state.pod_url, &format!("https://{host}/"));
            decide.call((if own { WKPermissionDecision::Grant } else { WKPermissionDecision::Prompt },));
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(&self, _web: &WKWebView, parameters: &WKOpenPanelParameters, _frame: &WKFrameInfo, done: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>) {
            unsafe {
                let panel = NSOpenPanel::openPanel(mtm());
                panel.setAllowsMultipleSelection(parameters.allowsMultipleSelection());
                panel.setCanChooseDirectories(parameters.allowsDirectories());
                if panel.runModal() == NSModalResponseOK {
                    done.call((Retained::as_ptr(&panel.URLs()) as *mut _,));
                } else {
                    done.call((std::ptr::null_mut(),));
                }
            }
        }
    }

    unsafe impl WKScriptMessageHandler for WebDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // The shim posts JSON strings; anything else is ignored.
            let Ok(body) = unsafe { message.body() }.downcast::<NSString>() else { return };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&body.to_string()) else { return };
            if json["t"] == "notify" {
                let text = |k: &str| json[k].as_str().unwrap_or("").chars().take(500).collect::<String>();
                (self.ivars().events)(WebEvent::Notify { id: json["id"].as_i64().unwrap_or(0), title: text("title"), body: text("body") });
            }
        }
    }

    unsafe impl WKDownloadDelegate for WebDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn download_destination(&self, _download: &WKDownload, _response: &NSURLResponse, suggested: &NSString, done: &block2::DynBlock<dyn Fn(*mut NSURL)>) {
            let path = download_path(&suggested.to_string());
            *self.ivars().last_download.borrow_mut() = path.clone();
            let url = unsafe { NSURL::fileURLWithPath(&ns(&path)) };
            done.call((Retained::as_ptr(&url) as *mut _,));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn download_finished(&self, _download: &WKDownload) {
            // Bounces the Downloads stack in the Dock, like Safari does.
            let path = self.ivars().last_download.borrow().clone();
            unsafe {
                NSDistributedNotificationCenter::defaultCenter().postNotificationName_object(&ns("com.apple.DownloadFileFinished"), Some(&ns(&path)));
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_failed(&self, _download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            crate::ui::alert("Download failed", &unsafe { error.localizedDescription() }.to_string());
        }
    }
);

/// A free path in ~/Downloads for a file name suggested by a website (never trusted as a path).
fn download_path(suggested: &str) -> String {
    let name = std::path::Path::new(suggested).file_name().map(|n| n.to_string_lossy().into_owned());
    let name = name.filter(|n| !n.starts_with('.')).unwrap_or_else(|| "download".into());
    let dir = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads");
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    (0..)
        .map(|i| if i == 0 { dir.join(&name) } else { dir.join(format!("{stem} ({i}){ext}")) })
        .find(|p| !p.exists())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Evaluate JavaScript in any web view and pass a string result (or None) to `done`.
pub fn eval(view: &WKWebView, js: &str, done: impl Fn(Option<String>) + 'static) {
    let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
        let text = unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string());
        done(text)
    });
    unsafe { view.evaluateJavaScript_completionHandler(&ns(js), Some(&block)) };
}

/// The user agent suffix that makes WKWebView present as Safari (its default lacks the token many sites test for).
pub fn safari_token() -> String {
    format!("Version/{} Safari/605.1.15", state::with(|a| a.catalog.safari_version.clone()))
}

/// A live web view for one Pod. Dropping it closes the page and frees the profile.
pub struct PodWeb {
    pub view: Retained<WKWebView>,
    delegate: Retained<WebDelegate>,
    lock: Option<ProfileLock>,
    pod_id: String,
    pub pod_url: String,
}

/// Why a Pod could not be opened.
pub enum OpenError {
    /// The profile is open in another app (the Hub or the standalone Pod).
    InUse,
    Failed(String),
}

impl PodWeb {
    pub fn open(pod: &Pod, events: impl Fn(WebEvent) + 'static) -> Result<PodWeb, OpenError> {
        let paths = state::paths();
        let (service, inspector) = state::with(|a| (a.catalog.get(&pod.service).clone(), a.store.settings.web_inspector));
        let fail = |e: webpod_core::Error| OpenError::Failed(e.to_string());
        // Reopening a profile this process closed a moment ago reuses its lock.
        let lingering = LINGERING.with(|l| l.borrow_mut().remove(&pod.id));
        let Some(lock) = lingering.map_or_else(|| ProfileLock::try_acquire(&paths, &pod.id).map_err(fail), |l| Ok(Some(l)))? else {
            return Err(OpenError::InUse);
        };
        // Must happen before WebKit first touches the store's directory.
        profile::link(&paths, &state::app_identifier(), &pod.id).map_err(fail)?;
        let master_key = profile::master_key(&paths, &pod.id).map_err(fail)?;

        let mtm = mtm();
        unsafe {
            let Some(uuid) = NSUUID::initWithUUIDString(NSUUID::alloc(), &ns(&pod.id)) else {
                return Err(OpenError::Failed("invalid pod id".into()));
            };
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm));
            config.setApplicationNameForUserAgent(Some(&ns(&safari_token())));
            config.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
            config.preferences().setElementFullscreenEnabled(true);

            let delegate = WebDelegate::alloc(mtm).set_ivars(DelegateState {
                master_key,
                pod_url: pod.url.clone(),
                service: service.clone(),
                events: Box::new(events),
                last_download: RefCell::default(),
            });
            let delegate: Retained<WebDelegate> = msg_send![super(delegate), init];

            let scripts = config.userContentController();
            let add = |source: &str, time| {
                let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(mtm), &ns(source), time, true);
                scripts.addUserScript(&script);
            };
            add(include_str!("shim.js"), WKUserScriptInjectionTime::AtDocumentStart);
            if let Some(css) = &service.css {
                let css = serde_json::to_string(css).unwrap_or_default();
                add(
                    &format!("document.head.appendChild(Object.assign(document.createElement('style'),{{textContent:{css}}}))"),
                    WKUserScriptInjectionTime::AtDocumentEnd,
                );
            }
            if let Some(js) = &service.js {
                add(js, WKUserScriptInjectionTime::AtDocumentEnd);
            }
            scripts.addScriptMessageHandler_name(ProtocolObject::from_ref(&*delegate), &ns("webpod"));

            let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1000.0, 700.0));
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setAllowsBackForwardNavigationGestures(true);
            view.setInspectable(inspector);
            if let Some(agent) = &service.user_agent {
                view.setCustomUserAgent(Some(&ns(agent)));
            }
            for key in OBSERVED {
                view.addObserver_forKeyPath_options_context(&delegate, &ns(key), NSKeyValueObservingOptions::New, std::ptr::null_mut());
            }
            Ok(PodWeb { view, delegate, lock: Some(lock), pod_id: pod.id.clone(), pod_url: pod.url.clone() })
        }
    }

    /// Like [`PodWeb::open`], but if the profile is open in another app (the Hub
    /// or the standalone Pod), ask it to let go and wait for the handover.
    pub fn open_taking_over(pod: &Pod, events: Rc<dyn Fn(WebEvent)>) -> Result<PodWeb, OpenError> {
        for attempt in 0..30 {
            let events = events.clone();
            match PodWeb::open(pod, move |e| events(e)) {
                Err(OpenError::InUse) => {
                    if attempt % 5 == 0 {
                        crate::ipc::post("release", &pod.id, "");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                other => return other,
            }
        }
        Err(OpenError::InUse)
    }

    pub fn load(&self, url: &str) {
        unsafe {
            if let Some(url) = NSURL::URLWithString(&ns(url)) {
                self.view.loadRequest(&NSURLRequest::requestWithURL(&url));
            }
        }
    }

    pub fn load_home(&self) {
        self.load(&self.pod_url);
    }

    /// Evaluate JavaScript and pass a string result (or None) to `done`.
    pub fn eval(&self, js: &str, done: impl Fn(Option<String>) + 'static) {
        eval(&self.view, js, done)
    }

    /// Tell the page a notification it raised was clicked.
    pub fn click_notification(&self, id: i64) {
        self.eval(&format!("window.__webpod && window.__webpod.click({id})"), |_| {});
    }
}

impl Drop for PodWeb {
    fn drop(&mut self) {
        unsafe {
            for key in OBSERVED {
                self.view.removeObserver_forKeyPath(&self.delegate, &ns(key));
            }
            self.view.configuration().userContentController().removeScriptMessageHandlerForName(&ns("webpod"));
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view.stopLoading();
            self.view.removeFromSuperview();
        }
        if current().is_some_and(|c| c == self.view) {
            set_current(None);
        }
        // Give WebKit's network process a moment to flush cookies and storage
        // before another app is allowed to open this profile.
        if let Some(lock) = self.lock.take() {
            let id = self.pod_id.clone();
            LINGERING.with(|l| l.borrow_mut().insert(id.clone(), lock));
            crate::ui::after(1.0, move || drop(LINGERING.with(|l| l.borrow_mut().remove(&id))));
        }
    }
}
