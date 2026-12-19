<div align="center">
  <h1><img src="assets/poly.caduceus.app.svg" alt="Caduceus logo" width="112" height="112"><br>Caduceus</h1>
  <p><strong>A native desktop companion for AI agents — built for GNOME and Wayland.</strong></p>

  <p>
    <a href="https://github.com/p0lymatic/Caduceus"><img src="https://img.shields.io/badge/platform-Linux-6c8cff?logo=linux&logoColor=white" alt="Linux"></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white" alt="Rust 2021"></a>
    <a href="https://www.gtk.org/"><img src="https://img.shields.io/badge/GTK-4-4a86cf?logo=gtk&logoColor=white" alt="GTK 4"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="Apache 2.0 license"></a>
  </p>
</div>

**Caduceus** is a lightweight Rust desktop app for chatting with **Hermes Agent**, **OpenClaw**, and agents that speak **ACP**. It brings a full chat window, a keyboard-first quick launcher, and a click-through pointer overlay together in one native app.

No Electron, no X11 workarounds, and no simulated mouse or keyboard input. Caduceus is designed around GTK4, libadwaita, and GNOME on Wayland.

## What you can do

- **Work with agent sessions:** browse conversations, stream responses, inspect tool calls and thinking, and approve actions from the chat window.
- **Get to a prompt quickly:** open Spotlight from a keyboard shortcut, send a prompt, attach a desktop screenshot, and move the conversation into the main window when you need more room.
- **Connect the way you work:** use Hermes Agent or OpenClaw over WebSocket, or launch a local ACP-compatible agent.
- **Manage your agent setup:** choose providers and models, use slash commands, and manage skills, tools, and plugins supported by the connected agent.
- **Use native Hermes Desktop workflows:** discover and download chat artifacts, configure capabilities, explore the star map, and inspect workspace files or Git diffs without leaving GTK.
- **Dictate and listen:** optionally record with PipeWire, transcribe through Hermes, and review the result before inserting it into the draft. Replies can be synthesized and played in GTK.
- **Point things out on screen:** let an agent highlight a screen location through Caduceus's built-in MCP overlay. Screen capture uses the desktop portal.
- **Make it yours:** follow the system GTK theme, choose appearance options in Settings, or add custom styles in `~/.config/caduceus/style.css`.

## Screenshots

<div align="center">
  <img src="assets/screenshots/caduceus-welcome.png" width="49%" alt="Caduceus welcome screen">
  <img src="assets/screenshots/caduceus-chat-light.png" width="49%" alt="Caduceus chat with streaming tool output and an image">
  <br><br>
  <img src="assets/screenshots/caduceus-panels.png" width="49%" alt="Custom panel colors">
  <img src="assets/screenshots/caduceus-chat-dark.png" width="49%" alt="Caduceus in dark mode">
  <br><br>
  <img src="assets/screenshots/caduceus-spotlight-minimal.png" width="32%" alt="Spotlight minimal design">
  <img src="assets/screenshots/caduceus-spotlight-glass.png" width="32%" alt="Spotlight glass design">
  <img src="assets/screenshots/caduceus-spotlight-paper.png" width="32%" alt="Spotlight paper design">
</div>

## Video

![Caduceus 1.0 beta promo](assets/screenshots/caduceus-promo.gif)

A short preview of streaming replies, custom panel colors, dark mode, and the Spotlight designs.
[Watch the full 28-second MP4](assets/media/caduceus-promo.mp4).

## Requirements

- Linux with GTK 4.12+ and libadwaita 1.5+ development libraries
- Rust toolchain with Cargo
- A running Hermes Agent or OpenClaw WebSocket gateway, or a local ACP-compatible agent

The app is designed for GNOME on Wayland. The screenshot feature relies on the desktop screenshot portal. Voice capture needs PipeWire's `pw-record`; playback needs a GTK media backend. For the scope of the native port and test commands, see [Hermes Desktop → GTK](docs/hermes-desktop-port.md).

### Install build dependencies

Use the package names for your distribution:

```bash
# Arch Linux
sudo pacman -S rust gtk4 libadwaita pkgconf

# Fedora
sudo dnf install rust cargo gtk4-devel libadwaita-devel pkg-config

# Ubuntu / Debian
sudo apt install cargo rustc libgtk-4-dev libadwaita-1-dev pkg-config
```

