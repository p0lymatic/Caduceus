use super::*;
use crate::ui::test_support::photograph;
use crate::{
    config::Config,
    state::{AppState, ConnectionStatus, SessionState, SessionSummary},
};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
    time::Duration,
};

fn descendants<T: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<T> {
    let mut result = vec![];
    let mut cursor = root.first_child();
    while let Some(w) = cursor {
        if let Ok(child) = w.clone().downcast::<T>() {
            result.push(child);
        }
        result.extend(descendants(&w));
        cursor = w.next_sibling();
    }
    result
}

fn click(root: &impl IsA<gtk4::Widget>, label: &str) {
    let buttons: Vec<gtk4::Button> = descendants(root);
    let b = buttons
        .iter()
        .find(|b| b.label().as_deref() == Some(label) || b.tooltip_text().as_deref() == Some(label))
        .unwrap_or_else(|| panic!("Missing action {label}"));
    assert!(b.is_sensitive());
    b.emit_clicked();
}
async fn settle() {
    glib::timeout_future(Duration::from_millis(330)).await;
}
fn shot(mw: &MainWindow, name: &str) {
    photograph(mw.window().upcast_ref(), name);
}
type Requests = Arc<Mutex<Vec<(String, String, Value)>>>;
const MIXED_PATH: &str = "notes/план & 100%25.md";
fn diff_text(root: &impl IsA<gtk4::Widget>) -> Option<String> {
    let v = descendants::<gtk4::TextView>(root)
        .into_iter()
        .find(|t| t.is_mapped())?;
    assert!(!v.is_editable());
    let b = v.buffer();
    Some(b.text(&b.start_iter(), &b.end_iter(), false).to_string())
}

async fn mock(
    request: axum::extract::Request,
    requests: Requests,
    delayed_git: Arc<tokio::sync::Notify>,
    delayed_diff: Arc<tokio::sync::Notify>,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let url = request.uri().to_string();
    let method = request.method().to_string();
    assert_eq!(request.headers()["X-Hermes-Session-Token"], "fixture");
    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    requests
        .lock()
        .unwrap()
        .push((method.clone(), url.clone(), v.clone()));
    let route = url.split('?').next().unwrap();
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or_default();
    let uri = reqwest::Url::parse(&format!("http://fixture.invalid/?{query}")).unwrap();
    let fields = uri
        .query_pairs()
        .collect::<std::collections::BTreeMap<_, _>>();
    let path = fields.get("path").map(|v| v.as_ref()).unwrap_or_default();
    let file = fields.get("file").map(|v| v.as_ref()).unwrap_or_default();
    let staged = fields.get("staged").map(|v| v.as_ref());
    if method == "GET" && route == "/api/git/review/list" {
        match path {
            "/home/agent/old-git" => {
                return (
                    StatusCode::NOT_FOUND,
                    axum::Json(json!({"detail":"Not Found"})),
                )
                    .into_response()
            }
            "/home/agent/forbidden-git" => {
                return (
                    StatusCode::FORBIDDEN,
                    axum::Json(json!({"detail":"Fixture access denied"})),
                )
                    .into_response()
            }
            "/home/agent/resource-missing-git" => {
                return (
                    StatusCode::NOT_FOUND,
                    axum::Json(json!({"detail":"Repository not found"})),
                )
                    .into_response()
            }
            "/home/agent/unavailable-git" => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(json!({"detail":"Fixture down"})),
                )
                    .into_response()
            }
            "/home/agent/malformed-git" => return (StatusCode::OK, "not json").into_response(),
            "/home/agent/clean-git" => {
                return axum::Json(json!({"files":[],"base":null})).into_response()
            }
            _ => {}
        }
    }
    if method == "GET" && route == "/api/git/review/diff" && path == "/home/agent/no-diff" {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"detail":"Not Found"})),
        )
            .into_response();
    }
    axum::Json(match (method.as_str(), route) {
        ("GET", path) if path.ends_with("/mutation-snapshot") => {
            let id = percent_encoding::percent_decode_str(path.split('/').nth(3).unwrap())
                .decode_utf8_lossy();
            if id == "draft" {
                json!({"session_id":id,"exists":true,"runtime_revision":4,"runtime_generation":2})
            } else {
                json!({"session_id":id,"exists":false,"runtime_revision":0})
            }
        }
        ("POST", "/api/sessions/import") => {
            json!({"ok":true,"imported":1,"imported_ids":[v["sessions"][0]["id"]]})
        }
        ("GET", "/api/sessions") if fields.get("limit").is_some_and(|s|s=="50") => json!({"total":1,"sessions":[
            {"id":"tool-history-fixture","title":"Fixture next chat","message_count":1,"source":"gui"}
        ]}),
        ("GET", "/api/profiles/sessions") => json!({"total":2,"sessions":[
            {"id":"artifact-chat","title":"Подготовка релиза","profile":"default","started_at":1_777_789_000.0},
            {"id":"unavailable","title":"Недоступный чат","profile":"default","started_at":1_777_789_000.0}
        ]}),
        ("GET", "/api/sessions/artifact%2Dchat/messages") => json!({
            "profile":"default","messages":[
                {"role":"user","content":"https://ignore.example/"},
                {"role":"assistant","content":"Готов [отчёт](#media:%2Fworkspace%2FQ1%20report.csv)."}
            ], "pagination":{"limit":64,"offset":0}
        }),
        ("GET", "/api/fs/read-text") => {
            json!({"binary":false,"truncated":false,"text":"fixture,42\n","byteSize":11})
        }
        ("GET", "/api/skills") => json!([
            {"name":"release-note","description":"Draft release notes","enabled":true,"locked":false,"category":"writing"}
        ]),
        ("GET", "/api/skills/content") => {
            json!({"name":"release-note","content":"# Fixture skill\n"})
        }
        ("PUT", "/api/skills/content") => json!({"success":true}),
        ("PUT", "/api/skills/lock") => json!({"ok":true,"locked":true}),
        ("GET", "/api/tools/toolsets") => json!([
            {"name":"files","label":"Files","configured":true,"enabled":true,"tools":["read_file"]}
        ]),
        ("GET", "/api/tools/toolsets/files/config") => json!({"has_category":false,"providers":[]}),
        ("GET", "/api/mcp/servers") => json!({"servers":[
            {"name":"fixture-server","transport":"http","enabled":true,"source":"config"}
        ]}),
        ("POST", "/api/mcp/servers/fixture%2Dserver/test") => {
            json!({"ok":true,"tools":[{"name":"list_reports","description":"Lists reports"}]})
        }
        ("GET", "/api/fs/list") if url.contains("path=%2Fhome%2Fagent%2Fempty") => {
            json!({"entries":[]})
        }
        ("GET", "/api/fs/list") if url.contains("path=%2Fhome%2Fagent%2Fdenied") => {
            json!({"entries":[],"error":"EACCES"})
        }
        ("GET", "/api/fs/list") if url.contains("path=%2Fhome%2Fagent%2Fproject%2Fnotes") => {
            json!({"entries":[
                {"name":"summary.txt","path":"/home/agent/project/notes/summary.txt","isDirectory":false}
            ]})
        }
        ("GET", "/api/fs/list") => json!({"entries":[
            {"name":"notes","path":"/home/agent/project/notes","isDirectory":true}
        ]}),
        ("GET", "/api/tools/terminal/backends") => json!({"active":"local","backends":[]}),
        ("GET", "/api/fs/git-root") if url.contains("path=%2Fhome%2Fagent%2Fslow") => {
            json!({"root":"/home/agent/slow"})
        }
        ("GET", "/api/fs/git-root") if url.contains("path=%2Fhome%2Fagent%2Froot%2Dinflight") => {
            delayed_git.notified().await;
            json!({"root":"/home/agent/root-inflight"})
        }
        ("GET", "/api/fs/git-root") if url.contains("path=%2Fhome%2Fagent%2Fempty") => {
            json!({"root":null})
        }
        ("GET", "/api/fs/git-root") => json!({"root":path}),
        ("GET", "/api/git/status") if url.contains("path=%2Fhome%2Fagent%2Fslow") => {
            delayed_git.notified().await;
            json!({"branch":"outdated-fixture","changed":19,"files":[]})
        }

        ("GET", "/api/git/status") if path=="/home/agent/track-race" => {
            let tracked=requests.lock().unwrap().iter().any(|(_,u,_)|u.starts_with("/api/git/review/diff?path=%2Fhome%2Fagent%2Ftrack%2Drace"));
            json!({"branch":"overhaul","changed":1,"files":[
                {"path":"racy.txt","staged":tracked,"unstaged":!tracked,"untracked":!tracked,"conflicted":false}
            ]})
        }
        ("GET", "/api/git/review/list") if path=="/home/agent/track-race" => json!({"base":null,"files":[
            {"path":"racy.txt","status":"?","staged":false}
        ]}),
        ("GET", "/api/git/review/diff") if path=="/home/agent/track-race" => json!({
            "diff":"diff --git a/racy b/racy\nnew file mode 100644\n--- /dev/null\n+++ b/racy\n+Not confirmed"
        }),
        ("GET", "/api/git/status") if path=="/home/agent/clean-git" => json!({"branch":"clean","changed":0,"files":[]}),
        ("GET", "/api/git/status") => {
            json!({"branch":"overhaul","ahead":1,"behind":0,"changed":6,"files":[
                {"path":MIXED_PATH,"staged":true,"unstaged":true,"untracked":false,"conflicted":false},
                {"path":"новый.txt","staged":false,"unstaged":true,"untracked":true,"conflicted":false},
                {"path":"renamed.txt","staged":true,"unstaged":false,"untracked":false,"conflicted":false},
                {"path":"conflicted.txt","staged":false,"unstaged":false,"untracked":false,"conflicted":true},
                {"path":"late.txt","staged":true,"unstaged":false,"untracked":false,"conflicted":false},
                {"path":"all-add-stale.txt","staged":false,"unstaged":true,"untracked":false,"conflicted":false}
            ]})
        }
        ("GET", "/api/git/review/list") => json!({"base":null,"files":[
            {"path":MIXED_PATH,"status":"M","staged":true,"added":9,"removed":2},
            {"path":"новый.txt","status":"?","staged":false,"added":1,"removed":0},
            {"path":"renamed.txt","status":"R","staged":true,"added":0,"removed":0},
            {"path":"conflicted.txt","status":"U","staged":false,"added":0,"removed":0},
            {"path":"late.txt","status":"M","staged":true,"added":3,"removed":0},
            {"path":"all-add-stale.txt","status":"M","staged":false,"added":1,"removed":0}
        ]}),
        ("GET", "/api/git/review/diff") if file=="late.txt" => {
            delayed_diff.notified().await;
            json!({"diff":"+old generation response"})
        },
        ("GET", "/api/git/review/diff") if file==MIXED_PATH && staged==Some("true") => json!({"diff":"+Index fixture"}),
        ("GET", "/api/git/review/diff") if file==MIXED_PATH && staged==Some("false") => json!({"diff":"+Worktree fixture"}),
        ("GET", "/api/git/review/diff") if matches!(file,"новый.txt"|"all-add-stale.txt"|"renamed.txt") =>
            json!({"diff":"diff --git a/new b/new\nnew file mode 100644\n--- /dev/null\n+++ b/new\n+New fixture"}),
        ("GET", "/api/git/file-diff") => json!({"diff":"+Combined fixture"}),
        ("POST", "/api/audio/transcribe") => json!({"ok":true,"transcript":"Диктовка из теста"}),
        ("GET", "/api/learning/graph") => json!({
            "nodes":[
                {"id":"fixture-skill","label":"Навык из теста","kind":"skill","category":"tools","timestamp":1_777_789_000},
                {"id":"fixture-memory","label":"Запись из теста","kind":"memory","category":"memory","timestamp":1_777_789_001}
            ],
            "edges":[{"source":"fixture-skill","target":"fixture-memory"}]
        }),
        ("GET", "/api/learning/node") => {
            json!({"ok":true,"kind":"memory","content":"Тестовая запись"})
        }
        ("GET", "/api/messaging/platforms") => json!({"platforms":[
            {"id":"telegram","name":"Telegram","enabled":true,"configured":true,"state":"connected","env_vars":[
                {"key":"TOKEN","is_password":true,"is_set":true,"prompt":"Bot token"},
                {"key":"CHATS","is_list":true,"prompt":"Allowed chats","value":"1,2"}]},
            {"id":"discord","name":"Discord","state":"not_configured"}
        ]}),
        ("GET", "/api/webhooks") => {
            json!({"enabled":true,"subscriptions":[{"name":"release","enabled":true,"url":"https://example.invalid/release","deliver":"log","events":["push"]}]})
        }
        ("GET", "/api/cron/jobs") => {
            json!([{"id":"job-1","name":"Release notes","enabled":true,"schedule":{"expr":"0 9 * * 1"},"prompt":"Read commits","deliver":"local"}])
        }
        ("GET", "/api/cron/delivery-targets") => json!({"targets":[{"id":"local","name":"Local"}]}),
        ("GET", "/api/cron/blueprints") => {
            json!({"blueprints":[{"key":"brief","title":"Weekly brief","description":"Calendar summary","fields":[{"name":"time","label":"Time","default":"09:00"}]}]})
        }
        _ => json!({"ok":true}),
    }).into_response()
}

