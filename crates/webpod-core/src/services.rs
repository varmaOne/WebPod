//! Service adapters: per-website configuration as data, so new services can be
//! added (and existing ones updated over the air) without shipping new code.

use crate::{err, model::write_atomic, Paths, Result};
use serde::{Deserialize, Serialize};

const BUILTIN: &str = include_str!("../assets/services.json");

/// A native toolbar/menu shortcut to a page the site already has.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NavItem {
    pub title: String,
    /// SF Symbol name.
    pub symbol: String,
    /// Path on the service's own origin.
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Host suffixes that stay inside the Pod; anything else a user clicks opens in the browser.
    /// Empty means "the Pod URL's own site".
    pub hosts: Vec<String>,
    /// Icon URL override; otherwise the page's own apple-touch-icon / favicon is used.
    pub icon: Option<String>,
    /// The service's native app on the App Store. Its official icon is used for the Pod,
    /// fetched from Apple when the Pod is created (never bundled with WebPod).
    pub app_store_id: Option<String>,
    /// Full user agent override; otherwise WebPod presents as Safari.
    pub user_agent: Option<String>,
    pub nav: Vec<NavItem>,
    /// Extra CSS / JS injected into the main frame.
    pub css: Option<String>,
    pub js: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Catalog {
    pub version: u32,
    /// Safari version advertised in the user agent.
    pub safari_version: String,
    pub services: Vec<Service>,
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.split(':').next().unwrap_or("")
}

fn host_matches(host: &str, suffix: &str) -> bool {
    let (host, suffix) = (host.to_ascii_lowercase(), suffix.to_ascii_lowercase());
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

/// `example.com` or bare words become `https://example.com`; only http(s) is accepted.
pub fn normalize_url(input: &str) -> Result<String> {
    let input = input.trim();
    let url = if input.contains("://") { input.to_string() } else { format!("https://{input}") };
    let scheme_ok = url.starts_with("https://") || url.starts_with("http://");
    let host = host_of(&url);
    if !scheme_ok || host.is_empty() || !host.contains('.') && host != "localhost" && !host.starts_with("127.") {
        return err("Enter a website address like example.com");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return err("A website address cannot contain spaces");
    }
    Ok(url)
}

/// What to do when a page asks to open a link that is not a web address.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum External {
    /// Ordinary contact links: open when the user clicked them.
    Open,
    /// Another app's link: ask the user first.
    Ask,
    /// Schemes that reach local files, network shares or scripts: never open.
    Block,
}

/// Classify a non-web URL scheme a page wants to open. A website must not be
/// able to open local files, mount shares or run scripts through the Pod.
pub fn external_scheme(scheme: &str) -> External {
    match scheme.to_ascii_lowercase().as_str() {
        "mailto" | "tel" | "sms" | "facetime" | "facetime-audio" => External::Open,
        "file"
        | "smb"
        | "afp"
        | "nfs"
        | "ftp"
        | "ssh"
        | "telnet"
        | "vnc"
        | "javascript"
        | "vbscript"
        | "applescript"
        | "x-apple.systempreferences"
        | "" => External::Block,
        s if s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) => External::Ask,
        _ => External::Block,
    }
}

/// A short Pod name from a page title: drops an unread count and any tagline
/// ("(3) GitHub · Build software" becomes "GitHub").
pub fn name_from_title(title: &str) -> String {
    let title = title.trim_start_matches(|c: char| c == '(' || c == ')' || c == '+' || c.is_ascii_digit() || c.is_whitespace());
    let cut = [" · ", " | ", " – ", " — ", " - ", ": "].iter().filter_map(|sep| title.find(sep)).min().unwrap_or(title.len());
    let name: String = title[..cut].trim().chars().take(40).collect();
    if name.is_empty() {
        title.trim().chars().take(40).collect()
    } else {
        name
    }
}

/// Apple's public lookup address for an App Store app; `None` unless `id` is a plain number.
pub fn app_store_lookup_url(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit())).then(|| format!("https://itunes.apple.com/lookup?id={id}"))
}

/// The app's icon address, at full size, from a lookup response.
pub fn app_store_icon(lookup_json: &[u8]) -> Option<String> {
    let lookup: serde_json::Value = serde_json::from_slice(lookup_json).ok()?;
    let artwork = lookup["results"][0]["artworkUrl512"].as_str()?;
    // Apple's image server sizes on request: the last path component names the size and format.
    let (base, _size) = artwork.rsplit_once('/')?;
    artwork.starts_with("https://").then(|| format!("{base}/1024x1024bb.png"))
}

