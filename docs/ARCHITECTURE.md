# Architecture

## One binary, two roles

`crates/webpod` builds a single executable. At launch it looks at its own
bundle's `Info.plist`:

- a `WebPodID` key means "I am this Pod": run the Pod runtime (`pod_app.rs`);
- otherwise run the Hub (`hub.rs`).

Both roles share the web layer (`web.rs`), so a page behaves the same in a
standalone Pod, a unified tab and the New Pod sheet.

`crates/webpod-core` holds everything that is not UI and has no AppKit
dependency, which is why it can be unit-tested directly.

| Module (core) | Responsibility |
|---|---|
| `model` | `Pod`, `Settings`, and the JSON store in `~/Library/Application Support/WebPod` |
| `services` | Service adapters loaded from `services.json`; signed over-the-air updates |
| `profile` | Shared profile directories, per-app links, the profile lock, storage sizes |
| `bundle` | Generating, refreshing and removing Pod `.app` bundles |
| `icns` | `.icns` encoding |
| `signing` | Ed25519 verification (compatible with Sparkle's `sign_update`) |
| `unread` | Unread counts from page titles |
| `devmode` | The fetch / test / build / verify / install pipeline |

| Module (app) | Responsibility |
|---|---|
| `web` | `WKWebView` setup and delegates: links, downloads, file pickers, media permission, notifications |
| `pod_app` | A standalone Pod |
| `hub`, `pod_sheet`, `settings` | The Hub window, the New/Edit Pod sheet, Settings |
| `notify`, `auth`, `ipc` | macOS notifications, Touch ID, Hub↔Pod messages |
| `updates` | Sparkle, service-config updates, developer builds |
| `ui`, `toolbar`, `menu`, `app`, `icon`, `net` | Small AppKit helpers |

## Standalone Pods

Creating a Pod writes a real bundle to `~/Applications/WebPod/<Name>.app`:

```
<Name>.app/Contents/
  Info.plist              own bundle id (one.varma.webpod.pod.<id>), name, WebPodID
  MacOS/WebPodRuntime     the runtime: a clone of the Hub's executable
  Resources/AppIcon.icns  the website's icon in the macOS icon shape
  Resources/runtime.stamp which runtime build this came from
```

`std::fs::copy` uses `clonefile(2)` on APFS, so the runtime costs no extra disk
blocks per Pod. The bundle is assembled next to its destination and swapped in,
so a running Pod keeps its files until it quits; it is then ad-hoc signed
(Apple Silicon requires signed code, and the notification system requires a
sealed bundle) and cleared of any download quarantine flag inherited from the
Hub.

On launch the Hub compares each Pod's `runtime.stamp` with its own executable
and regenerates stale bundles. That is how Pods follow app updates: the Hub
updates, then refreshes its Pods.

A bundle is only ever replaced or deleted if its `Info.plist` carries the
matching `WebPodID`, so WebPod cannot touch an app it did not create.

## Profiles, and why sessions survive a mode switch

Each Pod's id is a UUID, used as the identifier of a persistent
`WKWebsiteDataStore`. That gives every Pod isolated cookies, local storage,
IndexedDB and caches, and makes "two Pods for one site" two accounts.

WebKit stores such a profile under
`~/Library/WebKit/<bundle id>/WebsiteDataStore/<uuid>`: per app. A Pod and the
Hub are different apps, so on its own a Pod opened in the Hub would start
signed out.

WebPod keeps the real data in one place,
`~/Library/Application Support/WebPod/Profiles/<uuid>`, and makes each app's
WebKit path a symlink to it (`profile::link`, called before the store is first
used). Both apps then open the same profile through the public data store API. This was
validated first, before anything else was built, and is covered by the
end-to-end test in `crates/webpod/tests/session.rs`, which signs in under one
app identity and reads the session back under another.

### The WebCrypto master key

Sites such as WhatsApp store non-extractable WebCrypto keys in IndexedDB.
WebKit wraps those with a master key which, left alone, it keeps per *app* in
the login keychain. For WebPod that fails twice: a Pod and the Hub would hold
different master keys (the Pod's stored keys would be unreadable after a mode
switch), and because Pod apps are signed locally, macOS would ask for the
keychain password every time an app's signature changed, which is every update.

WebKit asks the web view's navigation delegate for the key first
(`_webCryptoMasterKeyForWebView:`, a private delegate hook). WebPod answers
with a per-Pod key stored in the profile (`profile::master_key`, mode 0600), so
the keychain is never touched and both modes use the same key. If a future
WebKit stops asking, behaviour falls back to the keychain; nothing breaks
silently, and the end-to-end test covers the stored-key case.

Two processes must not have one profile open at once. `ProfileLock` is a
`flock` on `Locks/<uuid>.lock`, held for as long as a web view for that Pod
exists.

## Moving between standalone and unified mode

The Hub and Pods are separate processes and talk through distributed
notifications (`ipc.rs`):

- `release|<pod>`: "whoever has this Pod's profile open, let go";
- `unread|<pod>|<n>`: a standalone Pod's unread count, for the Hub's sidebar.

A standalone Pod that starts while the Hub shows it as a tab posts `release`;
the Hub closes the tab and the Pod takes the lock. In the other direction,
**Move Here** posts `release`, the Pod app quits, and the Hub opens the tab.
The lock is held for one more second after a web view closes so WebKit can
flush cookies and storage before the next owner opens the profile.

Any local process can post distributed notifications, so they only carry hints:
a forged message can close a Pod window or show a wrong badge, nothing more.

## Service adapters

An adapter is data, not code (`assets/services.json`): start URL, which hosts
count as "inside" the service, native navigation shortcuts, optional CSS/JS and
icon. The generic adapter handles any other site.

The catalog is compiled in, and can be replaced by a newer one downloaded from
the feed. A downloaded catalog is only installed if its Ed25519 signature
verifies against the app's update key, it parses, it still contains the generic
adapter, and its version is higher, so an update can neither be forged nor
downgrade or break the adapters.

Notifications: `WKWebView` has no web-notification UI, so `shim.js` (injected at
document start) implements the standard `Notification` API and forwards to the
app, which posts a real macOS notification and reports clicks back to the page.

Unread counts are read from the page title by observing the web view's `title`
property; there is no polling.

## Interface

The UI is plain AppKit, styled by the system, with a few rules kept in `ui.rs`:

- one spacing grid (`ui::sp`, 4-point steps) and system text styles only;
- one form layout (`ui::form`) for every Settings pane and the Edit sheet, so
  labels and controls start at the same place everywhere;
- semantic colours and SF Symbols only; every toolbar item has a text label for
  VoiceOver and the overflow menu;
- questions about a window are sheets on that window.

## Performance

- Nothing is polled. Title, navigation state and messages are all pushed.
- Unified tabs are created the first time they are shown, and unloaded after a
  configurable idle time (never, for Pods set to keep running).
- A standalone Pod either stays alive for notifications or quits with its
  window, per Pod.
- Release builds are size-optimised with LTO; the web engine is the system's.

See [BENCHMARKS.md](BENCHMARKS.md).

## Updates

- **The app:** [Sparkle](https://sparkle-project.org), loaded at runtime from the
  Hub's bundle so Pods (same binary, no frameworks) do not depend on it. Updates
  are downloaded in the background and only installed if their EdDSA signature
  verifies. The beta channel is opt-in.
- **Service configurations:** fetched and verified by the app itself with the
  same key, independent of app releases.
- **Developer mode:** `git pull` (or clone), optional `cargo update`,
  `cargo test`, `scripts/package.sh`, `codesign --verify`, then install. Any
  failing step stops the pipeline, and the previous build is kept for
  **Restore Previous Build**.

## Security notes

- Website-supplied strings never become paths unchecked: Pod ids must be UUIDs
  WebPod generated, Pod names are sanitised before they become file names, and
  download file names are reduced to their last component.
- A link the user clicks that leaves the service opens in the default browser.
- Links out of the web are never opened on a page's say-so alone: `mailto:` and
  `tel:` open when clicked, other apps' links ask first, and schemes that reach
  local files, network shares or scripts are refused.
- A Touch ID lock guards the interface: a locked Pod (or Hub) must be unlocked
  before it is shown, edited or has its lock changed. It does not encrypt the
  profile on disk, which is protected by the user account's file permissions.
- In CI, third-party actions are pinned to commits and each secret is passed
  only to the step that needs it.
- Camera and microphone are granted to the service's own origin (macOS still
  asks the user once per app); embedded third parties get an explicit prompt.
- Plain HTTP is allowed on the local network only.