fn visible_label(root: &impl IsA<gtk4::Widget>, text: &str) -> bool {
    descendants::<gtk4::Label>(root)
        .iter()
        .any(|l| l.is_mapped() && l.text() == text)
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..100 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(30)).await;
    }
    assert!(condition(), "fixture did not reach expected state");
}

async fn workspace_flows(
    mw: &MainWindow,
    requests: &Requests,
    delayed_git: &tokio::sync::Notify,
    delayed_diff: &tokio::sync::Notify,
    rail: &gtk4::Widget,
    commands: &async_channel::Receiver<crate::state::UiCommand>,
) {
    let win = mw.window();
    let split = descendants::<adw::OverlaySplitView>(win)
        .into_iter()
        .find(|s| s.sidebar().as_ref() == Some(rail))
        .unwrap();
    let left = descendants::<adw::OverlaySplitView>(win)
        .into_iter()
        .find(|s| s != &split)
        .unwrap();
    let strip = descendants::<gtk4::Box>(win)
        .into_iter()
        .find(|b| b.has_css_class("workspace-shortcuts"))
        .unwrap();
    let input = descendants::<gtk4::TextView>(win)
        .into_iter()
        .find(|v| v.is_mapped())
        .unwrap();
    let draft = input.buffer();
    let text = || {
        draft
            .text(&draft.start_iter(), &draft.end_iter(), false)
            .to_string()
    };
    let scoped_request = |url: &str| {
        url.starts_with("/api/fs/list")
            || url.starts_with("/api/fs/git-root")
            || url.starts_with("/api/git/")
    };
    assert!(strip.is_mapped());
    assert!(visible_label(&strip, "project"));
    assert!(visible_label(&strip, "Git"));
    assert!(!visible_label(&strip, "1"));
    draft.set_text("Черновик перед просмотром");
    assert!(
        !requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, u, _)| scoped_request(u)),
        "rendering or typing must not fetch Git or files"
    );

    click(&strip, "Файлы проекта · /home/agent/project");
    wait_for(|| visible_label(rail, "notes")).await;
    assert!(split.shows_sidebar() && !split.is_collapsed());
    assert!(win.visible_dialog().is_none());
    assert!(input.is_mapped() && input.is_editable());
    click(rail, "Открыть");
    wait_for(|| visible_label(rail, "summary.txt")).await;
    click(rail, "На уровень выше");
    wait_for(|| visible_label(rail, "notes")).await;
    settle().await;
    shot(mw, "workspace-wide");
    click(rail, "Назад в инспектор");
    settle().await;
    assert!(split.shows_sidebar());

    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, MIXED_PATH) && visible_label(&strip, "6")).await;
    assert!(visible_label(&strip, "overhaul") && visible_label(rail, "Конфликты"));
    assert!(
        visible_label(rail, "Новые файлы")
            && visible_label(rail, "В индексе")
            && visible_label(rail, "Рабочее дерево")
    );
    assert!(visible_label(rail, "Переименование · новый путь"));
    assert_eq!(text(), "Черновик перед просмотром");
    assert!(win.visible_dialog().is_none());
    shot(mw, "review-wide");
    let search = descendants::<gtk4::SearchEntry>(rail)
        .into_iter()
        .find(|e| e.is_mapped())
        .unwrap();
    search.set_text("план");
    wait_for(|| !visible_label(rail, "renamed.txt") && visible_label(rail, MIXED_PATH)).await;
    search.set_text("");
    wait_for(|| visible_label(rail, "renamed.txt")).await;

    let diff_ready = |expected: &str| {
        win.visible_dialog()
            .is_some_and(|d| diff_text(&d).is_some_and(|t| t.contains(expected)))
    };
    let send_counts = || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, u, _)| u.starts_with("/api/git/review/diff"))
            .count()
    };
    let before = send_counts();
    for (group, file, expected) in [
        ("В индексе", MIXED_PATH, "+Index fixture"),
        ("Рабочее дерево", MIXED_PATH, "+Worktree fixture"),
        ("Новые файлы", "новый.txt", "+New fixture"),
        ("В индексе", "renamed.txt", "+New fixture"),
    ] {
        click(rail, &format!("{group} · {file}"));
        wait_for(|| diff_ready(expected)).await;
        win.visible_dialog().unwrap().close();
        settle().await;
    }
    assert_eq!(send_counts() - before, 4);
    click(rail, "Рабочее дерево · all-add-stale.txt");
    let refused = win.visible_dialog().unwrap();
    wait_for(|| {
        visible_label(
            &refused,
            "Шлюз не подтвердил точный diff. Обновите просмотр.",
        )
    })
    .await;
    assert!(diff_text(&refused).is_none());
    refused.close();
    settle().await;

    // Change the generation mid-flight, then ensure the old payload never
    // replaces the selected view and no retry is sent.
    click(rail, "В индексе · late.txt");
    wait_for(|| {
        requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, u, _)| u.starts_with("/api/git/review/diff") && u.contains("file=late%2Etxt"))
    })
    .await;
    let old_preview = win.visible_dialog().unwrap();
    // Exercise two explicitly selected rows without global input. The first
    // request is already on the wire when the second preview is selected.
    click(rail, &format!("Рабочее дерево · {MIXED_PATH}"));
    wait_for(|| diff_ready("+Worktree fixture")).await;
    delayed_diff.notify_one();
    settle().await;
    assert!(!old_preview.is_mapped() && diff_ready("+Worktree fixture"));
    win.visible_dialog().unwrap().close();
    settle().await;

    let old_calls = requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, u, _)| u.starts_with("/api/git/review/diff") && u.contains("file=late%2Etxt"))
        .count();
    click(rail, "В индексе · late.txt");
    wait_for(|| {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, u, _)| {
                u.starts_with("/api/git/review/diff") && u.contains("file=late%2Etxt")
            })
            .count()
            == old_calls + 1
    })
    .await;
    let active = mw.active_id().unwrap();
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(&active)
        .unwrap()
        .execution_generation += 1;
    delayed_diff.notify_one();
    let stale_view = win.visible_dialog().unwrap();
    wait_for(|| visible_label(&stale_view, "Состояние Git изменилось. Обновите просмотр.")).await;
    assert!(diff_text(&stale_view).is_none());
    stale_view.close();
    settle().await;
    click(rail, "Обновить");
    wait_for(|| visible_label(rail, MIXED_PATH)).await;
    click(rail, &format!("В индексе · {MIXED_PATH}"));
    wait_for(|| diff_ready("+Index fixture")).await;
    let original = mw.active_id().unwrap();
    let st = mw.state();
    st.borrow_mut()
        .live_sessions
        .get_mut(&original)
        .unwrap()
        .info["cwd"] = json!("/home/agent/empty");
    mw.refresh_chat();
    wait_for(|| win.visible_dialog().is_none()).await;
    assert!(!visible_label(&strip, "overhaul"));
    assert_eq!(text(), "Черновик перед просмотром");
    st.borrow_mut()
        .live_sessions
        .get_mut(&original)
        .unwrap()
        .info["cwd"] = json!("/home/agent/project");
    mw.refresh_chat();
    click(rail, "Закрыть");
    wait_for(|| !split.shows_sidebar()).await;

    // A held response provides deterministic loading and invalidation
    // without injecting input or borrowing a real workspace.
    let select = |name: &str, cwd: &str| {
        let mut s = st.borrow_mut();
        s.live_sessions.insert(
            name.into(),
            crate::state::SessionState {
                live_id: name.into(),
                stored_id: name.into(),
                info: json!({"cwd":cwd,"terminal_backend":"local","profile_name":"default"}),
                ..Default::default()
            },
        );
        s.main_session_id = Some(name.into());
        drop(s);
        mw.refresh_chat();
    };
    select("slow-review", "/home/agent/slow");
    assert!(visible_label(&strip, "Git") && !visible_label(&strip, "overhaul"));
    win.set_default_size(410, 640);
    settle().await;
    left.set_show_sidebar(false);
    settle().await;
    assert!(left.is_collapsed() && split.is_collapsed());
    for w in descendants::<gtk4::Button>(&strip) {
        let b = w.compute_bounds(win).unwrap();
        assert!(b.x() >= 0. && b.x() + b.width() <= win.width() as f32 + 1.);
    }
    left.set_show_sidebar(true);
    click(&strip, "Изменения Git");
    wait_for(|| {
        requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, u, _)| u.starts_with("/api/git/status?path=%2Fhome%2Fagent%2Fslow"))
    })
    .await;
    assert!(visible_label(rail, "Проверяю Git…") && !left.shows_sidebar() && split.shows_sidebar());
    settle().await;
    let control = descendants::<gtk4::Button>(rail)
        .into_iter()
        .find(|b| b.is_mapped() && b.tooltip_text().as_deref() == Some("Закрыть панель"))
        .unwrap();
    let bounds = control.compute_bounds(win).unwrap();
    assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= win.width() as f32 + 1.);
    shot(mw, "review-loading-410");
    select("empty-workspace", "/home/agent/empty");
    delayed_git.notify_one();
    assert!(visible_label(&strip, "empty"));
    assert!(!visible_label(&strip, "19"));
    click(&strip, "Файлы проекта · /home/agent/empty");
    wait_for(|| visible_label(rail, "Папка пуста")).await;
    assert!(!visible_label(&strip, "outdated-fixture"));
    settle().await;
    shot(mw, "workspace-empty-410");
    click(rail, "Закрыть панель");
    settle().await;
    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, "Нет Git-репозитория")).await;
    click(rail, "Закрыть панель");
    settle().await;

    select("sequence-review", "/home/agent/root-inflight");
    click(&strip, "Изменения Git");
    wait_for(|| {
        requests.lock().unwrap().iter().any(|(_, u, _)| {
            u.starts_with("/api/fs/git-root?path=%2Fhome%2Fagent%2Froot%2Dinflight")
        })
    })
    .await;
    select("denied-workspace", "/home/agent/denied");
    delayed_git.notify_one();
    click(&strip, "Файлы проекта · /home/agent/denied");
    wait_for(|| visible_label(rail, "Нет доступа к папке.")).await;
    assert!(visible_label(rail, "Не удалось загрузить"));
    settle().await;
    shot(mw, "workspace-error-410");
    click(rail, "Закрыть панель");
    settle().await;
    for folder in [
        "forbidden-git",
        "resource-missing-git",
        "unavailable-git",
        "malformed-git",
    ] {
        select(folder, &format!("/home/agent/{folder}"));
        click(&strip, "Изменения Git");
        wait_for(|| visible_label(rail, "Не удалось загрузить")).await;
        assert!(
            !visible_label(rail, "Общий diff относительно HEAD")
                && !visible_label(rail, "Нет незакоммиченных изменений")
        );
        click(rail, "Закрыть панель");
        settle().await;
    }
    select("track-race", "/home/agent/track-race");
    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, "Новые файлы")).await;
    click(rail, "Новые файлы · racy.txt");
    let raced = win.visible_dialog().expect("untracked preview");
    wait_for(|| visible_label(&raced, "Состояние Git изменилось. Обновите просмотр.")).await;
    assert!(diff_text(&raced).is_none());
    raced.close();
    settle().await;
    click(rail, "Закрыть панель");
    settle().await;
    select("no-diff", "/home/agent/no-diff");
    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, "В индексе")).await;
    click(rail, &format!("В индексе · {MIXED_PATH}"));
    let unavailable = win.visible_dialog().expect("individual exact diff error");
    wait_for(|| {
        visible_label(
            &unavailable,
            "Шлюз не поддерживает точный diff для этой области.",
        )
    })
    .await;
    assert!(diff_text(&unavailable).is_none());
    unavailable.close();
    settle().await;
    click(rail, "Закрыть панель");
    settle().await;

    select("old-git", "/home/agent/old-git");
    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, "Общий diff относительно HEAD")).await;
    assert!(!visible_label(rail, "В индексе"));
    click(
        rail,
        &format!("Общий diff относительно HEAD · {MIXED_PATH}"),
    );
    wait_for(|| diff_ready("+Combined fixture")).await;
    win.visible_dialog().unwrap().close();
    settle().await;
    click(rail, "Закрыть панель");
    settle().await;

    select("clean-git", "/home/agent/clean-git");
    click(&strip, "Изменения Git");
    wait_for(|| visible_label(rail, "Нет незакоммиченных изменений")).await;
    click(rail, "Закрыть панель");
    settle().await;
    select("denied-workspace", "/home/agent/denied");

    let original_api = mw.api().unwrap();
    st.borrow_mut().desktop_api = Some(original_api.for_profile("different"));
    mw.refresh_workspace();
    assert!(
        !strip.is_visible(),
        "explicit wrong profile hides workspace"
    );
    let number_of_workspace_reads = || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, u, _)| scoped_request(u))
            .count()
    };
    let before = number_of_workspace_reads();
    for mode in ["desktop", "classic"] {
        st.borrow_mut().config.appearance.ui_style = mode.into();
        mw.refresh_appearance();
        for route in [Route::Workspace, Route::Git] {
            route.open(mw);
            let d = win
                .visible_dialog()
                .expect("explicitly unavailable, never another profile's workspace");
            settle().await;
            assert!(visible_label(&d, "Рабочая папка недоступна"));
            d.close();
        }
    }
    st.borrow_mut().config.appearance.ui_style = "desktop".into();
    st.borrow_mut().desktop_api = Some(original_api);
    mw.refresh_appearance();
    while commands.try_recv().is_ok() {}
    assert!(mw.request_history("id0"));
    assert!(
        matches!(commands.try_recv().unwrap(),crate::state::UiCommand::ResumeSession{stored_id,..} if stored_id=="id0")
    );
    Route::Workspace.open(mw);
    let dialog = win
        .visible_dialog()
        .expect("workspace navigation waits for selected chat");
    settle().await;
    assert!(visible_label(&dialog, "Рабочая папка недоступна"));
    dialog.close();
    mw.cancel_opening();
    assert_eq!(
        number_of_workspace_reads(),
        before,
        "neither profile mismatch nor pending history may fall back to the old folder"
    );
    select("unknown-workspace", "");
    assert!(
        !strip.is_visible(),
        "unknown workspace does not advertise an action"
    );
    st.borrow_mut().main_session_id = Some(original);
    mw.refresh_chat();
    assert_eq!(text(), "Черновик перед просмотром");
    assert!(
        visible_label(&strip, "Git") && !visible_label(&strip, "overhaul"),
        "a different chat never inherits cached metadata"
    );

    for (language, files, index, working, close) in [
        (
            "en",
            "Workspace files",
            "Index",
            "Working tree",
            "Close pane",
        ),
        (
            "de",
            "Projektdateien",
            "Vorgemerkt",
            "Arbeitsbaum",
            "Bereich schließen",
        ),
        (
            "ru",
            "Файлы проекта",
            "В индексе",
            "Рабочее дерево",
            "Закрыть панель",
        ),
    ] {
        st.borrow_mut().config.language = language.into();
        mw.retranslate();
        let buttons = descendants::<gtk4::Button>(&strip);
        assert!(buttons
            .iter()
            .any(|b| b.tooltip_text().is_some_and(|t| t.starts_with(files))));
        buttons[1].emit_clicked();
        wait_for(|| visible_label(rail, index) && visible_label(rail, working)).await;
        settle().await;
        let action = descendants::<gtk4::Button>(rail)
            .into_iter()
            .find(|b| {
                b.is_mapped()
                    && b.tooltip_text().as_deref() == Some(&format!("{index} · {MIXED_PATH}"))
            })
            .unwrap();
        let bounds = action.compute_bounds(win).unwrap();
        assert!(
            action.is_focusable()
                && bounds.x() >= 0.
                && bounds.x() + bounds.width() <= win.width() as f32 + 1.
        );
        if language == "ru" {
            shot(mw, "review-410");
            action.emit_clicked();
            wait_for(|| diff_ready("+Index fixture")).await;
            win.visible_dialog().unwrap().close();
            settle().await;
        }
        click(rail, close);
        settle().await;
    }

    // Classic layout and its existing workspace dialog stay available.
    st.borrow_mut().config.appearance.ui_style = "classic".into();
    mw.refresh_appearance();
    assert!(!strip.is_visible());
    Route::Workspace.open(mw);
    settle().await;
    let old_style = win.visible_dialog().expect("Classic workspace dialog");
    wait_for(|| visible_label(&old_style, "notes")).await;
    old_style.close();
    settle().await;
    st.borrow_mut().config.appearance.ui_style = "desktop".into();
    mw.refresh_appearance();
    win.set_default_size(1100, 740);
    settle().await;
    left.set_show_sidebar(true);
    draft.set_text("");
    assert!(
        !requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, url, _)| url
                .starts_with("/api/git/status?path=%2Fhome%2Fagent%2Froot%2Dinflight")),
        "a root lookup finishing after the selection changed must not start another read"
    );
    let calls = requests.lock().unwrap();
    let exact_file = crate::desktop_api::enc(MIXED_PATH);
    for staged in [true, false] {
        assert!(calls.iter().any(|(m,url,_)|m=="GET"&&url==&format!("/api/git/review/diff?path=%2Fhome%2Fagent%2Fproject&file={exact_file}&scope=uncommitted&staged={staged}&profile=default")),
           "one URI encoding with explicit side/profile");
    }
    let old = calls
        .iter()
        .filter(|(_, u, _)| u.starts_with("/api/git/file-diff"))
        .collect::<Vec<_>>();
    assert_eq!(old.len(), 1);
    assert!(
        old[0]
            .1
            .starts_with("/api/git/file-diff?path=%2Fhome%2Fagent%2Fold%2Dgit")
            && !old[0].1.contains("staged=")
    );
    drop(calls);
    assert!(requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, url, _)| scoped_request(url))
        .all(|(m, url, _)| m == "GET" && url.contains("profile=default")));
}

