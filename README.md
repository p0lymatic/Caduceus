# Caduceus

Нативный GTK4 + libadwaita клиент для Hermes Agent под GNOME Wayland (Mutter).

## Системные зависимости для сборки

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

## Сборка и установка

```bash
cargo build --release
install -Dm755 target/release/caduceus ~/.local/bin/caduceus
```

## Режимы запуска

- `caduceus` — открыть или сфокусировать основное окно.
- `caduceus --daemon` — фоновый режим без открытия окон (держит WebSocket и MCP-сервер активными).
- `caduceus --toggle-spotlight` — показать/скрыть быструю вызывалку Spotlight.
- `caduceus --debug-ws` — вывод сырых JSON-фреймов WebSocket в stderr.

## `systemd --user` сервис (`~/.config/systemd/user/caduceus.service`)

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

Активация:
```bash
systemctl --user daemon-reload
systemctl --user enable --now caduceus.service
```

## Глобальный хоткей `Ctrl+Space` в GNOME

Настройка через `gsettings`:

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

## Интеграция с Hermes Agent и `cua-driver` (`~/.hermes/config.yaml`)

Для удаленного сервера Hermes Agent добавьте `mcp_servers`:

```yaml
mcp_servers:
  # Вариант 1: локальный cua-driver через SSH
  cua_local_ssh:
    command: ssh
    args:
      - <host>
      - cua-driver
      - mcp

  # Вариант 2: cua-computer-server по HTTP через Tailscale
  cua_tailscale:
    url: http://<tailscale-ip>:8000/mcp

  # Встроенный MCP-сервер click-through оверлея-указки Caduceus
  caduceus_overlay:
    url: http://<tailscale-ip>:9741/mcp
```

> При использовании по Tailscale установите `mcp_bind = "0.0.0.0:9741"` в `~/.config/caduceus/config.toml` (раздел `[overlay]`).

## Переопределение стилей

Кастомные стили GTK4 CSS можно положить в `~/.config/caduceus/style.css`.
