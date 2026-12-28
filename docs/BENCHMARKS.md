# Benchmarks

Run `./scripts/package.sh && ./scripts/bench.sh [url]` to reproduce. The script
launches the release build in the background against a throwaway data folder
and cleans up after itself.

## Latest results

macOS 27.3, Apple M4 Max, 2026-12-28, WebPod 0.1.0.

| | Launch to window (ms, median of 5) | App memory (MB) | WebKit helpers (MB) | Idle CPU (%) | Energy impact |
|---|---|---|---|---|---|
| Hub (no Pod open) | 228 | 79 | 0 | 0.0 | 0.0 |
| Pod (https://example.com/) | 240 | 90 | 80 | 0.0 | 0.0 |

Binary: 880 KB. App bundle: 1.3 MB (4.1 MB with the Sparkle update framework).
A Pod bundle reports 1.3 MB, but its executable is an APFS clone of the Hub's,
so it adds only its icon and `Info.plist` to disk.

## What is measured

- **Launch to window:** time from process start until the window is on screen,
  measured inside the app (`WEBPOD_BENCH=1` prints `launch_ms`). A Pod that has
  to take its session over from the Hub waits about one extra second for the
  handover.
- **Memory:** resident size of the app process, and of the WebKit helper
  processes (web content, networking, GPU) that started after it. Helpers are
  not children of the app, so they are attributed by start time; close other
  WebKit apps for clean numbers.
- **Idle CPU and energy impact:** a 10-second `top` sample after the page has
  settled, summed over the app and its helpers.

Memory for a real service depends almost entirely on the website: the WebKit
helper figure grows with the page, while WebPod's own share stays near the
figures above.
