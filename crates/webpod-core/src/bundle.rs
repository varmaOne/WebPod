//! Generates a standalone macOS `.app` for a Pod.
//!
//! A Pod app is the shared WebPod runtime executable (an APFS clone, so it
//! costs no extra disk blocks) plus its own `Info.plist`, icon and bundle
//! identifier. That gives each Pod its own Dock icon, window, notification
//! identity and lifecycle, while the code is the Hub's.

use crate::{err, Paths, Pod, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXECUTABLE: &str = "WebPodRuntime";

/// A Pod name that is safe as a file name.
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if matches!(c, '/' | ':' | '\\') || c.is_control() { '-' } else { c }).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    let cleaned: String = cleaned.chars().take(80).collect();
    if cleaned.is_empty() {
        "Pod".into()
    } else {
        cleaned
    }
}

pub fn path(paths: &Paths, pod: &Pod) -> PathBuf {
    paths.apps.join(format!("{}.app", sanitize_name(&pod.name)))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn info_plist(pod: &Pod, version: &str) -> String {
    let name = xml(&sanitize_name(&pod.name));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key><string>{id}</string>
	<key>CFBundleName</key><string>{name}</string>
	<key>CFBundleDisplayName</key><string>{name}</string>
	<key>CFBundleExecutable</key><string>{EXECUTABLE}</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleShortVersionString</key><string>{version}</string>
	<key>CFBundleVersion</key><string>{version}</string>
	<key>LSMinimumSystemVersion</key><string>14.0</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
	<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
	<key>NSCameraUsageDescription</key><string>{name} uses the camera when the website asks for it, for example for video calls.</string>
	<key>NSMicrophoneUsageDescription</key><string>{name} uses the microphone when the website asks for it, for example for calls and voice messages.</string>
	<key>WebPodID</key><string>{pod_id}</string>
</dict>
</plist>
"#,
        id = xml(&pod.bundle_id()),
        version = xml(version),
        pod_id = xml(&pod.id),
    )
}

/// The Pod id a bundle at `app` was generated for, if it is one of ours.
pub fn owner(app: &Path) -> Option<String> {
    let plist = fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let rest = plist.split_once("<key>WebPodID</key><string>")?.1;
    Some(rest.split_once("</string>")?.0.to_string())
}

fn stamp_path(app: &Path) -> PathBuf {
    app.join("Contents/Resources/runtime.stamp")
}

/// Identifies a runtime build; a Pod whose stamp differs gets regenerated.
pub fn runtime_stamp(runtime: &Path, version: &str) -> String {
    let meta = fs::metadata(runtime).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{version}:{}:{}", meta.map_or(0, |m| m.len()), mtime.map_or(0, |d| d.as_secs()))
}

/// Whether the Pod's app exists and was built from this runtime.
pub fn is_current(paths: &Paths, pod: &Pod, stamp: &str) -> bool {
    let app = path(paths, pod);
    owner(&app).as_deref() == Some(&pod.id) && fs::read_to_string(stamp_path(&app)).is_ok_and(|s| s == stamp)
}

