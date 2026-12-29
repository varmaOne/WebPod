<p align="center">
  <img src="docs/images/icon.png" width="128" alt="WebPod icon: a crab whose shell is a pod">
</p>

<h1 align="center">WebPod</h1>

<p align="center"><em>One shell. Many pods.</em></p>

<p align="center">
  <a href="https://github.com/varmaOne/WebPod/actions/workflows/ci.yml"><img src="https://github.com/varmaOne/WebPod/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/varmaOne/WebPod/releases/latest"><img src="https://img.shields.io/github/v/release/varmaOne/WebPod?color=2EA44F" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/macOS-14%2B-000000?logo=apple&logoColor=white" alt="macOS 14 or later">
  <img src="https://img.shields.io/badge/Apple%20Silicon-native-555555?logo=apple&logoColor=white" alt="Apple Silicon native">
  <img src="https://img.shields.io/badge/Rust-1.89%2B-CE422B?logo=rust&logoColor=white" alt="Rust 1.89 or later">
  <img src="https://img.shields.io/badge/engine-WebKit-1E90FF?logo=safari&logoColor=white" alt="WebKit engine">
  <img src="https://img.shields.io/badge/binary-under%201%20MB-2EA44F" alt="Binary under 1 MB">
  <img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license">
</p>

WebPod turns a website into a real Mac app. Each one is called a Pod. A Pod has its own Dock icon, its own window, its own notifications and its own sign-in, so two WhatsApp Pods are two accounts running side by side.

It is written in Rust on top of AppKit and the WebKit that ships with macOS. There is no bundled browser engine, which is why the whole app is about 1.4 MB and a Pod opens in roughly a quarter of a second.

<p align="center">
  <img src="docs/images/hub.png" width="820" alt="The WebPod Hub with six Pods in the sidebar">
</p>

## What it does

Every Pod is a generated `.app` in `~/Applications/WebPod`. Finder, Spotlight and the Dock treat it like any other app, and it keeps working when WebPod itself is closed.

Each Pod keeps its cookies and storage in its own profile. Nothing leaks between Pods, and everything is still there after a restart.

WhatsApp Web and Instagram are set up out of the box, with their native app icons. Any other site works from its address, and WebPod picks up that site's own icon.

The rest is the behaviour you would expect from a Mac app: system notifications, unread counts on the Dock icon, downloads, file pickers, back and forward, Touch ID locks, and light and dark appearance.

The websites keep doing their own work. Messages, sign-in, encryption, media and calls all go directly between the site and its servers. WebPod is the window around them.

## Two ways to use a Pod

|  | Standalone | Unified |
|---|---|---|
| Where a Pod opens | In its own app and window | As a tab in the WebPod window |
| Dock | One icon per Pod | One icon for WebPod |
| Good for | Apps you keep open all day | Flicking between several accounts |

You can switch at any time from the toolbar. A Pod stays signed in when it moves between the two, including sites like WhatsApp that keep encryption keys in the browser.

<table>
  <tr>
    <td><img src="docs/images/unified.png" alt="Unified mode: a Pod open as a tab inside the Hub"></td>
    <td><img src="docs/images/new-pod.png" alt="The New Pod sheet with a website loaded for signing in"></td>
  </tr>
  <tr>
    <td align="center">Unified mode</td>
    <td align="center">Creating a Pod</td>
  </tr>
</table>

## Getting started

