//! Isolated, persistent browser profiles shared between operating modes.
//!
//! WebKit stores `WKWebsiteDataStore(forIdentifier:)` data under
//! `~/Library/WebKit/<app identifier>/WebsiteDataStore/<uuid>`, i.e. per app.
//! A Pod must see the same session whether it runs as its own app or inside
//! the Hub, so the real data lives in `Profiles/<uuid>` and each app's WebKit
//! path is a symlink to it. A lock file keeps two apps from opening one
//! profile at the same time.

use crate::{err, Paths, Result};
use std::fs;
use std::path::{Path, PathBuf};

fn check_id(pod_id: &str) -> Result<()> {
    // Ids become path components; only accept what we generate.
    match uuid::Uuid::parse_str(pod_id) {
        Ok(u) if u.to_string() == pod_id => Ok(()),
        _ => err(format!("invalid pod id: {pod_id}")),
    }
}

pub fn dir(paths: &Paths, pod_id: &str) -> PathBuf {
    paths.profiles().join(pod_id)
}

/// Point `app_identifier`'s WebKit store for `pod_id` at the shared profile.
/// Call before creating the data store. Returns the shared profile directory.
pub fn link(paths: &Paths, app_identifier: &str, pod_id: &str) -> Result<PathBuf> {
    check_id(pod_id)?;
    if app_identifier.is_empty() || app_identifier.contains('/') {
        return err("invalid app identifier");
    }
    let shared = dir(paths, pod_id);
    let stores = paths.library.join("WebKit").join(app_identifier).join("WebsiteDataStore");
    let link = stores.join(pod_id);
    fs::create_dir_all(&stores)?;
    match fs::symlink_metadata(&link) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if fs::read_link(&link)? == shared {
                fs::create_dir_all(&shared)?;
                return Ok(shared);
            }
            fs::remove_file(&link)?;
        }
        // A real directory: this app used the profile before it was linked. Adopt its
        // data if the shared profile is still empty; never overwrite an existing session.
        Ok(_) => {
            if shared.exists() {
                fs::rename(&link, link.with_extension(format!("unlinked-{}", uuid::Uuid::new_v4())))?;
            } else {
                fs::create_dir_all(paths.profiles())?;
                fs::rename(&link, &shared)?;
            }
        }
        Err(_) => {}
    }
    fs::create_dir_all(&shared)?;
    std::os::unix::fs::symlink(&shared, &link)?;
    Ok(shared)
}

/// The Pod's WebCrypto master key: 16 random bytes kept with its profile, created on first use.
///
/// WebKit wraps the crypto keys a site stores (WhatsApp does) with a master key.
/// Left to itself it keeps one per *app* in the login keychain, which breaks a
/// Pod in two ways: its standalone app and the Hub would get different keys, and
/// macOS would ask for the keychain password whenever a locally signed app
/// changes (every update). Supplying a per-Pod key avoids both. It protects the
/// stored keys exactly as well as the profile's cookies are protected: by the
/// user's own file permissions.
pub fn master_key(paths: &Paths, pod_id: &str) -> Result<Vec<u8>> {
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    check_id(pod_id)?;
    let profile = dir(paths, pod_id);
    fs::create_dir_all(&profile)?;
    let path = profile.join("WebPodMasterKey");
    // `create_new` makes creation atomic if the Hub and the Pod start together.
    if let Ok(mut file) = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
        let mut key = [0u8; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
        file.write_all(&key)?;
        file.sync_all()?;
    }
    let key = fs::read(&path)?;
    if key.len() != 16 {
        return err("this Pod's key file is damaged; erase the Pod's data to reset it");
    }
    Ok(key)
}

