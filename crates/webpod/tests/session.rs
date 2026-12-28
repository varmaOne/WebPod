//! End-to-end checks against the real binary and real WebKit: a generated Pod
//! app is a valid, separately identified macOS app, and a session created in
//! one app identity is there, intact, when another opens the same Pod: cookies,
//! storage and stored WebCrypto keys. This is what lets a Pod move between
//! standalone and unified mode without signing in again.
//!
//! WebKit decides where profiles live, so this touches `~/Library/WebKit`
//! (only entries for the Pod it creates, removed afterwards). Needs a logged-in
//! macOS session; set `WEBPOD_SKIP_WEBKIT_TESTS=1` where there is none.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

const WRITE: &str = r#"
localStorage.setItem("k", "kept");
document.cookie = "c=kept; max-age=99999; path=/";
await new Promise((resolve, reject) => {
  const open = indexedDB.open("db", 1);
  open.onupgradeneeded = () => open.result.createObjectStore("s");
  open.onsuccess = () => {
    const tx = open.result.transaction("s", "readwrite");
    tx.objectStore("s").put("kept", "k");
    tx.oncomplete = resolve;
    tx.onerror = reject;
  };
  open.onerror = reject;
});
// A non-extractable key, as WhatsApp stores: WebKit wraps it with the Pod's master key.
const key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
const iv = crypto.getRandomValues(new Uint8Array(12));
const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, new TextEncoder().encode("kept"));
await new Promise((resolve, reject) => {
  const tx = indexedDB.open("db", 1);
  tx.onsuccess = () => {
    const put = tx.result.transaction("s", "readwrite");
    put.objectStore("s").put({ key, iv, sealed }, "crypto");
    put.oncomplete = resolve;
    put.onerror = reject;
  };
});
return "written";"#;

const READ: &str = r#"
const idb = await new Promise((resolve) => {
  const open = indexedDB.open("db", 1);
  open.onupgradeneeded = () => open.result.createObjectStore("s");
  open.onsuccess = () => {
    const get = open.result.transaction("s").objectStore("s").get("k");
    get.onsuccess = () => resolve(get.result || null);
  };
  open.onerror = () => resolve("error");
});
const stored = await new Promise((resolve) => {
  const open = indexedDB.open("db", 1);
  open.onsuccess = () => {
    const get = open.result.transaction("s").objectStore("s").get("crypto");
    get.onsuccess = () => resolve(get.result);
  };
});
let unsealed = "no key";
try {
  unsealed = new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv: stored.iv }, stored.key, stored.sealed));
} catch (e) {
  unsealed = "unusable key";
}
return [localStorage.getItem("k"), document.cookie, idb, unsealed, Notification.permission, navigator.userAgent.includes("Safari/")].join("|");"#;

/// A one-page web server on a free local port.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let body = "<!doctype html><title>(2) Test</title>ok";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

fn run(program: &Path, home: &Path, args: &[&str]) -> String {
    let out = Command::new(program).args(args).env("WEBPOD_HOME", home).output().unwrap();
    assert!(out.status.success(), "{program:?} {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_session_survives_moving_between_app_identities() {
    if std::env::var_os("WEBPOD_SKIP_WEBKIT_TESTS").is_some() {
        return;
    }
    let webpod = PathBuf::from(env!("CARGO_BIN_EXE_webpod"));
    let home = std::env::temp_dir().join(format!("webpod-it-{}", std::process::id()));
    let url = serve();

    // Generate a real Pod app.
    let created = run(&webpod, &home, &["--create-pod", "Integration Pod", &url]);
    let (id, app) = created.split_once('\t').expect("id and app path");
    let app = Path::new(app);
    let pod_runtime = app.join("Contents/MacOS/WebPodRuntime");
    assert!(pod_runtime.exists());
    assert!(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(app).status().unwrap().success());
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
    let bundle_id = format!("one.varma.webpod.pod.{}", id.replace('-', ""));
    assert!(plist.contains(&bundle_id) && plist.contains("<string>Integration Pod</string>"));

    // Sign in "in the Hub" (this binary), then read the session from the Pod app (another identity).
    assert_eq!(run(&webpod, &home, &["--probe", id, &url, WRITE]), "RESULT written");
    assert_eq!(run(&pod_runtime, &home, &["--probe", id, &url, READ]), "RESULT kept|c=kept|kept|kept|granted|true");
    // And back again.
    assert_eq!(run(&webpod, &home, &["--probe", id, &url, READ]), "RESULT kept|c=kept|kept|kept|granted|true");

    // Both identities resolve to the one shared profile.
    let webkit = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/WebKit");
    let pod_link = webkit.join(&bundle_id).join("WebsiteDataStore").join(id);
    assert_eq!(std::fs::read_link(&pod_link).unwrap(), home.join("Profiles").join(id));

    // Clean up everything this test created.
    let _ = std::fs::remove_dir_all(webkit.join(&bundle_id));
    for entry in std::fs::read_dir(&webkit).unwrap().flatten() {
        let link = entry.path().join("WebsiteDataStore").join(id);
        if link.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = std::fs::remove_file(link);
        }
    }
    let _ = std::fs::remove_dir_all(&home);
}