impl Service {
    /// Whether `url` belongs to this Pod (stays in the app) rather than the wider web.
    pub fn is_internal(&self, pod_url: &str, url: &str) -> bool {
        let host = host_of(url);
        if self.hosts.is_empty() {
            let own = host_of(pod_url);
            host_matches(host, own.strip_prefix("www.").unwrap_or(own))
        } else {
            self.hosts.iter().any(|h| host_matches(host, h))
        }
    }

    /// Absolute URL for a nav item on the Pod's origin.
    pub fn nav_url(&self, pod_url: &str, item: &NavItem) -> String {
        let scheme = pod_url.split_once("://").map_or("https", |(s, _)| s);
        let rest = pod_url.split_once("://").map_or(pod_url, |(_, r)| r);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        format!("{scheme}://{authority}{}", item.path)
    }
}

impl Catalog {
    pub fn builtin() -> Self {
        serde_json::from_str(BUILTIN).expect("built-in services.json is valid")
    }

    fn override_path(paths: &Paths) -> std::path::PathBuf {
        paths.root.join("services.json")
    }

    /// The built-in catalog, or a newer verified one installed by [`install_update`].
    pub fn load(paths: &Paths) -> Self {
        let builtin = Self::builtin();
        std::fs::read(Self::override_path(paths))
            .ok()
            .and_then(|b| serde_json::from_slice::<Catalog>(&b).ok())
            .filter(|c| c.version > builtin.version && c.is_usable())
            .unwrap_or(builtin)
    }

    fn is_usable(&self) -> bool {
        self.services.iter().any(|s| s.id == "generic")
    }

    /// The adapter for `id`, falling back to the generic one.
    pub fn get(&self, id: &str) -> &Service {
        let find = |id: &str| self.services.iter().find(|s| s.id == id);
        find(id).or_else(|| find("generic")).expect("catalog has a generic service")
    }

    /// Which adapter handles `url` (`generic` if none claims it).
    pub fn detect(&self, url: &str) -> &Service {
        let host = host_of(url);
        self.services
            .iter()
            .find(|s| !s.url.is_empty() && host_matches(host, host_of(&s.url).strip_prefix("www.").unwrap_or(host_of(&s.url))))
            .unwrap_or_else(|| self.get("generic"))
    }

