# Caduceus

**Caduceus** is a fast, native **Rust + GTK4 + libadwaita** desktop client for [Hermes Agent](https://github.com/NousResearch/hermes-agent), built specifically for **GNOME on Wayland (Mutter)**.

It ships as a single lightweight binary (`caduceus`) with a background daemon and three integrated surfaces:

1. **Desktop Chat Window** — session management, streaming Markdown with syntax-friendly code blocks and copy buttons, collapsible `Thinking` and `Tool Call` sections, inline action approval cards, clipboard/drag-and-drop attachments, and portal screenshots.
2. **Spotlight Quick Launcher (`Ctrl+Space`)** — a frameless, jump-free overlay bar above any window with instant prompt submission, one-key screenshot toggle (`Ctrl+S`), and seamless handoff (`Ctrl+O`) into the main window.
3. **Click-Through Pointer Overlay** — a transparent fullscreen Cairo overlay driven by a built-in Streamable HTTP MCP server (`point_at` / `clear_pointer`), allowing the agent to visually highlight elements on your screen while clicks pass straight through.

---

## Design Principles

- **Native GNOME / Wayland first:** No Electron, no `wlr-layer-shell`, no X11 hacks, no `uinput` emulation.
- **System theme integration:** Respects your active GTK4 / `libadwaita` palette (including custom themes) and supports user overrides via `~/.config/caduceus/style.css`.
- **Zero-Noise UI:** Clean, dense, distraction-free layout with standard Adwaita symbolic icons.

---

## Requirements

Install Rust and the GTK4 / libadwaita development headers for your distribution:

### Arch Linux
```bash
sudo pacman -S rust gtk4 libadwaita pkgconf
```

### Fedora
```bash
sudo dnf install rust cargo gtk4-devel libadwaita-devel pkg-config
```

### Ubuntu / Debian
```bash
sudo apt install cargo rustc libgtk-4-dev libadwaita-1-dev pkg-config
```

---

## Build & Install

```bash
git clone git@github.com:p0lymatic/Caduceus.git
cd Caduceus
cargo build --release
install -Dm755 target/release/caduceus ~/.local/bin/caduceus
```

### Desktop Entry & Icon (Application Menu)

```bash
install -Dm644 assets/poly.caduceus.app.svg ~/.local/share/icons/hicolor/scalable/apps/poly.caduceus.app.svg
cat << 'EOF' > ~/.local/share/applications/poly.caduceus.app.desktop
[Desktop Entry]
Type=Application
Name=Caduceus
Comment=Native GTK4 client for Hermes Agent
Exec=/home/polym/.local/bin/caduceus
Icon=poly.caduceus.app
Terminal=false
Categories=Network;Utility;
StartupNotify=true
StartupWMClass=poly.caduceus.app
EOF
update-desktop-database ~/.local/share/applications
```

---

## Usage

Caduceus runs as a single-instance `adw::Application` (`poly.caduceus.app`) over D-Bus:

- `caduceus` — open or focus the main chat window.
- `caduceus --daemon` — run in the background without opening windows (keeps the WebSocket connection and MCP overlay server active).
- `caduceus --toggle-spotlight` — toggle the Spotlight quick launcher.
- `caduceus --debug-ws` — print raw WebSocket JSON-RPC frames to `stderr`.

### Spotlight Shortcuts

| Shortcut | Action |
| --- | --- |
| `Enter` | Send prompt |
| `Esc` | Cancel generation (if running) or hide Spotlight |
| `Ctrl+S` | Toggle desktop screenshot attachment |
| `Ctrl+L` | Reset current Spotlight session |
| `Ctrl+O` | Move current conversation into the main window |

---

## `systemd --user` Daemon Setup

Create `~/.config/systemd/user/caduceus.service`:

```ini
[Unit]
Description=Caduceus Hermes Agent GTK4 Daemon
After=graphical-session.target

[Service]
ExecStart=%h/.local/bin/caduceus --daemon
Restart=on-failure
RestartSec=3

[Install]
WantedBy=graphical-session.target
```

Enable and start it:

```bash
systemctl --user daemon-reload
systemctl --user enable --now caduceus.service
```

---

## Global `Ctrl+Space` Shortcut in GNOME

Bind `Ctrl+Space` to `caduceus --toggle-spotlight`:

```bash
gsettings set org.gnome.settings-daemon.plugins.media-keys custom-keybindings \
  "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/caduceus-spotlight/']"

gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/caduceus-spotlight/ \
  name 'Caduceus Spotlight'
gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/caduceus-spotlight/ \
  command 'caduceus --toggle-spotlight'
gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/caduceus-spotlight/ \
  binding '<Primary>space'
```

---

## Configuration

On first launch, Caduceus creates `~/.config/caduceus/config.toml`:

```toml
[hermes]
ws_url = "ws://127.0.0.1:8765/api/ws"
auth_token = ""

[screenshot]
max_width = 1280
jpeg_quality = 80
hide_window_during_capture = true

[spotlight]
width = 760
max_height = 620
hide_on_focus_lost = true

[overlay]
mcp_bind = "127.0.0.1:9741"
top_bar_offset_px = 32
default_duration_sec = 8
```

---

## Hermes Agent & `cua-driver` Integration

To let a remote Hermes Agent inspect your desktop, drive GUI actions via `cua-driver`, and highlight targets with Caduceus's pointer overlay, add `mcp_servers` to `~/.hermes/config.yaml`:

```yaml
mcp_servers:
  # Option 1: Local cua-driver over SSH
  cua_local_ssh:
    command: ssh
    args:
      - <host>
      - cua-driver
      - mcp

  # Option 2: cua-computer-server over Tailscale HTTP
  cua_tailscale:
    url: http://<tailscale-ip>:8000/mcp

  # Built-in Caduceus click-through pointer overlay MCP server
  caduceus_overlay:
    url: http://<tailscale-ip>:9741/mcp
```

> When exposing the overlay MCP server over Tailscale, set `mcp_bind = "0.0.0.0:9741"` under `[overlay]` in `~/.config/caduceus/config.toml`.

---

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
