//! Pods, settings and their on-disk store.

use crate::{err, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where WebPod keeps things. `root` is shared by the Hub and every Pod.
#[derive(Clone, Debug)]
pub struct Paths {
    /// `~/Library/Application Support/WebPod`
    pub root: PathBuf,
    /// `~/Library` (WebKit decides where it looks for profiles under here).
    pub library: PathBuf,
    /// Where generated Pod apps go: `~/Applications/WebPod`
    pub apps: PathBuf,
}

impl Paths {
    /// Real locations; `WEBPOD_HOME` relocates `root` and `apps` (used by tests and benchmarks).
    pub fn from_env() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let library = home.join("Library");
        match std::env::var_os("WEBPOD_HOME") {
            Some(root) => {
                let root = PathBuf::from(root);
                Paths { apps: root.join("Apps"), library, root }
            }
            None => Paths { root: library.join("Application Support/WebPod"), apps: home.join("Applications/WebPod"), library },
        }
    }
    pub fn profiles(&self) -> PathBuf {
        self.root.join("Profiles")
    }
    pub fn icon(&self, pod_id: &str) -> PathBuf {
        self.root.join("Icons").join(format!("{pod_id}.png"))
    }
}

/// One website turned into an app. `id` is also the WebKit data store UUID,
/// so two Pods for the same site are two separate accounts.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Pod {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Service adapter id (`whatsapp`, `instagram`, `generic`, ...).
    pub service: String,
    pub notifications: bool,
    pub badge: bool,
    /// Stay running for notifications when the window closes; otherwise quit completely.
    pub keep_active: bool,
    /// Require Touch ID (or the login password) to show this Pod.
    pub lock: bool,
}

impl Default for Pod {
    fn default() -> Self {
        Pod {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            url: String::new(),
            service: "generic".into(),
            notifications: true,
            badge: true,
            keep_active: true,
            lock: false,
        }
    }
}

impl Pod {
    pub fn bundle_id(&self) -> String {
        format!("{}.pod.{}", crate::HUB_BUNDLE_ID, self.id.replace('-', ""))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    // General
    pub unified_mode: bool,
    pub open_after_create: bool,
    // Pods (defaults for new ones)
    pub default_keep_active: bool,
    pub default_notifications: bool,
    // Appearance
    /// `system`, `light` or `dark`
    pub appearance: String,
    pub sidebar_badges: bool,
    pub pod_toolbar: bool,
    // Notifications
    pub notifications: bool,
    pub notification_sound: bool,
    pub dock_badge: bool,
    // Privacy and Touch ID
    pub hide_notification_content: bool,
    pub lock_hub: bool,
    pub relock_minutes: u32,
    // Performance and background
    /// Unload unified tabs idle this long; 0 = never.
    pub suspend_minutes: u32,
    // Updates
    pub auto_update: bool,
    pub auto_download: bool,
    pub beta_channel: bool,
    pub auto_update_services: bool,
    // Developer
    pub developer_mode: bool,
    pub source_dir: String,
    pub dev_update_deps: bool,
    pub web_inspector: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            unified_mode: false,
            open_after_create: true,
            default_keep_active: true,
            default_notifications: true,
            appearance: "system".into(),
            sidebar_badges: true,
            pod_toolbar: true,
            notifications: true,
            notification_sound: true,
            dock_badge: true,
            hide_notification_content: false,
            lock_hub: false,
            relock_minutes: 5,
            suspend_minutes: 15,
            auto_update: true,
            auto_download: true,
            beta_channel: false,
            auto_update_services: true,
            developer_mode: false,
            source_dir: String::new(),
            dev_update_deps: false,
            web_inspector: false,
        }
    }
}

impl Settings {
    /// Read one setting by field name (the settings UI is declared by key).
    pub fn get(&self, key: &str) -> serde_json::Value {
        serde_json::to_value(self).ok().and_then(|v| v.get(key).cloned()).unwrap_or_default()
    }

    /// Set one setting by field name; rejects unknown keys and wrong types.
    pub fn set(&mut self, key: &str, value: serde_json::Value) -> Result<()> {
        let mut map = serde_json::to_value(&*self)?;
        match map.get_mut(key) {
            Some(slot) => *slot = value,
            None => return err(format!("unknown setting: {key}")),
        }
        *self = serde_json::from_value(map)?;
        Ok(())
    }
}