Make sure your distribution's GTK and libadwaita development packages meet the minimum versions above.

## Build and run

For a prebuilt copy, go to [Releases](https://github.com/p0lymatic/Caduceus/releases). Each commit pushed to `bleedingedge` gets its own prerelease, even when one push contains multiple commits. Look for `caduceus-bleeding-edge-<7-character SHA>` with the `.bin`, `.AppImage`, `.deb` or `.pkg.tar.zst` extension.

Pull requests into `master` run checks and package builds without publishing. To publish a build manually, choose **Actions → CI → Run workflow** and select a branch. A manual run on `master` publishes `caduceus-beta-<7-character SHA>`. Reruns replace files for the same revision. Version tags such as `v1.0.1` keep their versioned release names.

To build from source:

```bash
git clone --branch bleedingedge https://github.com/p0lymatic/Caduceus.git
cd Caduceus
cargo build --release
./target/release/caduceus
```

To install the binary in your user path:

```bash
install -Dm755 target/release/caduceus ~/.local/bin/caduceus
```

To add it to the application menu, install the icon and create a desktop entry:

```bash
install -Dm644 assets/poly.caduceus.app-bleeding.svg \
  ~/.local/share/icons/hicolor/scalable/apps/poly.caduceus.app.svg
mkdir -p ~/.local/share/applications
cat > ~/.local/share/applications/poly.caduceus.app.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Caduceus
Comment=Native desktop companion for AI agents
Exec=caduceus
Icon=poly.caduceus.app
Terminal=false
Categories=Network;Utility;
StartupNotify=true
StartupWMClass=poly.caduceus.app
EOF
update-desktop-database ~/.local/share/applications
```

You can also run `caduceus` in a terminal.

## Connect an agent

On first launch, open **Settings → Connection** and configure the agent. For a local Hermes Agent gateway, the default WebSocket address is:

```text
ws://127.0.0.1:9119/api/ws
```

The URL and optional authentication token can also be set in `~/.config/caduceus/config.toml`:

```toml
[hermes]
ws_url = "ws://127.0.0.1:9119/api/ws"
auth_token = ""
```

For remote gateways, use the gateway's reachable WebSocket URL and configure its token if required. OpenClaw and ACP connections can be configured from the app's connection settings.

When Caduceus connects to Hermes, it loads the active profile into **Settings → Hermes**. Use the refresh button to pick up changes made elsewhere. If a refresh fails, the last loaded values remain visible and read-only until you retry. Editing the provider or model reveals **Save provider and model**. This changes the default for new chats and leaves running chats alone.

### Model aliases and presets

In the `bleedingedge` build, open the model picker in the composer and click the pencil beside a model. Give it a short alias, pin it to the top, or set its reasoning effort and speed. Search accepts the alias, the original model ID, and the provider name together. **Reset** removes the local preset.

The button shows the model name or alias when known and **Default** while Hermes has no model to report. Selecting a model applies its preset only to that chat. For a new chat, Caduceus waits for Hermes to confirm the model before applying the preset and sending the first message. **Unchanged** leaves that setting alone. Faster tiers may cost more or be unavailable with your provider.

## Keyboard shortcuts

In the main window (Desktop or Classic), press **F1** or choose **Keyboard
shortcuts** from the **Ctrl+K** command palette. The guide shows which keys
work in the window, the sidebar, the chat search and the message editor.

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` | Open the command palette |
| `Ctrl+P` | Switch to a chat from the current Hermes profile’s already loaded list |
| `Ctrl+F` | Find text in the open chat’s already loaded messages |
| `F1` | Open the keyboard shortcuts guide |

Search and quick switching search locally. Selecting a chat can load it if it is not already open or cached.

## Spotlight

Spotlight is a compact prompt window that can be toggled with `caduceus --spotlight` (also available as `caduceus --toggle-spotlight`). In GNOME, assign that command to **Ctrl+Space** under **Settings → Keyboard → Custom Shortcuts**.

To open Spotlight higher, set **Settings → Connection → Spotlight → Raise window on open**. Try 120 logical pixels, then close and reopen Spotlight. The setting is shared across designs and ranges from 0 (normal placement) to 320. Wayland compositors control window placement, so the offset works best when new windows are centered. Caduceus limits the offset on small screens.

**New chat** in the same section or in the design editor’s **Behaviour** tab controls when Spotlight starts fresh. It keeps the current chat by default. Choose **As soon as Spotlight hides** or **After a delay** (3 minutes by default, adjustable from 1 to 1440). Reopening Spotlight restarts the interval. Only time spent hidden counts. Running requests, pending questions and chat history are preserved. **Keep draft when hidden** controls unsent text separately.

On GNOME Shell 45–51, **Settings → Connection** has separate **Always on Top** switches for Spotlight and the pointer overlay. Both start off. Pinned Spotlight stays open when you switch apps. Unpinning restores the previous focus-loss setting.

The first time you enable either switch, click **Set up** to install the bundled [Caduceus – Keep Above extension](integrations/gnome-shell/caduceus-keep-above@p0lymatic.github.io/extension.js) for your user, then sign out and back in. GNOME must allow user extensions. Both windows use the same extension. After setup you can change the switches while the app is running.

| Shortcut | Action |
| --- | --- |
| `Enter` | Send the prompt |
| `Esc` | Cancel a running response or hide Spotlight |
| `Ctrl+S` | Toggle screenshot attachment |
| `Ctrl+L` | Start a fresh Spotlight conversation |
| `Ctrl+O` | Open the conversation in the main window |
| `Ctrl+,` | Open the presets and design editor menu |
| `Alt+1`…`Alt+7` | Switch to a built-in design |

## Run in the background

To keep the agent connection and MCP overlay available while the chat window is closed, start Caduceus in daemon mode:

```bash
caduceus --daemon
```

You can have systemd start it with your user session by creating `~/.config/systemd/user/caduceus.service`:

```ini
[Unit]
Description=Caduceus agent companion
After=graphical-session.target

[Service]
ExecStart=%h/.local/bin/caduceus --daemon
Restart=on-failure
RestartSec=3

[Install]
WantedBy=graphical-session.target
```

Then enable the service:

```bash
systemctl --user daemon-reload
systemctl --user enable --now caduceus.service
```

## MCP pointer overlay

Caduceus provides a small Streamable HTTP MCP server with `point_at` and `clear_pointer` tools. By default, it listens only on `127.0.0.1:9741` at `http://127.0.0.1:9741/mcp`.

Add it to your Hermes Agent MCP server configuration:

```yaml
mcp_servers:
  caduceus_overlay:
    url: http://127.0.0.1:9741/mcp
```

To teach Hermes how to point out controls, install the [Caduceus Overlay skill](skills/caduceus-overlay/SKILL.md) from this checkout and start a new conversation.

```sh
mkdir -p ~/.hermes/skills
cp -R skills/caduceus-overlay ~/.hermes/skills/
```

Attach a full-monitor screenshot and ask “Show me where to click Save.” The marker disappears automatically. Ask “Clear the pointer” to remove it sooner. The skill includes a local Python 3.11+ helper for clients without MCP tools.

To access the server from another machine, change `[overlay].mcp_bind` in Caduceus's config to a reachable interface and set a non-empty `[overlay].mcp_auth_token`. Requests must then include `Authorization: Bearer <token>`; Caduceus refuses to bind to a non-loopback address without a token. Only expose it on a network you trust.

```toml
[overlay]
mcp_bind = "0.0.0.0:9741"
mcp_auth_token = "choose-a-long-random-token"
```

Caduceus stores `config.toml` with owner-only permissions (`0600`) and writes it atomically.

For desktop control, connect your own `cua-driver` MCP server to the agent; Caduceus does not emulate mouse or keyboard input.

## CLI options

| Command | Description |
| --- | --- |
| `caduceus` | Open or focus the main window |
| `caduceus --daemon` | Run in the background without opening the main window |
| `caduceus --spotlight` | Toggle Spotlight (`--toggle-spotlight` is an alias) |
| `caduceus --debug-ws` | Print WebSocket protocol diagnostics |

## License

Caduceus is licensed under the [Apache License 2.0](LICENSE).
