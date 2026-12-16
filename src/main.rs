pub mod config;
pub mod mcp_overlay;
pub mod protocol;
pub mod screenshot;
pub mod state;
pub mod ui;
pub mod ws;

use crate::config::Config;
use crate::state::{AppState, BackendEvent, UiCommand};
use clap::Parser;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

const APP_ID: &str = "poly.caduceus.app";

const BASE_CSS: &str = r#"
.sidebar-status-bar {
    padding: 6px 10px;
    border-top: 1px solid @borders;
}

.instance-btn {
    border-radius: 8px;
    padding: 4px 8px;
    transition: background-color 160ms ease;
}

.status-dot {
    min-width: 8px;
    min-height: 8px;
    border-radius: 999px;
    transition: background-color 220ms ease, box-shadow 220ms ease;
}

.status-connected {
    background-color: @success_color;
    box-shadow: 0 0 6px alpha(@success_color, 0.55);
}

.status-connecting {
    background-color: @warning_color;
    box-shadow: 0 0 6px alpha(@warning_color, 0.45);
}

.status-disconnected {
    background-color: @error_color;
}

.user-bubble {
    background-color: alpha(@accent_bg_color, 0.14);
    border: 1px solid alpha(@accent_bg_color, 0.25);
    border-radius: 12px;
    padding: 10px 14px;
    transition: background-color 180ms ease;
}

.assistant-bubble {
    padding: 4px 2px;
}

.code-block {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 10px;
}

.code-header {
    padding: 4px 10px;
    border-bottom: 1px solid @borders;
    background-color: alpha(@view_bg_color, 0.5);
}

.code-lang {
    font-size: 0.85em;
    opacity: 0.75;
}

.code-content {
    font-family: monospace;
    font-size: 0.92em;
    padding: 8px 12px;
}

.tool-card {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 10px;
    transition: border-color 180ms ease, background-color 180ms ease;
}

.tool-card:hover {
    border-color: alpha(@accent_bg_color, 0.45);
}

.tool-card-header {
    padding: 6px 10px;
    border-radius: 10px;
}

.tool-card-body {
    border-top: 1px solid @borders;
    padding: 6px 10px;
}

.tool-chevron {
    transition: transform 200ms cubic-bezier(0.2, 0.8, 0.2, 1);
    opacity: 0.7;
}

.tool-chevron.expanded {
    transform: rotate(90deg);
}

.tool-icon {
    opacity: 0.85;
}

.tool-name {
    font-weight: 600;
    font-size: 0.92em;
}

.tool-status-ok {
    color: @success_color;
}

.tool-status-err {
    color: @error_color;
}

.approval-card {
    background-color: alpha(@warning_color, 0.10);
    border: 1px solid alpha(@warning_color, 0.45);
    border-radius: 10px;
    padding: 10px 14px;
}

.composer-box {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 14px;
    padding: 5px 8px;
    transition: border-color 180ms ease, box-shadow 180ms ease;
}

.composer-box:focus-within {
    border-color: alpha(@accent_bg_color, 0.65);
    box-shadow: 0 0 0 2px alpha(@accent_bg_color, 0.16);
}

.composer-box textview,
.composer-box textview text {
    background-color: transparent;
    background-image: none;
}

.attachment-chip {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 8px;
    padding: 4px 8px;
}

window.transparent-window,
window.background.transparent-window,
.transparent-window {
    background-color: transparent;
    background-image: none;
    background: none;
    box-shadow: none;
}

.spotlight-card {
    background-color: @window_bg_color;
    border: 1px solid @borders;
    border-radius: 14px;
    box-shadow: 0 10px 32px rgba(0, 0, 0, 0.40);
    margin: 12px;
    transition: box-shadow 220ms ease;
}

.spotlight-input-row {
    padding: 8px 12px;
}

.spotlight-entry {
    background: transparent;
    border: none;
    box-shadow: none;
    font-size: 1.05em;
}

.spotlight-status-row {
    padding: 6px 14px;
    border-top: 1px solid @borders;
    opacity: 0.85;
}

.spotlight-response-area {
    border-top: 1px solid @borders;
    padding: 10px 14px;
}
"#;

#[derive(Debug, Parser, Clone)]
#[command(name = "caduceus", version, about = "Native GTK4 client for Hermes Agent")]
pub struct Cli {
    #[arg(long)]
    pub daemon: bool,

    #[arg(long, alias = "toggle-spotlight")]
    pub spotlight: bool,

    #[arg(long)]
    pub debug_ws: bool,
}