/// Exclusive hold on a profile for as long as the value lives.
#[derive(Debug)]
pub struct ProfileLock(#[allow(dead_code)] fs::File);

impl ProfileLock {
    /// `None` when another app (the Hub or the standalone Pod) has the profile open.
    pub fn try_acquire(paths: &Paths, pod_id: &str) -> Result<Option<Self>> {
        check_id(pod_id)?;
        let dir = paths.root.join("Locks");
        fs::create_dir_all(&dir)?;
        let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("{pod_id}.lock")))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(ProfileLock(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Bytes a Pod's profile uses on disk.
pub fn size(paths: &Paths, pod_id: &str) -> u64 {
    dir_size(&dir(paths, pod_id))
}

/// Delete a Pod's website data (signs it out). Refuses while the profile is open anywhere.
pub fn erase(paths: &Paths, pod_id: &str) -> Result<()> {
    // A lock released a moment ago can linger for an instant in a child process that is
    // just starting (it holds a copy until it execs), so give it a few tries.
    let mut lock = None;
    for attempt in 0..10 {
        lock = ProfileLock::try_acquire(paths, pod_id)?;
        if lock.is_some() {
            break;
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    if lock.is_none() {
        return err("This Pod is open. Quit it before erasing its data.");
    }
    let profile = dir(paths, pod_id);
    if profile.exists() {
        fs::remove_dir_all(&profile)?;
    }
    Ok(())
}

/// Remove everything a deleted Pod left behind: its profile, `app_identifier`'s
/// link to it, and the WebKit directory of the Pod's own app.
pub fn delete(paths: &Paths, pod: &crate::Pod, app_identifier: &str) -> Result<()> {
    erase(paths, &pod.id)?;
    let webkit = paths.library.join("WebKit");
    let _ = fs::remove_file(webkit.join(app_identifier).join("WebsiteDataStore").join(&pod.id));
    let _ = fs::remove_dir_all(webkit.join(pod.bundle_id()));
    let _ = fs::remove_file(paths.root.join("Locks").join(format!("{}.lock", pod.id)));
    Ok(())
}

pub fn format_size(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} bytes"),
        1_000..=999_999 => format!("{:.0} KB", bytes as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    #[test]
    fn hub_and_pod_resolve_to_one_profile() {
        let (paths, id) = (crate::test_paths(), id());
        let shared = link(&paths, "one.varma.webpod", &id).unwrap();
        let again = link(&paths, "one.varma.webpod.pod.x", &id).unwrap();
        assert_eq!(shared, again);
        fs::write(paths.library.join("WebKit/one.varma.webpod/WebsiteDataStore").join(&id).join("cookie"), b"s").unwrap();
        let via_pod = paths.library.join("WebKit/one.varma.webpod.pod.x/WebsiteDataStore").join(&id).join("cookie");
        assert_eq!(fs::read(via_pod).unwrap(), b"s");
        link(&paths, "one.varma.webpod", &id).unwrap(); // idempotent
        assert_eq!(size(&paths, &id), 1);
    }

    #[test]
    fn adopts_existing_data_but_never_overwrites_a_session() {
        let (paths, id) = (crate::test_paths(), id());
        let real = paths.library.join("WebKit/app.a/WebsiteDataStore").join(&id);
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("session"), b"first").unwrap();
        let shared = link(&paths, "app.a", &id).unwrap();
        assert_eq!(fs::read(shared.join("session")).unwrap(), b"first");

        let other = paths.library.join("WebKit/app.b/WebsiteDataStore").join(&id);
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("session"), b"second").unwrap();
        link(&paths, "app.b", &id).unwrap();
        assert_eq!(fs::read(other.join("session")).unwrap(), b"first");
    }

    #[test]
    fn master_key_is_stable_private_and_per_pod() {
        use std::os::unix::fs::PermissionsExt;
        let (paths, a, b) = (crate::test_paths(), id(), id());
        let key = master_key(&paths, &a).unwrap();
        assert_eq!(key.len(), 16);
        assert_eq!(master_key(&paths, &a).unwrap(), key, "the same key every time");
        assert_ne!(master_key(&paths, &b).unwrap(), key, "each Pod has its own");
        let mode = fs::metadata(dir(&paths, &a).join("WebPodMasterKey")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Erasing the Pod's data discards the key with it.
        erase(&paths, &a).unwrap();
        assert_ne!(master_key(&paths, &a).unwrap(), key);
        assert!(master_key(&paths, "../x").is_err());
    }

    #[test]
    fn rejects_path_tricks() {
        let paths = crate::test_paths();
        assert!(link(&paths, "one.varma.webpod", "../../etc").is_err());
        assert!(link(&paths, "../x", &id()).is_err());
        assert!(ProfileLock::try_acquire(&paths, "..").is_err());
    }

    #[test]
    fn lock_is_exclusive_and_guards_erase() {
        let (paths, id) = (crate::test_paths(), id());
        let shared = link(&paths, "one.varma.webpod", &id).unwrap();
        fs::write(shared.join("data"), b"x").unwrap();
        let held = ProfileLock::try_acquire(&paths, &id).unwrap().unwrap();
        assert!(ProfileLock::try_acquire(&paths, &id).unwrap().is_none());
        assert!(erase(&paths, &id).is_err());
        assert!(shared.join("data").exists());
        drop(held);
        erase(&paths, &id).unwrap();
        assert!(!shared.exists());
    }

    #[test]
    fn delete_removes_profile_links_and_pod_webkit_dir() {
        let paths = crate::test_paths();
        let pod = crate::Pod::default();
        let shared = link(&paths, "one.varma.webpod", &pod.id).unwrap();
        link(&paths, &pod.bundle_id(), &pod.id).unwrap();
        fs::write(shared.join("data"), b"x").unwrap();
        let other = crate::Pod::default();
        let kept = link(&paths, "one.varma.webpod", &other.id).unwrap();

        delete(&paths, &pod, "one.varma.webpod").unwrap();
        assert!(!shared.exists());
        assert!(!paths.library.join("WebKit").join(pod.bundle_id()).exists());
        assert!(fs::symlink_metadata(paths.library.join("WebKit/one.varma.webpod/WebsiteDataStore").join(&pod.id)).is_err());
        assert!(kept.exists(), "other Pods are untouched");
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(512), "512 bytes");
        assert_eq!(format_size(2_500_000), "2.5 MB");
    }
}
