use super::*;
use crate::{config::Config, desktop_api::Rpc};
use std::time::Duration;
use tokio::sync::mpsc;

#[test]
fn numeric_fields_accept_decimal_comma_and_reject_non_numbers() {
    assert_eq!(parse_number("0,75"), Some(json!(0.75)));
    assert_eq!(parse_number("42"), Some(json!(42)));
    assert_eq!(parse_number("NaN"), None);
    assert_eq!(parse_number("inf"), None);
    assert_eq!(parse_number("text"), None);
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..300 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(12)).await;
    }
    panic!("timed out waiting for the Hermes form");
}

fn find<T: IsA<gtk4::Widget> + Clone + 'static>(
    w: &gtk4::Widget,
    condition: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Some(t) = w.downcast_ref::<T>() {
        if condition(t) {
            return Some(t.clone());
        }
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(found) = find(&c, condition) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

#[test]
#[ignore = "requires a private GTK display"]
fn hermes_preferences_workflow() {
    adw::init().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let config = Config::default();
    crate::load_css(&config.appearance);
    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (api, mut calls, mut http) = rt.block_on(async {
        let (captured, hits) = mpsc::unbounded_channel();
        let unavailable = fail.clone();
        let app = axum::Router::new().fallback(
            move |method: axum::http::Method, uri: axum::http::Uri, body: axum::body::Bytes| {
                let assignment = uri.path() == "/api/model/set";
                let _ = captured.send((method, uri, body));
                let down = unavailable.load(std::sync::atomic::Ordering::Relaxed);
                async move {
                    if down {
                        return (
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            axum::Json(json!({})),
                        );
                    }
                    if assignment {
                        return (
                            axum::http::StatusCode::OK,
                            axum::Json(json!({
                                "ok":true, "scope":"main", "provider":"canonical", "model":"v2"
                            })),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(json!({"agent":{"max_turns":72},"display":{"timestamps":true}})),
                    )
                }
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (send, receive) = mpsc::channel::<Rpc>(8);
        (
            Api::new(&ws, false, None, "", send)
                .unwrap()
                .pin_first_route(&config),
            receive,
            hits,
        )
    });
    let (tx, commands) = async_channel::unbounded();
    let state = Rc::new(RefCell::new(AppState::new(config)));
    let connect = |api: Api| {
        let mut st = state.borrow_mut();
        st.desktop_api = Some(api);
        st.connection = ConnectionStatus::Connected;
        drop(st);
        connection_changed(&state);
    };
    glib::MainContext::default().block_on(async {
        connect(api.clone());
        // The fetch begins before a preferences window even exists.
        wait_for(|| !calls.is_empty() && !http.is_empty()).await;
        let get = calls.try_recv().unwrap();
        assert_eq!(get.method, "config.get");
        assert_eq!(get.params,json!({"key":"full","profile":"default"}));
        let (method,uri,_) = http.try_recv().unwrap();
        assert_eq!(method,"GET");
        assert_eq!(uri.to_string(),"/api/config?profile=default");
        let (page, sync) = page(&state,&tx,Lang::En);
        ACTIVE_HERMES_SYNC.with(|slot| *slot.borrow_mut() = Some((0,sync.clone())));
        sync();
        let win = adw::PreferencesWindow::new();
        win.set_default_size(620,740);
        win.add(&page);
        win.present();
        let entry = |key| find::<adw::EntryRow>(page.upcast_ref(),&|row| row.title() == tr(Lang::En,key)).unwrap();
        get.reply.send(Ok(json!({"config":{"model":{"default":"Current","provider":"test"},"terminal":{"cwd":"/code"}}}))).unwrap();
        wait_for(|| matches!(state.borrow().hermes_settings,Settings::Ready{..})).await;
        glib::timeout_future(Duration::from_millis(210)).await;
        crate::ui::test_support::photograph(win.upcast_ref(),"hermes-settings");
        assert_eq!(entry("provider").text(),"test");
        assert_eq!(entry("model").text(),"Current");
        assert_eq!(entry("working_dir").text(),"/code");
        let assign = find::<gtk4::Button>(page.upcast_ref(),&|b| b.label().as_deref()==Some("Save provider and model")).unwrap();
        assert!(!assign.is_visible());
        let approval = find::<adw::ComboRow>(page.upcast_ref(),&|row| row.title() == tr(Lang::En,"approval_mode")).unwrap();
        let selected = || approval.selected_item().and_downcast::<gtk4::StringObject>().unwrap().string();
        assert_eq!(selected(), "Default");
        assert_eq!(approval.model().unwrap().n_items(), 4);
        let number = find::<adw::EntryRow>(page.upcast_ref(),&|row| row.text()=="72").unwrap();
        assert!(calls.is_empty() && http.is_empty() && commands.is_empty());
        entry("model").set_text("unapplied edit");
        number.set_text("91");
        number.emit_by_name::<()>("apply",&[]);
        wait_for(|| !http.is_empty() && number.is_sensitive()).await;
        let (method,uri,body) = http.try_recv().unwrap();
        assert_eq!(method,"PUT");
        assert_eq!(uri.to_string(),"/api/config?preserve_language=true&profile=default");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"config":{"agent":{"max_turns":91}}}));
        assert_eq!(entry("model").text(),"unapplied edit");
        assert!(calls.is_empty() && http.is_empty());
        fail.store(true, std::sync::atomic::Ordering::Relaxed);
        refresh(&state);
        refresh(&state);
        wait_for(|| !calls.is_empty() && !http.is_empty()).await;
        assert_eq!(calls.len(),1);
        assert_eq!(http.try_recv().unwrap().0,"GET");
        calls.try_recv().unwrap().reply.send(Err("offline".into())).unwrap();
        wait_for(|| matches!(state.borrow().hermes_settings,Settings::Ready{refresh:Refresh::Stale,..})).await;
        assert!(!entry("provider").is_sensitive());
        assert_eq!(entry("provider").text(),"test");
        assert_eq!(entry("model").text(),"unapplied edit");
        assert_eq!(number.text(),"91");

        fail.store(false, std::sync::atomic::Ordering::Relaxed);
        refresh(&state);
        wait_for(|| !calls.is_empty() && !http.is_empty()).await;
        assert_eq!(http.try_recv().unwrap().0,"GET");
        calls.try_recv().unwrap().reply.send(Ok(json!({"config":{"model":{"provider":"updated","default":"fresh"},"approvals":{"mode":"smart"}}}))).unwrap();
        wait_for(|| entry("provider").is_sensitive()).await;
        assert_eq!(entry("provider").text(),"updated");
        assert_eq!(entry("model").text(),"unapplied edit");
        assert_eq!(number.text(),"72");
        assert_eq!(selected(), tr(Lang::En,"approval_smart"));
        assert_eq!(approval.model().unwrap().n_items(), 3);
        assert!(calls.is_empty() && http.is_empty() && commands.is_empty());

        entry("provider").set_text("");
        assert!(assign.is_visible() && !assign.is_sensitive());
        entry("provider").set_text("replacement");
        entry("model").set_text(" new-model ");
        assert!(assign.is_sensitive() && http.is_empty());
        glib::timeout_future(Duration::from_millis(150)).await;
        crate::ui::test_support::photograph(win.upcast_ref(),"hermes-model-edit");
        for reject in [true, false] {
            fail.store(reject, std::sync::atomic::Ordering::Relaxed);
            assign.emit_clicked();
            assert!(!entry("provider").is_sensitive() && !entry("model").is_sensitive());
            wait_for(|| !http.is_empty() && entry("model").is_sensitive()).await;
            let (method,uri,body) = http.try_recv().unwrap();
            assert_eq!(method,"POST");
            assert_eq!(uri.to_string(),"/api/model/set?profile=default");
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"scope":"main","provider":"replacement","model":"new-model"}));
            assert_eq!(assign.is_visible(), reject);
            if reject {
                assert_eq!(entry("model").text(), " new-model ");
                assert!(commands.is_empty() && entry("model").has_css_class("error"));
            }
        }
        assert_eq!(entry("provider").text(),"canonical");
        assert_eq!(entry("model").text(),"v2");
        assert!(matches!(commands.try_recv(),Ok(UiCommand::FetchModels)));
        assert!(calls.is_empty() && http.is_empty() && commands.is_empty());
        refresh(&state);
        wait_for(|| !calls.is_empty()).await;
        let late = calls.try_recv().unwrap();
        state.borrow_mut().connection = ConnectionStatus::Disconnected;
        connection_changed(&state);
        let _ = late.reply.send(Ok(json!({"config":{"model":"stale"}})));
        glib::timeout_future(Duration::from_millis(80)).await;
        assert!(matches!(state.borrow().hermes_settings, Settings::Disconnected));
        assert_eq!(entry("model").text(),"");
        ACTIVE_HERMES_SYNC.with(|slot| *slot.borrow_mut() = None);
        win.close();
    });
}