    /// Verify and install a downloaded catalog. Refuses unsigned, tampered,
    /// malformed or older catalogs, so an update can never downgrade or break adapters.
    pub fn install_update(paths: &Paths, bytes: &[u8], signature_b64: &str, public_key_b64: &str) -> Result<u32> {
        crate::signing::verify(public_key_b64, signature_b64, bytes)?;
        let new: Catalog = serde_json::from_slice(bytes)?;
        if !new.is_usable() {
            return err("service catalog has no generic service");
        }
        let current = Self::load(paths).version;
        if new.version <= current {
            return err(format!("service catalog {} is not newer than {current}", new.version));
        }
        write_atomic(&Self::override_path(paths), bytes)?;
        Ok(new.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signing::tests::{keypair, sign};

    #[test]
    fn builtin_catalog() {
        let c = Catalog::builtin();
        assert_eq!(c.get("whatsapp").url, "https://web.whatsapp.com/");
        assert_eq!(c.get("instagram").nav.len(), 4);
        assert_eq!(c.get("does-not-exist").id, "generic");
        assert_eq!(c.detect("https://web.whatsapp.com/send?phone=1").id, "whatsapp");
        assert_eq!(c.detect("https://instagram.com/direct/inbox/").id, "instagram");
        assert_eq!(c.detect("https://example.com").id, "generic");
        assert_eq!(c.detect("https://notwhatsapp.com").id, "generic");
    }

    #[test]
    fn links_that_leave_the_web() {
        assert_eq!(external_scheme("mailto"), External::Open);
        assert_eq!(external_scheme("TEL"), External::Open);
        assert_eq!(external_scheme("slack"), External::Ask);
        assert_eq!(external_scheme("zoommtg"), External::Ask);
        for dangerous in ["file", "FILE", "smb", "afp", "ssh", "javascript", "x-apple.systempreferences", "", "we ird", "a/b"] {
            assert_eq!(external_scheme(dangerous), External::Block, "{dangerous:?}");
        }
    }

    #[test]
    fn names_from_titles() {
        assert_eq!(name_from_title("(3) WhatsApp"), "WhatsApp");
        assert_eq!(name_from_title("GitHub · Change is constant. GitHub keeps you ahead."), "GitHub");
        assert_eq!(name_from_title("Inbox (4) - me@example.com - Mail"), "Inbox (4)");
        assert_eq!(name_from_title("Rust Programming Language"), "Rust Programming Language");
        assert_eq!(name_from_title(" - odd"), "- odd");
        assert_eq!(name_from_title(""), "");
        assert_eq!(name_from_title(&"x".repeat(90)).len(), 40);
    }

    #[test]
    fn app_store_icons() {
        let c = Catalog::builtin();
        assert_eq!(
            app_store_lookup_url(c.get("whatsapp").app_store_id.as_deref().unwrap()).unwrap(),
            "https://itunes.apple.com/lookup?id=310633997"
        );
        assert!(c.get("generic").app_store_id.is_none());
        for bad in ["", "12a", "1&country=x", "../1", "1234567890123"] {
            assert!(app_store_lookup_url(bad).is_none(), "{bad:?}");
        }
        let json =
            br#"{"resultCount":1,"results":[{"artworkUrl512":"https://is1-ssl.mzstatic.com/image/thumb/a/b/AppIcon.png/512x512bb.jpg"}]}"#;
        assert_eq!(app_store_icon(json).unwrap(), "https://is1-ssl.mzstatic.com/image/thumb/a/b/AppIcon.png/1024x1024bb.png");
        assert!(app_store_icon(br#"{"resultCount":0,"results":[]}"#).is_none());
        assert!(app_store_icon(br#"{"results":[{"artworkUrl512":"http://insecure.example/i/512x512bb.jpg"}]}"#).is_none());
        assert!(app_store_icon(b"nope").is_none());
    }

    #[test]
    fn internal_hosts() {
        let c = Catalog::builtin();
        let wa = c.get("whatsapp");
        assert!(wa.is_internal("https://web.whatsapp.com/", "https://web.whatsapp.com/x"));
        assert!(wa.is_internal("https://web.whatsapp.com/", "https://mmg.whatsapp.net/media"));
        assert!(!wa.is_internal("https://web.whatsapp.com/", "https://evilwhatsapp.com/"));
        assert!(!wa.is_internal("https://web.whatsapp.com/", "https://example.com/?u=whatsapp.com"));
        let generic = c.get("generic");
        assert!(generic.is_internal("https://www.example.com/app", "https://accounts.example.com/login"));
        assert!(generic.is_internal("https://user@example.com:8443/", "https://example.com/"));
        assert!(!generic.is_internal("https://www.example.com/app", "https://other.org/"));
    }

    #[test]
    fn nav_urls() {
        let c = Catalog::builtin();
        let ig = c.get("instagram");
        assert_eq!(ig.nav_url("https://www.instagram.com/", &ig.nav[3]), "https://www.instagram.com/direct/inbox/");
    }

    #[test]
    fn url_normalisation() {
        assert_eq!(normalize_url(" example.com ").unwrap(), "https://example.com");
        assert_eq!(normalize_url("http://localhost:3000/x").unwrap(), "http://localhost:3000/x");
        for bad in ["", "file:///etc/passwd", "javascript://alert(1)", "not a url", "https://", "word"] {
            assert!(normalize_url(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn signed_updates_only() {
        let paths = crate::test_paths();
        let (key, public) = keypair();
        let mut newer = Catalog::builtin();
        newer.version += 1;
        newer.services[0].name = "WhatsApp (updated)".into();
        let bytes = serde_json::to_vec(&newer).unwrap();
        let sig = sign(&key, &bytes);

        // Tampered payload, missing key and wrong signature are all refused.
        let mut tampered = bytes.clone();
        tampered[10] ^= 1;
        assert!(Catalog::install_update(&paths, &tampered, &sig, &public).is_err());
        assert!(Catalog::install_update(&paths, &bytes, &sig, "").is_err());
        assert_eq!(Catalog::load(&paths).version, Catalog::builtin().version);

        assert_eq!(Catalog::install_update(&paths, &bytes, &sig, &public).unwrap(), newer.version);
        assert_eq!(Catalog::load(&paths).get("whatsapp").name, "WhatsApp (updated)");

        // Replaying the same (now not-newer) catalog is refused.
        assert!(Catalog::install_update(&paths, &bytes, &sig, &public).is_err());

        // A correctly signed catalog without a generic adapter is refused.
        let mut broken = newer.clone();
        broken.version += 1;
        broken.services.retain(|s| s.id != "generic");
        let bytes = serde_json::to_vec(&broken).unwrap();
        assert!(Catalog::install_update(&paths, &bytes, &sign(&key, &bytes), &public).is_err());
    }
}