Download `WebPod-x.y.z.dmg` from [Releases](https://github.com/varmaOne/WebPod/releases), drag WebPod to Applications and open it. You need macOS 14 or later.

WebPod is not notarized by Apple yet, so macOS blocks it the first time. Open System Settings, go to Privacy & Security and press Open Anyway. You only do this once.

To make your first Pod:

1. Press **+** in the toolbar.
2. Pick WhatsApp or Instagram, or choose Other Website and type an address. Press Continue.
3. Sign in right there in the sheet. You are signing in inside the new Pod's profile, so the app opens already signed in.
4. Check the name and icon, then press Create Pod.

Control-click a Pod in the sidebar to edit or delete it. Drag to reorder, and double-click to open it as an app.

## Numbers

Measured on an M4 Max running macOS 27.3. Run `./scripts/bench.sh` to get your own.

|  | Launch to window | App memory | WebKit helpers | Idle CPU |
|---|---|---|---|---|
| WebPod, no Pod open | 228 ms | 79 MB | 0 MB | 0% |
| A Pod on example.com | 240 ms | 90 MB | 80 MB | 0% |

The binary is just under 1 MB. A Pod's app is a copy-on-write clone of it, so each new Pod costs an icon and a property list on disk. Memory for a real service depends almost entirely on the website; the method is described in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## How it works

```
crates/webpod-core   Pods, settings, service adapters, profiles, .app generation,
                     icon fitting, signature checks. Plain Rust with no UI, so it is easy to test.
crates/webpod        The app. One binary that is both the Hub and the Pod runtime.
scripts/             Packaging, benchmarks and publishing the update feed.
```

One executable plays both roles. Started from a generated Pod bundle it runs that Pod, and started any other way it runs the Hub.

The hard problem was keeping a Pod signed in when it moves between its own app and the Hub, because WebKit stores a profile per app. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how that is solved, along with the handover between the two modes, service adapters and updates.

## Build from source

You need macOS 14 or later, the Xcode Command Line Tools and a [Rust toolchain](https://rustup.rs).

```sh
cargo test --workspace     # unit tests, plus an end-to-end test against real WebKit
cargo run                  # run the Hub unbundled (notifications and updates need a bundle)
./scripts/package.sh       # build dist/WebPod.app, signed for local use
./scripts/bench.sh         # launch time, memory, idle CPU and energy
```

## Adding a service

A service is an entry in [`services.json`](crates/webpod-core/assets/services.json). Add yours and raise `version`:

```json
{
  "id": "example",
  "name": "Example",
  "url": "https://app.example.com/",
  "hosts": ["example.com", "examplecdn.com"],
  "app_store_id": "123456789",
  "nav": [{ "title": "Inbox", "symbol": "tray", "path": "/inbox" }]
}
```

`hosts` lists the sites that stay inside the Pod; other links open in the browser. `nav` adds toolbar and menu shortcuts. `app_store_id` makes the Pod use the service's native app icon, fetched from the App Store when the Pod is created. Unread counts are read from the page title, which is where nearly every web app puts them.

Service entries can be updated without shipping a new app. They are signed with the same key as app updates and installed only if the signature checks out.

## Updates and releases

Pushing a tag such as `v1.2.0` builds, signs and publishes a release through GitHub Actions. Installed copies check a signed feed, download in the background and install only what verifies. A version like `1.3.0-beta.1` goes to the beta channel, which is opt-in.

There is also a developer mode in Settings that pulls the source, runs the tests, builds, verifies and installs, keeping the previous build so you can go back. The full process and the secrets it needs are in [docs/RELEASING.md](docs/RELEASING.md).

## Limits worth knowing

- Notifications come from the page, so a Pod has to be running to notify you. That is what "keep running in the background" is for. Push that wakes a closed app is not supported.
- macOS only allows notifications from apps in a normal location, which is why Pods live in `~/Applications/WebPod`.
- Pod apps are signed on your Mac without a developer identity. After a WebPod update, macOS may ask again for a Pod's camera and microphone permission.
- Plain `http://` sites load on the local network only.
- WebPod never uses your keychain. The key that protects a site's stored encryption keys sits in the Pod's profile, readable only by your user account, like the profile's cookies.

## License

[MIT](LICENSE). Service names and icons belong to their owners. WebPod does not ship them: a Pod's icon is fetched from the service when you create the Pod. WebPod is an independent project and is not affiliated with or endorsed by Meta, WhatsApp, Instagram or any other service it opens.

WebPod is built on [objc2](https://github.com/madsmtm/objc2) and updates itself with [Sparkle](https://sparkle-project.org). The license of every library compiled into the app is in `WebPod.app/Contents/Resources/THIRD-PARTY-LICENSES.txt`.
