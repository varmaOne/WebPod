#!/bin/sh
# Benchmark the release build: launch time, memory, idle CPU and energy impact.
#
#   ./scripts/package.sh && ./scripts/bench.sh [url]
#
# Uses a throwaway data folder, launches everything in the background, and
# cleans up after itself. Numbers go to stdout as a Markdown table.
#
# WebKit runs pages in helper processes that are not children of the app, so a
# Pod's helpers are taken to be the com.apple.WebKit processes that started
# after it did. Close other WebKit apps for the cleanest numbers.
set -eu
cd "$(dirname "$0")/.."

URL=${1:-https://example.com/}
RUNS=${RUNS:-5}
IDLE=${IDLE:-15}
APP=$PWD/dist/WebPod.app
HUB=$APP/Contents/MacOS/WebPod
[ -x "$HUB" ] || { echo "Build first: ./scripts/package.sh" >&2; exit 1; }

export WEBPOD_HOME
WEBPOD_HOME=$(mktemp -d)
LOG=$WEBPOD_HOME/launch.log
CREATED=$("$HUB" --create-pod "Bench Pod" "$URL")
POD_ID=${CREATED%%	*}
POD_APP=${CREATED#*	}
POD=$POD_APP/Contents/MacOS/WebPodRuntime

seconds() { # ps etime ([[dd-]hh:]mm:ss) to seconds
    echo "$1" | awk -F'[-:]' '{ s = 0; for (i = 1; i <= NF; i++) s = s * (i == 1 && NF == 4 ? 24 : 60) + $i; print s }'
}

# Launch `app` in the background, wait for its window, print the pid.
launch() {
    : > "$LOG"
    open -g -n --env WEBPOD_HOME="$WEBPOD_HOME" --env WEBPOD_BENCH=1 --stderr "$LOG" "$1"
    i=0
    until grep -q launch_ms "$LOG" 2>/dev/null; do
        i=$((i + 1)); [ $i -lt 100 ] || { echo "no window from $1" >&2; exit 1; }
        sleep 0.1
    done
    pgrep -f "$2" | head -1
}

quit() { kill "$1" 2>/dev/null || true; while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; sleep 1.2; }

median_launch() {
    values=""
    n=0
    while [ $n -lt "$RUNS" ]; do
        pid=$(launch "$1" "$2")
        values="$values $(sed -n 's/.*launch_ms=\([0-9]*\).*/\1/p' "$LOG")"
        quit "$pid"
        n=$((n + 1))
    done
    echo "$values" | tr ' ' '\n' | grep . | sort -n | awk '{ v[NR] = $1 } END { print v[int((NR + 1) / 2)] }'
}

# Print "main_rss_mb helpers_rss_mb cpu_percent energy_impact" for a running app after it settles.
measure() {
    pid=$1
    sleep "$IDLE"
    age=$(seconds "$(ps -o etime= -p "$pid" | tr -d ' ')")
    helpers=$(ps -axo pid=,etime=,comm= | grep 'com.apple.WebKit' | while read -r hpid hage _; do
        if [ "$(seconds "$hage")" -le "$age" ]; then echo "$hpid"; fi
    done)
    main_rss=$(ps -o rss= -p "$pid" | awk '{ printf "%.0f", $1 / 1024 }')
    helper_rss=$(for h in $helpers; do ps -o rss= -p "$h" 2>/dev/null; done | awk '{ s += $1 } END { printf "%.0f", s / 1024 }')
    pids=""
    for p in $pid $helpers; do pids="$pids -pid $p"; done
    # The second top sample is an average over the interval.
    # shellcheck disable=SC2086
    usage=$(top -l 2 -s 10 $pids -stats cpu,power | awk '/^%CPU/ { block++ ; next } block == 2 && NF == 2 { cpu += $1; power += $2 } END { printf "%.1f %.1f", cpu, power }')
    echo "$main_rss $helper_rss $usage"
}

hub_launch=$(median_launch "$APP" "$HUB")
pod_launch=$(median_launch "$POD_APP" "$POD")

pid=$(launch "$APP" "$HUB"); set -- $(measure "$pid"); hub_stats="$1 | $2 | $3 | $4"; quit "$pid"
pid=$(launch "$POD_APP" "$POD"); set -- $(measure "$pid"); pod_stats="$1 | $2 | $3 | $4"; quit "$pid"

echo "| | Launch to window (ms, median of $RUNS) | App memory (MB) | WebKit helpers (MB) | Idle CPU (%) | Energy impact |"
echo "|---|---|---|---|---|---|"
echo "| Hub (no Pod open) | $hub_launch | $hub_stats |"
echo "| Pod ($URL) | $pod_launch | $pod_stats |"
echo
echo "Binary: $(du -k "$HUB" | cut -f1) KB. App bundle: $(du -sk "$APP" | cut -f1) KB. Pod bundle: $(du -sk "$POD_APP" | cut -f1) KB."
echo "$(sw_vers -productName) $(sw_vers -productVersion), $(sysctl -n machdep.cpu.brand_string), $(date +%Y-%m-%d)."

# Clean up: the throwaway data folder and the WebKit entries of the Pod created here.
WEBKIT=$HOME/Library/WebKit
rm -rf "$WEBKIT/one.varma.webpod.pod.$(echo "$POD_ID" | tr -d -)"
rm -f "$WEBKIT/one.varma.webpod/WebsiteDataStore/$POD_ID"
rm -rf "$WEBPOD_HOME"