const BACK_FOCUS_CHAT: &str = "local-inspector-back-focus-fixture";

fn button_with_tip(root: &impl IsA<gtk4::Widget>, tip: &str) -> Option<gtk4::Button> {
    descendants::<gtk4::Button>(root)
        .into_iter()
        .find(|b| b.is_mapped() && b.tooltip_text().as_deref() == Some(tip))
}

async fn open_local_workspace_pane(
    mw: &MainWindow,
    route: Route,
) -> (adw::ToastOverlay, gtk4::Button) {
    // Mount the same Desktop pane as the real open path, without loading
    // Files or Git: this test is for Back, not for the gateway.
    let page = Page::workspace(mw, mw.workspace_scope().unwrap(), route);
    let pane = page.overlay.upgrade().unwrap();
    let back = mw.lang().t(
        "Назад в инспектор",
        "Back to inspector",
        "Zurück zum Inspektor",
    );
    wait_for(|| button_with_tip(&pane, back).is_some()).await;
    let back = button_with_tip(&pane, back).unwrap();
    (pane, back)
}

async fn exercise_inspector_back(mw: &MainWindow, language: &str, width: i32) {
    mw.state().borrow_mut().config.language = language.into();
    mw.window().set_default_size(width, 710);
    mw.retranslate();
    let editor = || {
        descendants::<gtk4::TextView>(mw.window())
            .into_iter()
            .find(|t| t.is_mapped() && t.is_editable())
    };
    wait_for(|| (mw.window().width() - width).abs() <= 8 && editor().is_some()).await;
    let input = editor().unwrap();
    let draft = input.buffer();
    let draft_text = "Keep this local workspace draft";
    draft.set_text(draft_text);
    let rail = descendants::<gtk4::Box>(mw.window())
        .into_iter()
        .find(|b| b.has_css_class("inspector"))
        .unwrap();
    let focused = |button: &gtk4::Button| {
        gtk4::prelude::RootExt::focus(mw.window()).as_ref() == Some(button.upcast_ref())
    };

    let mut retired: Option<(adw::ToastOverlay, gtk4::Button)> = None;
    for route in [Route::Git, Route::Workspace, Route::Git, Route::Workspace] {
        let (pane, back) = open_local_workspace_pane(mw, route).await;
        assert!(back.grab_focus());
        assert!(focused(&back));
        if let Some((old_pane, old_back)) = retired.take() {
            assert!(old_pane.parent().is_none());
            old_back.emit_clicked();
            assert!(
                pane.is_mapped() && focused(&back),
                "a retired pane cannot change focus"
            );
        }
        draft.select_range(&draft.iter_at_offset(7), &draft.iter_at_offset(2));
        let marks = || {
            (
                draft.cursor_position(),
                draft
                    .selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
            )
        };
        let before = marks();
        assert_eq!(before, (7, Some((2, 7))));
        let target = route.label(mw.lang());
        back.emit_clicked();
        wait_for(|| button_with_tip(&rail, target).is_some_and(|b| focused(&b))).await;
        let action = button_with_tip(&rail, target).unwrap();
        assert!(action.is_sensitive() && focused(&action) && !pane.is_mapped());
        assert_eq!(marks(), before);
        retired = Some((pane, back));
    }

    // A Git target which is unavailable must not silently focus Files.
    let close_tip = mw.lang().t("Закрыть", "Close", "Schließen");
    let file_tip = Route::Workspace.label(mw.lang());
    let git_tip = Route::Git.label(mw.lang());
    for hidden in [false, true] {
        let git = button_with_tip(&rail, git_tip).unwrap();
        let (pane, back) = open_local_workspace_pane(mw, Route::Git).await;
        if hidden {
            git.set_visible(false);
        } else {
            // Keep the synthetic pane alive for Back but retire its Git
            // capability so Overview recalculates the button as disabled.
            mw.state()
                .borrow_mut()
                .live_sessions
                .get_mut(BACK_FOCUS_CHAT)
                .unwrap()
                .info["terminal_backend"] = json!("ssh");
        }
        assert!(back.grab_focus());
        back.emit_clicked();
        wait_for(|| button_with_tip(&rail, close_tip).is_some_and(|b| focused(&b))).await;
        assert!(!pane.is_mapped());
        assert!(button_with_tip(&rail, file_tip).unwrap().is_sensitive());
        if hidden {
            assert!(button_with_tip(&rail, git_tip).is_none());
            git.set_visible(true);
        } else {
            assert!(!git.is_sensitive());
            mw.state()
                .borrow_mut()
                .live_sessions
                .get_mut(BACK_FOCUS_CHAT)
                .unwrap()
                .info["terminal_backend"] = json!("local");
        }
    }
    assert_eq!(
        draft
            .text(&draft.start_iter(), &draft.end_iter(), false)
            .as_str(),
        draft_text
    );
    assert_eq!(draft.cursor_position(), 7);
    click(&rail, close_tip);
    settle().await;
    eprintln!("{language} {width}px: Git→Git, Files→Files, stale Back inert, unavailable→Close");
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn inspector_back_focus_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.inspector-back-focus")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let api_url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut requests) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let mut st = AppState::new(cfg);
    st.connection = ConnectionStatus::Connected;
    st.desktop_api = {
        let _runtime = rt.enter();
        Some(
            Api::new(
                &api_url,
                false,
                Some("private-fixture".into()),
                "default",
                rpc,
            )
            .unwrap(),
        )
    };
    st.main_session_id = Some(BACK_FOCUS_CHAT.into());
    st.live_sessions.insert(
        BACK_FOCUS_CHAT.into(),
        SessionState {
            live_id: BACK_FOCUS_CHAT.into(),
            stored_id: BACK_FOCUS_CHAT.into(),
            info: json!({"cwd":"/home/fixture/project","terminal_backend":"local"}),
            ..Default::default()
        },
    );
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(st)), tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        exercise_inspector_back(&mw, "ru", 410).await;
        exercise_inspector_back(&mw, "en", 1100).await;
        exercise_inspector_back(&mw, "de", 410).await;
    });
    assert!(commands.try_recv().is_err() && requests.try_recv().is_err());
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn desktop_workflows() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.workflows")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let requests: Requests = Default::default();
    let delayed_git = Arc::new(tokio::sync::Notify::new());
    let delayed_diff = Arc::new(tokio::sync::Notify::new());
    let api=rt.block_on(async{
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr=listener.local_addr().unwrap();
        let requests=requests.clone();
        let rpc_calls=requests.clone();
        let delayed_git=delayed_git.clone();
        let delayed_diff=delayed_diff.clone();
        let server=axum::Router::new().fallback(move |req|mock(req,requests.clone(),delayed_git.clone(),delayed_diff.clone()));
        tokio::spawn(async move{axum::serve(listener,server).await.unwrap()});
        let (tx,mut rx)=tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(32);
        tokio::spawn(async move{while let Some(call)=rx.recv().await{
            rpc_calls.lock().unwrap().push(("RPC".to_string(),call.method.to_string(),call.params.clone()));
            let value=match call.method {
                "session.mutate" if call.params["operation"]=="branch" => json!({"branched_session_id":"verified-child"}),
                "session.foreign.list"=>json!({"host":"fixture","sessions":[{"id":"sample","source":"codex","label":"Codex","title":"Проверка релиза","turn_count":2,"cwd":"~/Caduceus","excerpt":"Что проверить перед релизом?","mtime":1797624210.0}]}),
                "session.foreign.preview"=>json!({"truncated":false,"total":2,"messages":[{"role":"user","content":"Что проверить перед релизом?"},{"role":"assistant","content":"Проверь **обе темы** и переключение чатов."}]}),
                "subagent.list"=>json!({"subagents":[{"subagent_id":"child","goal":"Run tests","model":"Hermes 4","accepting_steer":true}]}),
                "subagent.steer"=>json!({"status":"queued"}),
                "subagent.tail"=>json!({"available":true,"text":"fixture output"}),
                "process.list"=>json!({"processes":[{"session_id":"job","command":"cargo test","status":"running","output_tail":"test 1 ok"}]}),
                "inbox.list"=>json!({"items":[{"job_name":"Weekly brief","session_id":"fixture","preview":"Inbox test","unread":true}]}),
                "plugins.manage" if call.params["action"] == "list" => json!({"plugins":[
                    {"key":"example","name":"Example","source":"user","status":"enabled","version":"1.0"}
                ]}),
                _=>json!({"ok":true}),
            };
            let _=call.reply.send(Ok(value));
        }});
        Api::new(&format!("ws://{addr}/api/ws"),false,Some("fixture".into()),"default",tx).unwrap()
    });
    let config = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&config.appearance);
    let mut st = AppState::new(config);
    st.connection = ConnectionStatus::Connected;
    st.desktop_api = Some(api);
    st.current_model = "Hermes 4".into();
    st.connection_note = "Hermes gateway".into();
    st.main_session_id = Some("draft".into());
    st.live_sessions.insert(
        "draft".into(),
        SessionState {
            live_id: "draft".into(),
            stored_id: "draft".into(),
            info: json!({"cwd":"/home/agent/project","terminal_backend":"local","model":"Hermes 4"}),
            ..Default::default()
        },
    );
    for (i, title) in [
        "План на следующую неделю",
        "Дизайн приложения",
        "Результаты тестирования",
        "Ревью изменений",
        "Документация для команды",
    ]
    .iter()
    .enumerate()
    {
        st.sessions.push(SessionSummary {
            stored_id: format!("id{i}"),
            title: title.to_string(),
            preview: "Заметки к проекту".into(),
            started_at: 1_777_789_000.,
            message_count: 8,
            ..Default::default()
        });
    }
    let st = Rc::new(RefCell::new(st));
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, st.clone(), tx.clone());
    mw.present();
    mw.retranslate();
    glib::MainContext::default().block_on(async {
        settle().await;
        shot(&mw, "desktop");
        let theme = adw::StyleManager::default();
        theme.set_color_scheme(adw::ColorScheme::ForceDark);
        settle().await;
        shot(&mw, "desktop-dark");
        mw.window().set_default_size(550, 630);
        settle().await;
        shot(&mw, "desktop-narrow");
        let splits = descendants::<adw::OverlaySplitView>(mw.window());
        assert_eq!(splits.iter().filter(|s| s.is_collapsed()).count(), 2);
        mw.window().set_default_size(1100, 740);
        theme.set_color_scheme(adw::ColorScheme::ForceLight);
        settle().await;
        mw.exercise_composer(&commands, |name|shot(&mw,name)).await;
        mw.exercise_sidebar_filter().await;
        {
            use crate::state::{UiCommand, BackendEvent};
            let sp=crate::ui::spotlight::SpotlightWindow::new(&app,st.clone(),tx.clone());
            let overlay=crate::ui::overlay::PointerOverlay::new(&app,st.clone());
            let event=|ev| crate::ui::handle_backend_event(ev,&st,&mw,&sp,&overlay,&tx);
            mw.exercise_history_opening(&commands, &event, |name|shot(&mw,name)).await;
            mw.exercise_tool_inspection(&commands, &event, |name|shot(&mw,name)).await;
            mw.exercise_tool_status(&commands, &event, |name|shot(&mw,name)).await;
            mw.exercise_tool_steps(&commands, &event, |name|shot(&mw,name)).await;
            mw.exercise_saved_history(&commands, &event, |name|shot(&mw,name)).await;
            mw.exercise_model_picker(&commands, &event).await;
            mw.exercise_first_submit(&commands, &event, |name|shot(&mw,name)).await;
            let before_find = requests.lock().unwrap().len();
            mw.exercise_chat_find(&commands).await;
            assert_eq!(requests.lock().unwrap().len(), before_find);
            mw.exercise_latest_scroll(&commands, &event).await;
            assert_eq!(requests.lock().unwrap().len(), before_find);
            mw.exercise_reuse_draft(&commands, &event).await;
            assert_eq!(requests.lock().unwrap().len(), before_find);
            mw.exercise_keyboard_help(&commands).await;
            assert_eq!(requests.lock().unwrap().len(), before_find);
            mw.exercise_quick_switch(&commands, &event).await;
            assert_eq!(requests.lock().unwrap().len(), before_find);
            // Real gateway events, both shell styles, no keyboard or pointer injection.
            let payload = json!({"display_kind":"process_complete","display_text":"Fixture process exited","turn_id":"test-turn",
                "text":format!("[IMPORTANT: Background process proc_001122334455 completed normally (exit code 0).\nCommand: fixture\nOutput:\n<a href='invalid'>literal</a>]\n\n{}",crate::transcript::FOOTER)});
            let deliver = |id: &str| {
                let frame = crate::protocol::parse_frame_value(json!({"method":"event","params":{"session_id":id,"type":"message.start","payload":payload}}));
                let crate::protocol::IncomingFrame::Event(crate::protocol::GatewayEvent::MessageStart{session_id,turn,notice})=frame else{panic!("missing start")};
                event(BackendEvent::MessageStart{session_id,turn,notice});
            };
            while commands.try_recv().is_ok() {}
            deliver("unrelated");
            assert!(st.borrow().live_sessions["draft"].messages.is_empty());
            deliver("draft"); deliver("draft");
            for style in ["classic","desktop"] {
                st.borrow_mut().config.appearance.ui_style=style.to_owned();
                mw.refresh_chat();
                let cards:Vec<gtk4::Box>=descendants(mw.window()).into_iter().filter(|w:&gtk4::Box|w.has_css_class("gateway-notice")).collect();
                assert_eq!(cards.len(),1);
                assert!(!cards[0].has_css_class("user-bubble"));
                let details=descendants::<gtk4::Expander>(&cards[0]).pop().unwrap();
                assert!(!details.is_expanded()); details.set_expanded(true);
                let body=details.child().unwrap().downcast::<gtk4::Label>().unwrap();
                assert!(!body.uses_markup());
                assert!(body.text().contains("<a href=")); assert!(!body.text().contains(crate::transcript::FOOTER));
            }
            assert!(commands.try_recv().is_err());
            {
                let mut s=st.borrow_mut(); let sess=s.live_sessions.get_mut("draft").unwrap();
                sess.messages.clear(); sess.is_generating=false; sess.agent_status=Default::default();
                sess.turn_started_at=None;
            }
            mw.refresh_chat();
            let history=crate::protocol::parse_transcript_messages(&json!({"messages":[
                {"row_id":71,"role":"user","content":"original question"},
                {"row_id":73,"role":"user","display_kind":"process_complete","content":"internal details"},
                {"id":"not-a-row","role":"assistant","content":"unsaved answer"}]}));
            st.borrow_mut().live_sessions.get_mut("draft").unwrap().messages=history;
            mw.refresh_chat();
            let copy_label="Копировать сообщение";
            let branch_label="Создать ветку до этого сообщения включительно";
            let buttons=descendants::<gtk4::Button>(mw.window());
            let copies:Vec<_>=buttons.iter().filter(|b|b.tooltip_text().as_deref()==Some(copy_label)).collect();
            assert_eq!(copies.len(),2); copies[0].emit_clicked();
            assert_eq!(mw.window().clipboard().read_text_future().await.unwrap().as_deref(),Some("original question"));
            let forks:Vec<_>=buttons.iter().filter(|b|b.tooltip_text().as_deref()==Some(branch_label)).collect();
            assert_eq!(forks.len(),1);
            // Even a detached button remains pinned to its original owner.
            st.borrow_mut().main_session_id=Some("other".into()); forks[0].emit_clicked();
            assert!(!requests.lock().unwrap().iter().any(|(_,op,_)|op=="session.mutate"));
            st.borrow_mut().main_session_id=Some("draft".into());
            forks[0].emit_clicked(); forks[0].emit_clicked();
            settle().await;
            let calls=requests.lock().unwrap().iter().filter(|(_,op,_)|op=="session.mutate").map(|(_,_,p)|p.clone()).collect::<Vec<_>>();
            assert_eq!(calls.len(),1); assert_eq!(calls[0]["session_id"],"draft");
            assert_eq!(calls[0]["payload"],json!({"through_message_id":71}));
            assert_eq!(calls[0]["expected_generation"],2); assert_eq!(calls[0]["expected_revision"],4);
            let mut opened=false;
            while let Ok(cmd)=commands.try_recv() {
                match cmd {
                    UiCommand::ResumeSession{stored_id,..} => {assert_eq!(stored_id,"verified-child");opened=true;},
                    UiCommand::SubmitPrompt{..}|UiCommand::SteerSession{..} => panic!("a branch must never submit a prompt"),
                    _ => {}
                }
            }
            assert!(opened); assert_eq!(st.borrow().live_sessions["draft"].messages.len(),3);
            // No mutation is available during a running turn.
            st.borrow_mut().live_sessions.get_mut("draft").unwrap().is_generating=true; mw.refresh_chat();
            assert!(!descendants::<gtk4::Button>(mw.window()).into_iter().find(|b|b.tooltip_text().as_deref()==Some(branch_label)).unwrap().is_sensitive());
            { let mut s=st.borrow_mut(); let sess=s.live_sessions.get_mut("draft").unwrap(); sess.is_generating=false; sess.messages.clear(); }
            mw.refresh_chat();
            let restored=json!({"execution_generation":9,"prompts":[
                {"kind":"approval","prompt_id":"a","command":"cargo test --offline","description":"Проверить изменения","choices":["once","deny","session"]},
                {"kind":"clarify","prompt_id":"b","question":"Какие темы проверить?","choices":["Светлая","Тёмная"],"multi_select":true}
            ]});
            event(BackendEvent::SessionInfo{session_id:"draft".into(),data:restored});
            settle().await;
            shot(&mw,"questions");
            while commands.try_recv().is_ok(){}
            click(mw.window(),"Один раз");
            let UiCommand::Respond(answer)=commands.try_recv().unwrap()else{panic!()};
            assert_eq!(answer.params,json!({"session_id":"draft","execution_generation":9,"prompt_id":"a","choice":"once"}));
            event(BackendEvent::AnswerResult{key:answer.key,error:None});
            settle().await;
            let fields:Vec<gtk4::CheckButton>=descendants(mw.window());
            for c in fields {
                if c.child().and_downcast::<gtk4::Label>().is_some_and(|x|matches!(x.text().as_str(),"Светлая"|"Тёмная")){ c.set_active(true) }
            }
            click(mw.window(),"Ответить");
            let UiCommand::Respond(answer)=commands.try_recv().unwrap()else{panic!()};
            assert_eq!(answer.params["answer"],json!(["Светлая","Тёмная"]).to_string());
            event(BackendEvent::AnswerResult{key:answer.key.clone(),error:Some("Повторите попытку".into())});
            settle().await;
            click(mw.window(),"Ответить");
            let UiCommand::Respond(retry)=commands.try_recv().unwrap()else{panic!()};
            assert_eq!(retry.params,answer.params);
            event(BackendEvent::RequestCancelled{session_id:"draft".into(),generation:Some(9),request_id:"b".into()});
            assert!(st.borrow().live_sessions["draft"].prompts.is_empty());
        }
        click(mw.window(), Route::Artifacts.label(mw.lang()));
        settle().await;
        assert!(mw.window().visible_dialog().is_none(), "Desktop route replaces the chat area");
        assert!(descendants::<gtk4::Button>(mw.window()).iter().any(|b| b.tooltip_text().as_deref()==Some(Route::Artifacts.label(mw.lang())) && b.has_css_class("current-destination")));
        shot(&mw, "artifacts");
        click(mw.window(), "Предпросмотр");
        settle().await;
        let artifact = mw.window().visible_dialog().expect("Artifact preview");
        let preview: Vec<gtk4::TextView> = descendants(&artifact);
        assert!(preview[0].is_mapped() && preview[0].height() >= 180);
        let b = preview[0].buffer();
        assert_eq!(b.text(&b.start_iter(), &b.end_iter(), false), "fixture,42\n");
        assert!(requests.lock().unwrap().iter().any(|(m, u, _)| m == "GET"
            && u == "/api/fs/read-text?path=%2Fworkspace%2FQ1%20report%2Ecsv&session_id=artifact%2Dchat&profile=default"));
        shot(&mw, "artifact-preview");
        click(&artifact, "Открыть исходный чат");
        settle().await;
        assert!(mw.window().visible_dialog().is_none());
        let mut source = false;
        while let Ok(command) = commands.try_recv() {
            if let crate::state::UiCommand::ResumeSession { stored_id, .. } = command {
                source |= stored_id == "artifact-chat";
            }
        }
        assert!(source);
        assert!(descendants::<gtk4::TextView>(mw.window()).iter().any(|w| w.is_mapped()));
        click(mw.window(), Route::Capabilities.label(mw.lang()));
        settle().await;
        shot(&mw, "capabilities");
        click(mw.window(), "Открыть навык");
        settle().await;
        let skill = mw.window().visible_dialog().expect("Skill details");
        descendants::<gtk4::TextView>(&skill)[0].buffer().set_text("# Fixture skill edited\n");
        click(&skill, "Сохранить");
        settle().await;
        assert!(requests.lock().unwrap().iter().any(|(m, u, v)| m == "PUT"
            && u == "/api/skills/content?profile=default"
            && v == &json!({"name":"release-note","content":"# Fixture skill edited\n"})));
        assert!(mw.window().visible_dialog().is_none());
        let tabs = descendants::<gtk4::DropDown>(mw.window()).into_iter()
            .find(|tab| tab.tooltip_text().as_deref() == Some("Раздел")).unwrap();
        tabs.set_selected(1);
        settle().await;
        click(mw.window(), "Настройка инструментов");
        settle().await;
        let settings = mw.window().visible_dialog().expect("Toolset settings");
        assert!(descendants::<gtk4::Label>(&settings).iter().any(|l| l.text() == "read_file"));
        settings.close();
        settle().await;
        tabs.set_selected(2);
        settle().await;
        click(mw.window(), "Открыть подключение");
        settle().await;
        let connector = mw.window().visible_dialog().expect("Connector");
        click(&connector, "Проверить подключение");
        settle().await;
        let result = mw.window().visible_dialog().expect("MCP probe results");
        assert!(descendants::<gtk4::Label>(&result).iter().any(|l| l.text() == "list_reports"));
        result.close();
        settle().await;
        connector.close();
        settle().await;
        tabs.set_selected(3);
        settle().await;
        click(mw.window(), "Отключить");
        settle().await;
        assert!(requests.lock().unwrap().contains(&(
            "RPC".into(), "plugins.manage".into(),
            json!({"action":"toggle","key":"example","enable":false,"profile":"default"})
        )));
        click(mw.window(), "Назад в чат");
        settle().await;
        assert!(descendants::<gtk4::TextView>(mw.window()).iter().any(|w| w.is_mapped()));
        click(mw.window(), Route::Starmap.label(mw.lang()));
        settle().await;
        shot(&mw, "starmap");
        click(mw.window(), "Открыть узел");
        settle().await;
        let node = mw.window().visible_dialog().expect("Memory node");
        let text = descendants::<gtk4::TextView>(&node)[0].buffer();
        assert_eq!(text.text(&text.start_iter(), &text.end_iter(), false), "Тестовая запись");
        node.close();
        settle().await;
        click(mw.window(), "Назад в чат");
        settle().await;
        let split = descendants::<adw::OverlaySplitView>(mw.window()).into_iter()
            .find(|s| s.sidebar().is_some_and(|side| side.has_css_class("inspector")))
            .expect("Right inspector split");
        assert!(!split.shows_sidebar(), "resize must not open the inspector");
        click(mw.window(), "Инспектор");
        settle().await;
        let rail = split.sidebar().unwrap();
        assert!(split.shows_sidebar() && rail.is_mapped() && rail.width() >= 180);
        shot(&mw, "inspector");
        workspace_flows(&mw,&requests,&delayed_git,&delayed_diff,&rail,&commands).await;
        click(mw.window(), "Инспектор");
        settle().await;
        click(mw.window(), Route::Voice.label(mw.lang()));
        settle().await;
        let voice = mw.window().visible_dialog().expect("Voice page");
        super::voice::fixture_recording();
        click(&voice, "Запись");
        click(&voice, "Расшифровать");
        settle().await;
        let transcript = mw.window().visible_dialog().expect("Voice transcript");
        click(&transcript, "Вставить в черновик");
        settle().await;
        let input = descendants::<gtk4::TextView>(mw.window()).into_iter()
            .find(|v| v.is_mapped()).expect("Composer remains available");
        let text = input.buffer();
        assert_eq!(text.text(&text.start_iter(), &text.end_iter(), false), "Диктовка из теста");
        assert!(requests.lock().unwrap().iter().any(|(m, u, v)| m == "POST"
            && u == "/api/audio/transcribe?profile=default"
            && v["mime_type"] == "audio/wav"
            && v["data_url"].as_str().is_some_and(|s| s.starts_with("data:audio/wav;base64,UklGR"))));
        while let Ok(command) = commands.try_recv() {
            assert!(!matches!(command, crate::state::UiCommand::SubmitPrompt { .. }));
        }
        text.set_text("");
        let html = format!("```html\n<!doctype html><title>Карточка релиза</title><body>{}</body>\n```", "summary ".repeat(24));
        st.borrow_mut().live_sessions.get_mut("draft").unwrap().messages.push(crate::state::ChatMessage {
            id: "artifact-fixture".into(), role: crate::state::MessageRole::Assistant, text: html,
            thinking: String::new(), thinking_duration_s: None, tools: vec![], attachments: vec![], is_streaming: false, timestamp: None,
        });
        mw.refresh_chat();
        settle().await;
        click(mw.window(), "Артефакты чата");
        settle().await;
        let generated = gtk4::Window::list_toplevels().into_iter()
            .filter_map(|w| w.downcast::<gtk4::Window>().ok())
            .find(|w| w.title().as_deref() == Some("Артефакты чата") && w.is_mapped()).expect("Generated artifacts window");
        let preview = descendants::<gtk4::TextView>(&generated)[0].buffer();
        assert!(preview.text(&preview.start_iter(), &preview.end_iter(), false).contains("<title>Карточка релиза</title>"));
        photograph(&generated, "generated-artifact");
        generated.close();
        st.borrow_mut().live_sessions.get_mut("draft").unwrap().messages.clear();
        mw.refresh_chat();
        settle().await;
        click(mw.window(), "Инспектор");
        settle().await;
        Route::Import.open(&mw);
        settle().await;
        click(&mw.window().visible_dialog().unwrap(),"Предпросмотр");
        settle().await;
        shot(&mw,"import");
        click(&mw.window().visible_dialog().unwrap(),"В новый чат");
        settle().await;
        let imported=requests.lock().unwrap().iter().find(|r|r.1.starts_with("/api/sessions/import")).unwrap().2.clone();
        let row=&imported["sessions"][0];
        assert_eq!(row["messages"].as_array().unwrap().len(),2);
        assert!(row["cwd"].is_null() && row["source"]=="gui");
        let mut opened=false;
        while let Ok(command)=commands.try_recv(){
            if let crate::state::UiCommand::ResumeSession{stored_id,..}=command{
                opened|=row["id"]==stored_id;
            }
        }
        assert!(opened && mw.window().visible_dialog().is_none());
        Route::Cron.open(&mw);
        settle().await;
        shot(&mw, "cron");
        let jobs = mw.window().visible_dialog().unwrap();
        click(&jobs, "Изменить");
        settle().await;
        shot(&mw, "cron-edit");
        let edit = mw.window().visible_dialog().unwrap();
        let inputs: Vec<gtk4::Entry> = descendants(&edit);
        let name = inputs.iter().find(|e| e.text() == "Release notes").unwrap();
        name.set_text("Sprints");
        click(&edit, "Сохранить");
        settle().await;
        assert!(requests.lock().unwrap().contains(&(
            "PUT".into(),
            "/api/cron/jobs/job%2D1?profile=default".into(),
            json!({"updates":{"name":"Sprints"}})
        )));
        click(&jobs, "Приостановить");
        settle().await;
        assert!(requests
            .lock()
            .unwrap()
            .iter()
            .any(|(m, u, _)| m == "POST" && u.ends_with("/pause?profile=default")));
        click(&jobs, "Шаблоны");
        settle().await;
        click(&mw.window().visible_dialog().unwrap(), "Настроить");
        settle().await;
        click(&mw.window().visible_dialog().unwrap(), "Создать");
        settle().await;
        assert!(requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, u, v)| u.contains("/instantiate?")
                && v == &json!({"blueprint":"brief","values":{"time":"09:00"}})));
        jobs.close();
        settle().await;
        Route::Inbox.open(&mw);
        settle().await;
        let inbox = mw.window().visible_dialog().unwrap();
        click(&inbox, "Отметить прочитанным");
        settle().await;
        inbox.close();
        settle().await;
        Route::Messaging.open(&mw);
        settle().await;
        let messaging = mw.window().visible_dialog().unwrap();
        shot(&mw, "messaging");
        click(&messaging, "Настроить");
        settle().await;
        let editor = mw.window().visible_dialog().unwrap();
        let inputs: Vec<gtk4::Entry> = descendants(&editor);
        inputs
            .iter()
            .find(|e| e.text() == "1,2")
            .unwrap()
            .set_text("2,3");
        click(&editor, "Сохранить");
        settle().await;
        assert!(requests.lock().unwrap().iter().any(|(m, u, v)| m == "PUT"
            && u.starts_with("/api/messaging/platforms/telegram?")
            && v == &json!({"env":{"CHATS":"2,3"},"clear_env":[]})));
        click(&messaging, "Вебхуки");
        settle().await;
        let hooks = mw.window().visible_dialog().unwrap();
        click(&hooks, "Отключить");
        settle().await;
        assert!(requests.lock().unwrap().iter().any(|(m, u, v)| m == "PUT"
            && u.starts_with("/api/webhooks/release/enabled?")
            && v == &json!({"enabled":false})));
        hooks.close();
        settle().await;
        messaging.close();
        settle().await;
        Route::Agents.open(&mw);
        settle().await;
        let agents = mw.window().visible_dialog().unwrap();
        shot(&mw, "agents");
        click(&agents, "Уточнить задачу");
        settle().await;
        let steer = mw.window().visible_dialog().unwrap();
        let inputs: Vec<gtk4::TextView> = descendants(&steer);
        inputs[0].buffer().set_text("Run GTK tests");
        click(&steer, "Отправить");
        settle().await;
        assert!(requests.lock().unwrap().contains(&(
            "RPC".into(),
            "subagent.steer".into(),
            json!({"session_id":"draft","subagent_id":"child","text":"Run GTK tests"})
        )));
        click(&agents, "Показать вывод");
        settle().await;
        let output = mw.window().visible_dialog().unwrap();
        assert!(descendants::<gtk4::Label>(&output)
            .iter()
            .any(|b| b.text() == "test 1 ok"));
        output.close();
        settle().await;
        agents.close();
        settle().await;
        st.borrow_mut().config.appearance.ui_style = "classic".into();
        mw.retranslate();
        settle().await;
        shot(&mw, "classic");
        crate::ui::spotlight::SpotlightWindow::exercise(&app, photograph).await;
        mw.window().close();
    });
}

