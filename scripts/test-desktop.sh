#!/bin/bash
# Keep GTK interaction inside a private compositor and isolated config directory.
set -euo pipefail
root=$(mktemp -d)
cleanup() {
    # The private document portal can take a moment to drop its FUSE mount
    # after its session bus stops.
    for attempt in {1..20}; do
        if rm -rf -- "$root" 2>/dev/null; then return 0; fi
        sleep 0.1
    done
    printf 'Could not remove private GTK test directory: %s\n' "$root" >&2
}
trap cleanup EXIT
# Preserve only toolchain/cache locations; the app, Hermes and portals must not
# see real user settings, sessions or authentication in HOME.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$root/home" HERMES_HOME="$root/hermes"
mkdir -m 700 -- "$HOME" "$HERMES_HOME"
export XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache"
export XDG_DATA_HOME="$root/data"
export XDG_RUNTIME_DIR="$root/runtime"
export XDG_STATE_HOME="$root/state"
export GIO_USE_VFS=local GSETTINGS_BACKEND=memory
mkdir -m 700 -- "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME"
if (( $# == 0 )); then
    set -- cargo test --locked --quiet desktop_workflows -- --ignored --test-threads=1 --nocapture
fi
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
    export GDK_BACKEND=wayland GTK_A11Y=none GSK_RENDERER=cairo G_DEBUG=fatal-criticals GDK_DEBUG=no-portals
    "$@"
' caduceus-private-display "$@"