/// Build (or rebuild) the Pod's `.app` and return its path.
///
/// The bundle is assembled next to its destination and swapped in, so a Pod
/// that is running keeps its old files until it quits. `icns` of `None` keeps
/// the existing icon. An app at the destination that is not this Pod's is never touched.
pub fn generate(paths: &Paths, pod: &Pod, runtime: &Path, icns: Option<&[u8]>, version: &str) -> Result<PathBuf> {
    let app = path(paths, pod);
    if app.exists() && owner(&app).as_deref() != Some(&pod.id) {
        return err(format!("{} already exists and belongs to something else", app.display()));
    }
    fs::create_dir_all(&paths.apps)?;
    let staging = paths.apps.join(format!(".{}.staging", pod.id));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let build = || -> Result<()> {
        let (macos, resources) = (staging.join("Contents/MacOS"), staging.join("Contents/Resources"));
        fs::create_dir_all(&macos)?;
        fs::create_dir_all(&resources)?;
        fs::copy(runtime, macos.join(EXECUTABLE))?; // clonefile(2) on APFS
        fs::write(staging.join("Contents/Info.plist"), info_plist(pod, version))?;
        fs::write(staging.join("Contents/PkgInfo"), b"APPL????")?;
        let icon = resources.join("AppIcon.icns");
        match icns {
            Some(bytes) => fs::write(&icon, bytes)?,
            None => drop(fs::copy(app.join("Contents/Resources/AppIcon.icns"), &icon)),
        }
        fs::write(stamp_path(&staging), runtime_stamp(runtime, version))?;
        // The Hub's own files may carry a download quarantine flag, and copies inherit it.
        // This app is generated here, on the user's request, so it must not.
        let _ = Command::new("/usr/bin/xattr").arg("-cr").arg(&staging).status();
        // Ad-hoc sign: Apple Silicon refuses unsigned code, and notifications need a sealed bundle.
        let out = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&staging).output()?;
        if !out.status.success() {
            return err(format!("codesign failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(())
    };
    let swap = || -> Result<()> {
        let old = paths.apps.join(format!(".{}.old", pod.id));
        if old.exists() {
            fs::remove_dir_all(&old)?;
        }
        let had_old = app.exists();
        if had_old {
            fs::rename(&app, &old)?;
        }
        if let Err(e) = fs::rename(&staging, &app) {
            if had_old {
                let _ = fs::rename(&old, &app); // put the working app back
            }
            return Err(e.into());
        }
        if had_old {
            fs::remove_dir_all(&old)?;
        }
        Ok(())
    };
    let result = build().and_then(|()| swap());
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| app)
}

/// Remove the Pod's `.app`, only if it really is this Pod's.
pub fn remove(paths: &Paths, pod: &Pod) -> Result<()> {
    let app = path(paths, pod);
    if owner(&app).as_deref() == Some(&pod.id) {
        fs::remove_dir_all(&app)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Paths, Pod, PathBuf) {
        let paths = crate::test_paths();
        fs::create_dir_all(&paths.root).unwrap();
        // Any signed Mach-O works as a stand-in runtime.
        let runtime = paths.root.join("runtime");
        fs::copy("/usr/bin/true", &runtime).unwrap();
        (paths, Pod { name: "Chat & <Work>".into(), url: "https://example.com".into(), ..Pod::default() }, runtime)
    }

    #[test]
    fn names() {
        assert_eq!(sanitize_name("  Work/Chat: 1 "), "Work-Chat- 1");
        assert_eq!(sanitize_name("../../etc"), "-..-etc");
        assert_eq!(sanitize_name(" . "), "Pod");
        assert_eq!(sanitize_name(&"x".repeat(300)).len(), 80);
    }

    #[test]
    fn generates_a_signed_identifiable_app() {
        let (paths, pod, runtime) = fixture();
        let app = generate(&paths, &pod, &runtime, Some(b"icns"), "1.2.3").unwrap();
        assert_eq!(app, paths.apps.join("Chat & <Work>.app"));
        assert_eq!(owner(&app).unwrap(), pod.id);
        let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("<string>Chat &amp; &lt;Work&gt;</string>"));
        assert!(plist.contains(&pod.bundle_id()));
        assert!(Command::new("/usr/bin/plutil").arg("-lint").arg(app.join("Contents/Info.plist")).status().unwrap().success());
        assert!(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&app).status().unwrap().success());
        assert!(is_current(&paths, &pod, &runtime_stamp(&runtime, "1.2.3")));
        assert!(!is_current(&paths, &pod, &runtime_stamp(&runtime, "1.2.4")));
    }

    #[test]
    fn generated_apps_are_not_quarantined() {
        let (paths, pod, runtime) = fixture();
        let flag = "0081;00000000;Safari;";
        assert!(Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", flag]).arg(&runtime).status().unwrap().success());
        let app = generate(&paths, &pod, &runtime, Some(b"icns"), "1").unwrap();
        let out = Command::new("/usr/bin/xattr").arg("-lr").arg(&app).output().unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).contains("quarantine"));
    }

    #[test]
    fn regenerating_keeps_the_icon_and_leaves_no_debris() {
        let (paths, pod, runtime) = fixture();
        generate(&paths, &pod, &runtime, Some(b"icns"), "1").unwrap();
        let app = generate(&paths, &pod, &runtime, None, "2").unwrap();
        assert_eq!(fs::read(app.join("Contents/Resources/AppIcon.icns")).unwrap(), b"icns");
        let left: Vec<_> = fs::read_dir(&paths.apps).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "{left:?}");
    }

    #[test]
    fn never_touches_apps_it_does_not_own() {
        let (paths, pod, runtime) = fixture();
        let foreign = path(&paths, &pod);
        fs::create_dir_all(foreign.join("Contents")).unwrap();
        fs::write(foreign.join("Contents/Info.plist"), "<plist/>").unwrap();
        assert!(generate(&paths, &pod, &runtime, None, "1").is_err());
        remove(&paths, &pod).unwrap();
        assert!(foreign.exists());

        let other = Pod { name: pod.name.clone(), ..Pod::default() };
        fs::remove_dir_all(&foreign).unwrap();
        generate(&paths, &pod, &runtime, None, "1").unwrap();
        remove(&paths, &other).unwrap(); // same name, different Pod
        assert!(foreign.exists());
        remove(&paths, &pod).unwrap();
        assert!(!foreign.exists());
    }

    #[test]
    fn failed_build_keeps_the_working_app() {
        let (paths, pod, runtime) = fixture();
        let app = generate(&paths, &pod, &runtime, Some(b"icns"), "1").unwrap();
        assert!(generate(&paths, &pod, Path::new("/nonexistent/runtime"), None, "2").is_err());
        assert!(is_current(&paths, &pod, &runtime_stamp(&runtime, "1")));
        assert!(app.join("Contents/MacOS").join(EXECUTABLE).exists());
    }
}