fn marketing_chart() -> String {
    use base64::Engine as _;
    use image::{ImageFormat, Rgba, RgbaImage};
    let (w, h) = (760u32, 420u32);
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            img.put_pixel(
                x,
                y,
                Rgba([
                    (18. + 14. * t) as u8,
                    (24. + 18. * t) as u8,
                    (44. + 30. * t) as u8,
                    255,
                ]),
            );
        }
    }
    for (i, value) in [0.32f32, 0.55, 0.44, 0.72, 0.61, 0.84, 0.93]
        .iter()
        .enumerate()
    {
        let bw = 62;
        let x = 56 + i as u32 * 96;
        let bh = (*value * 300.) as u32;
        for y in (h - 60 - bh)..(h - 60) {
            for xx in x..(x + bw) {
                let alpha = 0.55 + 0.45 * (y as f32 / h as f32);
                img.put_pixel(xx, y, Rgba([255, (120. + 80. * alpha) as u8, 40, 255]));
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    )
}

#[test]
#[ignore = "marketing snapshots; runs on a private Wayland display"]
fn marketing_shots() {
    use crate::state::{
        ChatMessage, ContextUsage, MessageRole, ToolCallItem, ToolRunScope, ToolStatus,
    };

    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.marketing")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();

    let mut config = Config {
        onboarding_completed: true,
        language: "en".into(),
        ..Default::default()
    };
    config.appearance.ui_style = "hermes".into();
    config.appearance.animations_enabled = false;
    crate::load_css(&config.appearance);

    let mut st = AppState::new(config);
    st.connection = ConnectionStatus::Connected;
    st.connection_note = "Hermes gateway".into();
    st.current_model = "Hermes 4".into();
    st.current_provider = "Nous Research".into();
    for (i, (title, preview)) in [
        (
            "Launch the Caduceus beta",
            "Release checklist and open questions",
        ),
        (
            "Polish the Spotlight launcher",
            "Seven designs, one shortcut",
        ),
        ("Review gateway latency", "p95 down to 180 ms"),
        ("Draft the 1.0 announcement", "Short, concrete, no hype"),
        ("Fix CI on Arch Linux", "makepkg LTO and the ring linker"),
        ("Summarize user feedback", "What people ask for first"),
    ]
    .iter()
    .enumerate()
    {
        st.sessions.push(SessionSummary {
            stored_id: format!("demo-{i}"),
            title: (*title).into(),
            preview: (*preview).into(),
            started_at: 1_797_700_000. - i as f64 * 3600.,
            message_count: 8 + i,
            source: "gui".into(),
            cwd: "~/Caduceus".into(),
            ..Default::default()
        });
    }

    let chart = marketing_chart();
    let user = ChatMessage::plain(
        "m1".into(),
        MessageRole::User,
        "We’re nearly at 1.0. What should ship in the beta?".into(),
    );
    let mut assistant = ChatMessage::plain(
        "m2".into(),
        MessageRole::Assistant,
        format!(
            "Here’s the short list I’d ship.\n\n\
             - **Native GTK4 shell** with the Hermes workspace and command palette\n\
             - **Spotlight** with seven designs and screenshot handoff\n\
             - **Panel colors** and instant language switching\n\
             - **In-chat images**, approvals, and background jobs\n\n\
             All 163 tests pass, and the gateway is healthy.\n\n\
             ![Release throughput]({chart})"
        ),
    );
    assistant.tools.push(ToolCallItem {
        tool_id: "tool-1".into(),
        run_scope: ToolRunScope::Live,
        name: "bash".into(),
        args_text: "{\n  \"command\": \"cargo test --release\"\n}".into(),
        result_text: Some("test result: ok. 163 passed; 0 failed".into()),
        status: ToolStatus::Done,
        duration_s: Some(42.3),
    });

    st.live_sessions.insert(
        "spot".into(),
        SessionState {
            live_id: "spot".into(),
            stored_id: "spot".into(),
            title: "Spotlight brief".into(),
            messages: vec![
                ChatMessage::plain(
                    "s1".into(),
                    MessageRole::User,
                    "Summarize Caduceus 1.0 in one line.".into(),
                ),
                ChatMessage::plain(
                    "s2".into(),
                    MessageRole::Assistant,
                    "A native GTK4 desktop for Hermes Agent — fast, quiet, and yours. Now in beta."
                        .into(),
                ),
            ],
            ..Default::default()
        },
    );
    st.main_session_id = Some("demo".into());
    st.live_sessions.insert(
        "demo".into(),
        SessionState {
            live_id: "demo".into(),
            stored_id: "demo".into(),
            title: "Launch the Caduceus beta".into(),
            info: serde_json::json!({
                "cwd": "~/Caduceus",
                "model": "Hermes 4",
                "terminal_backend": "local"
            }),
            messages: vec![user, assistant],
            context_usage: ContextUsage {
                used_tokens: 41_200,
                max_tokens: 100_000,
                percent: 41,
            },
            last_turn_duration_s: Some(4.2),
            ..Default::default()
        },
    );

    let st = Rc::new(RefCell::new(st));
    let (tx, _commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, st.clone(), tx.clone());
    mw.window().set_default_size(1280, 820);
    mw.present();

    glib::MainContext::default().block_on(async {
        settle().await;
        mw.refresh_connection();
        mw.refresh_appearance();
        mw.refresh_sessions();
        mw.refresh_chat();
        mw.refresh_status_only();
        mw.refresh_usage();
        settle().await;
        shot(&mw, "marketing-chat-light");

        let theme = adw::StyleManager::default();
        theme.set_color_scheme(adw::ColorScheme::ForceDark);
        settle().await;
        shot(&mw, "marketing-chat-dark");
        theme.set_color_scheme(adw::ColorScheme::ForceLight);

        mw.window().set_default_size(560, 760);
        settle().await;
        shot(&mw, "marketing-chat-narrow");

        mw.window().set_default_size(1280, 820);
        st.borrow_mut().main_session_id = None;
        settle().await;
        mw.refresh_chat();
        settle().await;
        shot(&mw, "marketing-welcome");

        st.borrow_mut().main_session_id = Some("demo".into());
        mw.window().set_default_size(1280, 820);
        settle().await;
        st.borrow_mut().live_sessions.insert(
            "type".into(),
            SessionState {
                live_id: "type".into(),
                stored_id: "type".into(),
                title: "What’s new in 1.0".into(),
                info: serde_json::json!({
                    "cwd": "~/Caduceus",
                    "model": "Hermes 4",
                    "terminal_backend": "local"
                }),
                messages: vec![
                    ChatMessage::plain(
                        "t1".into(),
                        MessageRole::User,
                        "What’s new in Caduceus 1.0?".into(),
                    ),
                    ChatMessage::plain("t2".into(), MessageRole::Assistant, String::new()),
                ],
                ..Default::default()
            },
        );
        st.borrow_mut().main_session_id = Some("type".into());
        mw.refresh_chat();
        settle().await;
        let full = "Caduceus 1.0 brings a native GTK4 workspace for Hermes Agent, a Spotlight that opens in a keystroke, custom panel colors, and a calmer chat. It is ready for beta.";
        let words: Vec<&str> = full.split_whitespace().collect();
        for step in 0..=30 {
            let cut = words.len() * step / 30;
            st.borrow_mut()
                .live_sessions
                .get_mut("type")
                .unwrap()
                .messages[1]
                .text = words[..cut].join(" ");
            mw.refresh_chat();
            settle().await;
            shot(&mw, &format!("marketing-type-{step:02}"));
        }
        st.borrow_mut().main_session_id = Some("demo".into());
        mw.refresh_chat();
        settle().await;

        st.borrow_mut().config.appearance.panel_bg = "#1b2233".into();
        st.borrow_mut().config.appearance.panel_fg = "#e9eefb".into();
        crate::apply_appearance_css(&st.borrow().config.appearance);
        mw.refresh_appearance();
        settle().await;
        shot(&mw, "marketing-chat-panels");
        st.borrow_mut().config.appearance.panel_bg.clear();
        st.borrow_mut().config.appearance.panel_fg.clear();
        crate::apply_appearance_css(&st.borrow().config.appearance);
        mw.refresh_appearance();
        settle().await;

        st.borrow_mut().spotlight_session_id = Some("spot".into());
        mw.refresh_chat();
        {
            let mut stress = crate::config::spotlight::Look::builtin("capsule");
            stress.input_size = 30;
            stress.controls_size = 26;
            stress.padding = 3;
            stress.name = "Stress".into();
            st.borrow_mut()
                .config
                .spotlight
                .variants
                .insert("user-stress".into(), stress);
            st.borrow_mut().config.spotlight.preset = "user-stress".into();
        }
        let sp = crate::ui::spotlight::SpotlightWindow::new(&app, st.clone(), tx.clone());
        sp.toggle();
        settle().await;
        sp.refresh_response();
        settle().await;
        sp.set_text_for_test("Грррр");
        settle().await;
        photograph(sp.window_for_test(), "marketing-spotlight-stress");
        sp.set_text_for_test("грррр");
        sp.select_design_for_test("capsule");
        settle().await;
        photograph(sp.window_for_test(), "marketing-spotlight-capsule");
        sp.select_design_for_test("minimal");
        for design in ["minimal", "glass", "paper"] {
            sp.select_design_for_test(design);
            settle().await;
            photograph(
                sp.window_for_test(),
                &format!("marketing-spotlight-{design}"),
            );
        }
        mw.window().close();
    });
}

#[test]
#[ignore = "requires isolated display; run scripts/test-desktop.sh"]
fn desktop_workflows_genui_inline_card() {
    let app = adw::Application::builder()
        .application_id("poly.caduceus.genui.test")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let ran = Rc::new(Cell::new(false));
    let ran_cb = ran.clone();
    app.connect_activate(move |app| {
        if ran_cb.replace(true) {
            return;
        }
        let drafted = Rc::new(RefCell::new(Vec::<String>::new()));
        let sent = Rc::new(RefCell::new(Vec::<String>::new()));
        let collapsed_events = Rc::new(RefCell::new(Vec::<bool>::new()));

        let host = crate::ui::genui::GenUiHost {
            on_draft: {
                let drafted = drafted.clone();
                Rc::new(move |text| drafted.borrow_mut().push(text))
            },
            on_send: {
                let sent = sent.clone();
                Rc::new(move |text| sent.borrow_mut().push(text))
            },
            on_open_panel: None,
            on_pin_dock: None,
            on_open_window: Rc::new(|_, _| {}),
            on_toggle_collapsed: {
                let collapsed_events = collapsed_events.clone();
                Some(Rc::new(move |val| collapsed_events.borrow_mut().push(val)))
            },
            compact: false,
        };

        let markup = r##"
<ui title="Cluster Demo" subtitle="Live check">
  <style>
    .hero { background: linear-gradient(135deg, alpha(@accent_bg_color, 0.16), alpha(@accent_bg_color, 0.04)); border-radius: 12px; padding: 10px; }
  </style>
  <box direction="vertical" gap="10">
    <box direction="horizontal" gap="8" class="hero">
      <svg width="24" height="24" viewBox="0 0 24 24">
        <circle cx="12" cy="12" r="10" fill="#3584e4"/>
      </svg>
      <text style="heading">CPU Overview</text>
      <badge tone="success">Online</badge>
    </box>
    <tabs>
      <tab title="Chart">
        <chart type="line" title="Load" height="120">
          <series name="eu-west" color="#3584e4" values="20,40,35,60" labels="00:00,06:00,12:00,18:00"/>
        </chart>
      </tab>
      <tab title="Form">
        <input name="node" value="eu-west-1"/>
        <switch name="auto" checked="true"/>
        <slider name="limit" min="50" max="100" value="80" step="5"/>
      </tab>
    </tabs>
    <box direction="horizontal" gap="8">
      <button label="Draft" action="draft" payload="node={{node}} limit={{limit}} auto={{auto}}"/>
      <button label="Send" action="send" payload="apply {{limit}}"/>
    </box>
  </box>
</ui>
"##;

        let win = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(600)
            .default_height(500)
            .build();
        let card = crate::ui::genui::render_inline_card(
            markup,
            false,
            false,
            crate::i18n::ResolvedLang::En,
            host,
        );
        win.set_content(Some(&card));
        win.present();

        // Clicking Draft interpolates form fields and never calls on_send.
        click(&card, "Draft");
        assert_eq!(
            drafted.borrow().as_slice(),
            &["node=eu-west-1 limit=80 auto=true"]
        );
        assert!(sent.borrow().is_empty());

        // Clicking [×] collapses to pill; clicking "Show interface" restores.
        click(&card, "Collapse interface");
        assert_eq!(collapsed_events.borrow().as_slice(), &[true]);
        click(&card, "Show interface");
        assert_eq!(collapsed_events.borrow().as_slice(), &[true, false]);

        win.close();
        app.quit();
    });
    app.run_with_args::<&str>(&[]);
    assert!(ran.get(), "GTK test app did not activate");
}

#[test]
#[ignore = "requires isolated display; run scripts/test-desktop.sh"]
fn desktop_workflows_genui_showcase() {
    let Ok(input_path) = std::env::var("CADUCEUS_GENUI_SHOT_INPUT") else {
        return;
    };
    let reply = std::fs::read_to_string(&input_path).expect("read CADUCEUS_GENUI_SHOT_INPUT");
    let app = adw::Application::builder()
        .application_id("poly.caduceus.genui.showcase")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let ran = Rc::new(Cell::new(false));
    let ran_cb = ran.clone();
    app.connect_activate(move |app| {
        if ran_cb.replace(true) {
            return;
        }
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let cfg = Config {
            language: "ru".into(),
            onboarding_completed: true,
            ..Default::default()
        };
        crate::apply_appearance_css(&cfg.appearance);

        let mut st_val = AppState::new(cfg);
        st_val.connection = ConnectionStatus::Connected;
        let mut sess = SessionState {
            live_id: "demo".into(),
            stored_id: "demo".into(),
            title: "Мониторинг станции".into(),
            ..Default::default()
        };
        sess.messages.push(crate::state::ChatMessage {
            id: "u1".into(),
            role: crate::state::MessageRole::User,
            text: "Сгенерируй интерактивный дашборд мониторинга рабочей станции".into(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: vec![],
            attachments: vec![],
            is_streaming: false,
            timestamp: None,
        });
        sess.messages.push(crate::state::ChatMessage {
            id: "a1".into(),
            role: crate::state::MessageRole::Assistant,
            text: reply.clone(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: vec![],
            attachments: vec![],
            is_streaming: false,
            timestamp: None,
        });
        st_val.live_sessions.insert("demo".into(), sess);
        st_val.main_session_id = Some("demo".into());
        let st = Rc::new(RefCell::new(st_val));
        let (tx, _rx) = async_channel::unbounded();
        let mw = MainWindow::new(app, st, tx);
        mw.window().set_default_size(1200, 760);
        mw.window().present();
        mw.refresh_chat();

        let mw_c = mw.clone();
        let app_c = app.clone();
        glib::spawn_future_local(async move {
            settle().await;
            settle().await;
            gtk4::prelude::GtkWindowExt::set_focus(mw_c.window(), None::<&gtk4::Widget>);
            settle().await;
            // 1. Inline card (Charts tab)
            shot(&mw_c, "shot-inline");

            // 2. Switch to Settings tab and click "В черновик"
            let tbtns: Vec<gtk4::ToggleButton> = descendants(mw_c.window());
            if let Some(settings_tab) = tbtns.iter().find(|b| {
                descendants::<gtk4::Label>(*b)
                    .iter()
                    .any(|l| l.text() == "Настройки")
            }) {
                settings_tab.set_active(true);
            }
            settle().await;
            click(mw_c.window(), "В черновик");
            settle().await;
            shot(&mw_c, "shot-interactive");

            // 3. Toggle source view
            if let Some(src_btn) = descendants::<gtk4::ToggleButton>(mw_c.window())
                .into_iter()
                .find(|b| b.tooltip_text().as_deref() == Some("Исходник"))
            {
                src_btn.set_active(true);
            }
            settle().await;
            shot(&mw_c, "shot-source");
            if let Some(src_btn) = descendants::<gtk4::ToggleButton>(mw_c.window())
                .into_iter()
                .find(|b| b.tooltip_text().as_deref() == Some("Исходник"))
            {
                src_btn.set_active(false);
            }
            settle().await;

            // 4. Open in side panel
            click(mw_c.window(), "Открыть в боковой панели");
            settle().await;
            shot(&mw_c, "shot-panel");
            click(mw_c.window(), "Закрыть");
            settle().await;

            // 5. Open in standalone window
            click(mw_c.window(), "Открыть в отдельном окне");
            settle().await;
            for w in gtk4::Window::list_toplevels() {
                if let Ok(win) = w.downcast::<gtk4::Window>() {
                    if win.as_ptr() != mw_c.window().upcast_ref::<gtk4::Window>().as_ptr()
                        && win.is_visible()
                    {
                        photograph(&win, "shot-window");
                        win.close();
                    }
                }
            }
            settle().await;

            // 6. Collapse inline card via [×]
            click(mw_c.window(), "Свернуть интерфейс");
            settle().await;
            shot(&mw_c, "shot-collapsed");

            mw_c.window().close();
            app_c.quit();
        });
    });
    app.run_with_args::<&str>(&[]);
    assert!(ran.get(), "GTK showcase app did not activate");
}

#[test]
#[ignore = "requires isolated display; run scripts/test-desktop.sh"]
fn desktop_workflows_genui_dock() {
    let app = adw::Application::builder()
        .application_id("poly.caduceus.genui.dock.test")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let ran = Rc::new(Cell::new(false));
    let ran_cb = ran.clone();
    app.connect_activate(move |app| {
        if ran_cb.replace(true) {
            return;
        }
        let lang = crate::i18n::ResolvedLang::En;
        let dock = crate::ui::genui::dock::GenUiDock::new(lang);
        let host = crate::ui::genui::GenUiHost {
            on_draft: Rc::new(|_| {}),
            on_send: Rc::new(|_| {}),
            on_open_panel: None,
            on_pin_dock: None,
            on_open_window: Rc::new(|_, _| {}),
            on_toggle_collapsed: None,
            compact: true,
        };
        let win = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(600)
            .default_height(400)
            .content(&dock.root)
            .build();
        win.present();

        let src = r#"
<ui id="tasks" title="Agent Tasks" placement="dock">
  <progress id="prog" value="0.0" text="0 / 2"/>
  <group id="list">
    <row id="r1" title="Build"><badge id="b1" tone="muted">Todo</badge></row>
    <row id="r2" title="Test"><badge id="b2" tone="muted">Todo</badge></row>
  </group>
</ui>
"#;
        // Initially pinned to session A.
        dock.sync_session(
            Some("sess-a"),
            Some(("k1".into(), src.into(), vec![])),
            lang,
            host.clone(),
        );
        assert!(dock.root.is_visible());

        // Collapse button starts as pan-down-symbolic, flips to pan-up-symbolic, then back.
        let toggle = descendants::<gtk4::Button>(&dock.root)
            .into_iter()
            .find(|b| b.icon_name().as_deref() == Some("pan-down-symbolic"))
            .expect("collapse button with pan-down-symbolic");
        toggle.emit_clicked();
        assert_eq!(toggle.icon_name().as_deref(), Some("pan-up-symbolic"));
        toggle.emit_clicked();
        assert_eq!(toggle.icon_name().as_deref(), Some("pan-down-symbolic"));

        // Live incremental patch updates text + progress + appends a new row.
        let patch = crate::genui::parse_patch_json(
            r#"{
                "id": "tasks",
                "ops": [
                    { "op": "set_text", "target": "b1", "text": "Done" },
                    { "op": "set_attrs", "target": "b1", "tone": "success", "animate": "pop" },
                    { "op": "set_attrs", "target": "prog", "value": 0.5, "text": "1 / 2" },
                    { "op": "append", "target": "list", "markup": "<row id=\"r3\" title=\"Deploy\"/>" }
                ]
            }"#,
        )
        .unwrap();
        assert!(dock.apply_patch("sess-a", Some("tasks"), &patch, lang, host.clone()));
        assert!(descendants::<gtk4::Label>(&dock.root)
            .iter()
            .any(|l| l.text() == "Done"));

        // Switching to session B hides session A's dock; switching back restores it.
        dock.sync_session(Some("sess-b"), None, lang, host.clone());
        assert!(!dock.root.is_visible());
        dock.sync_session(Some("sess-a"), None, lang, host.clone());
        assert!(dock.root.is_visible());

        // Clicking [×] dismisses current version; a newer key brings the dock back.
        click(&dock.root, "Close");
        assert!(!dock.root.is_visible());
        dock.sync_session(
            Some("sess-a"),
            Some(("k2".into(), src.into(), vec![])),
            lang,
            host,
        );
        assert!(dock.root.is_visible());

        win.close();
        app.quit();
    });
    app.run_with_args::<&str>(&[]);
    assert!(ran.get(), "GTK dock test app did not activate");
}