fn load_css() {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(BASE_CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let user_css = Config::user_css_path();
    if user_css.exists() {
        let user_provider = gtk4::CssProvider::new();
        user_provider.load_from_path(&user_css);
        gtk4::style_context_add_provider_for_display(
            &display,
            &user_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    }
}

fn main() -> gtk4::glib::ExitCode {
    let initial_cli = Cli::parse();

    let env_filter = if initial_cli.debug_ws {
        "caduceus=debug,info"
    } else {
        "caduceus=info,warn"
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(env_filter)),
        )
        .with_writer(std::io::stderr)
        .init();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let ui_tx_cell: Rc<RefCell<Option<async_channel::Sender<UiCommand>>>> =
        Rc::new(RefCell::new(None));
    let state_cell: Rc<RefCell<Option<Rc<RefCell<AppState>>>>> = Rc::new(RefCell::new(None));
    let main_win_cell: Rc<RefCell<Option<ui::main_window::MainWindow>>> =
        Rc::new(RefCell::new(None));
    let spotlight_cell: Rc<RefCell<Option<ui::spotlight::SpotlightWindow>>> =
        Rc::new(RefCell::new(None));
    let overlay_cell: Rc<RefCell<Option<ui::overlay::PointerOverlay>>> =
        Rc::new(RefCell::new(None));
    let hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));

    let startup_debug_ws = initial_cli.debug_ws;
    let ui_tx_startup = ui_tx_cell.clone();
    let state_startup = state_cell.clone();
    let main_win_startup = main_win_cell.clone();
    let spotlight_startup = spotlight_cell.clone();
    let overlay_startup = overlay_cell.clone();

    app.connect_startup(move |app| {
        load_css();
        let config = Config::load_or_create();

        let (ui_tx, ui_rx) = async_channel::unbounded::<UiCommand>();
        let (ev_tx, ev_rx) = async_channel::unbounded::<BackendEvent>();

        let app_state = Rc::new(RefCell::new(AppState::new(config.clone())));

        let ws_cfg = config.clone();
        let ws_ev_tx = ev_tx.clone();
        let mcp_ev_tx = ev_tx.clone();
        std::thread::Builder::new()
            .name("caduceus-tokio".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("failed to build tokio runtime");
                rt.block_on(async move {
                    let mcp_bind = ws_cfg.overlay.mcp_bind.clone();
                    tokio::spawn(async move {
                        mcp_overlay::run_server(mcp_bind, mcp_ev_tx).await;
                    });
                    ws::client::run_backend(ws_cfg, startup_debug_ws, ui_rx, ws_ev_tx).await;
                });
            })
            .expect("failed to spawn tokio background thread");

        let main_win = ui::main_window::MainWindow::new(app, app_state.clone(), ui_tx.clone());
        let spotlight = ui::spotlight::SpotlightWindow::new(app, app_state.clone(), ui_tx.clone());
        spotlight.set_open_in_main_handler(main_win.clone());
        let overlay = ui::overlay::PointerOverlay::new(app, app_state.clone());

        *ui_tx_startup.borrow_mut() = Some(ui_tx.clone());
        *state_startup.borrow_mut() = Some(app_state.clone());
        *main_win_startup.borrow_mut() = Some(main_win.clone());
        *spotlight_startup.borrow_mut() = Some(spotlight.clone());
        *overlay_startup.borrow_mut() = Some(overlay.clone());

        let mw_ev = main_win.clone();
        let sp_ev = spotlight.clone();
        let ov_ev = overlay.clone();
        let st_ev = app_state.clone();
        let tx_ev = ui_tx.clone();

        gtk4::glib::spawn_future_local(async move {
            while let Ok(event) = ev_rx.recv().await {
                ui::handle_backend_event(event, &st_ev, &mw_ev, &sp_ev, &ov_ev, &tx_ev);
            }
        });
    });

    let main_win_cmd = main_win_cell.clone();
    let spotlight_cmd = spotlight_cell.clone();
    let hold_cmd = hold_guard.clone();

    app.connect_command_line(move |app, cmd_line| {
        let args: Vec<std::ffi::OsString> = cmd_line.arguments();
        let parsed = Cli::try_parse_from(&args).unwrap_or(Cli {
            daemon: false,
            spotlight: false,
            debug_ws: false,
        });

        if parsed.daemon {
            if hold_cmd.borrow().is_none() {
                *hold_cmd.borrow_mut() = Some(app.hold());
            }
            if let Some(mw) = main_win_cmd.borrow().as_ref() {
                mw.set_daemon_mode(true);
            }
            tracing::info!("Caduceus daemon mode active");
        } else if parsed.spotlight {
            if hold_cmd.borrow().is_none() {
                *hold_cmd.borrow_mut() = Some(app.hold());
            }
            if let Some(mw) = main_win_cmd.borrow().as_ref() {
                mw.set_daemon_mode(true);
            }
            if let Some(sp) = spotlight_cmd.borrow().as_ref() {
                sp.toggle();
            }
        } else if let Some(mw) = main_win_cmd.borrow().as_ref() {
            mw.present();
        }

        0
    });

    app.run()
}