/// Pods (in sidebar order) and settings, persisted as JSON under `Paths::root`.
#[derive(Debug)]
pub struct Store {
    pub paths: Paths,
    pub pods: Vec<Pod>,
    pub settings: Settings,
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    // A missing or unreadable file means defaults; a corrupt one is kept aside, not overwritten blindly.
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            let _ = std::fs::rename(path, path.with_extension("json.corrupt"));
            T::default()
        }),
        Err(_) => T::default(),
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl Store {
    pub fn load(paths: Paths) -> Self {
        let pods = read_json(&paths.root.join("pods.json"));
        let settings = read_json(&paths.root.join("settings.json"));
        Store { paths, pods, settings }
    }

    pub fn save_pods(&self) -> Result<()> {
        write_atomic(&self.paths.root.join("pods.json"), &serde_json::to_vec_pretty(&self.pods)?)
    }

    pub fn save_settings(&self) -> Result<()> {
        write_atomic(&self.paths.root.join("settings.json"), &serde_json::to_vec_pretty(&self.settings)?)
    }

    pub fn pod(&self, id: &str) -> Option<&Pod> {
        self.pods.iter().find(|p| p.id == id)
    }

    /// A name no other Pod uses (Pod names are also `.app` file names).
    pub fn unique_name(&self, wanted: &str, except_id: &str) -> String {
        let base = crate::bundle::sanitize_name(wanted);
        let taken = |n: &str| self.pods.iter().any(|p| p.id != except_id && p.name.eq_ignore_ascii_case(n));
        if !taken(&base) {
            return base;
        }
        (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap()
    }

    /// Insert or replace by id, then persist.
    pub fn upsert(&mut self, pod: Pod) -> Result<()> {
        match self.pods.iter_mut().find(|p| p.id == pod.id) {
            Some(slot) => *slot = pod,
            None => self.pods.push(pod),
        }
        self.save_pods()
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.pods.retain(|p| p.id != id);
        self.save_pods()
    }

    /// Drag-and-drop reorder: move the Pod at `from` so it lands before index `to`.
    pub fn reorder(&mut self, from: usize, to: usize) -> Result<()> {
        if from >= self.pods.len() {
            return err("reorder: index out of range");
        }
        let pod = self.pods.remove(from);
        let to = if to > from { to - 1 } else { to }.min(self.pods.len());
        self.pods.insert(to, pod);
        self.save_pods()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_round_trip_and_reorder() {
        let paths = crate::test_paths();
        let mut store = Store::load(paths.clone());
        for name in ["A", "B", "C"] {
            store.upsert(Pod { name: name.into(), ..Pod::default() }).unwrap();
        }
        store.reorder(0, 3).unwrap(); // A dragged below C
        store.reorder(2, 0).unwrap(); // A dragged back to the top
        store.reorder(1, 3).unwrap(); // B to the end
        let names: Vec<_> = Store::load(paths).pods.iter().map(|p| p.name.clone()).collect();
        assert_eq!(names, ["A", "C", "B"]);
    }

    #[test]
    fn two_pods_for_one_site_are_distinct_accounts() {
        let (a, b) = (Pod::default(), Pod::default());
        assert_ne!(a.id, b.id);
        assert_ne!(a.bundle_id(), b.bundle_id());
        assert!(a.bundle_id().starts_with("one.varma.webpod.pod."));
    }

    #[test]
    fn unique_names() {
        let mut store = Store::load(crate::test_paths());
        store.upsert(Pod { name: "WhatsApp".into(), ..Pod::default() }).unwrap();
        assert_eq!(store.unique_name("whatsapp", ""), "whatsapp 2");
        assert_eq!(store.unique_name("Work/Chat", ""), "Work-Chat");
    }

    #[test]
    fn settings_by_key() {
        let mut s = Settings::default();
        s.set("unified_mode", true.into()).unwrap();
        s.set("suspend_minutes", 30.into()).unwrap();
        assert!(s.unified_mode);
        assert_eq!(s.get("suspend_minutes"), 30);
        assert!(s.set("nope", true.into()).is_err());
        assert!(s.set("unified_mode", "yes".into()).is_err());
        assert!(s.unified_mode, "a rejected set must not change anything");
    }

    #[test]
    fn corrupt_store_falls_back_to_defaults_and_keeps_the_file() {
        let paths = crate::test_paths();
        std::fs::create_dir_all(&paths.root).unwrap();
        std::fs::write(paths.root.join("pods.json"), b"{not json").unwrap();
        assert!(Store::load(paths.clone()).pods.is_empty());
        assert!(paths.root.join("pods.json.corrupt").exists());
    }
}
