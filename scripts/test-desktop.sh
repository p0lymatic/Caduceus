#!/bin/bash
# Keep GTK interaction inside a private compositor and isolated config directory.
set -euo pipefail
export XDG_CONFIG_HOME
XDG_CONFIG_HOME=$(mktemp -d)
trap 'rm -rf -- "$XDG_CONFIG_HOME"' EXIT
dbus-run-session -- bash -eu -c '
    export WAYLAND_DISPLAY=caduceus-qa-$$
    unset DISPLAY
    mutter --headless --wayland --no-x11 --wayland-display="$WAYLAND_DISPLAY" --virtual-monitor=1600x1000 >"$XDG_CONFIG_HOME/mutter.log" 2>&1 &
    compositor=$!
    trap "kill $compositor 2>/dev/null || true" EXIT
    for attempt in {1..100}; do
        if test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"; then break; fi
        if ! kill -0 "$compositor"; then cat "$XDG_CONFIG_HOME/mutter.log"; exit 1; fi
        sleep 0.1
    done
    export GDK_BACKEND=wayland GTK_A11Y=none GSK_RENDERER=cairo G_DEBUG=fatal-criticals
    cargo test --quiet desktop_workflows -- --ignored --test-threads=1 --nocapture
'
