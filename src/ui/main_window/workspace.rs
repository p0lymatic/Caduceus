//! The chat's quick entry points never look up a repo on their own.
use super::*;
use crate::{desktop_api::Api, i18n::ResolvedLang as Lang};
use serde_json::Value;

#[derive(Clone, Debug)]
pub(in crate::ui) struct Scope {
    pub api: Api,
    pub cwd: String,
    pub session: String,
    pub backend: String,
    live: String,
}

impl Scope {
    pub(super) fn supports_git(&self) -> bool {
        self.backend == "local" && !desktop::container_workspace(&self.cwd)
    }

    fn same(&self, other: &Self) -> bool {
        self.api.same_connection(&other.api)
            && self.api.profile == other.api.profile
            && self.live == other.live
            && self.session == other.session
            && self.cwd == other.cwd
            && self.backend == other.backend
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct GitSummary {
    branch: Option<String>,
    detached: bool,
    changed: Option<u64>,
}

impl GitSummary {
    pub fn from_status(status: &Value) -> Self {
        Self {
            branch: status["branch"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            detached: status["detached"] == true,
            // Hermes can limit the file listing. Never put its row count on
            // the badge if the server doesn't advertise the total.
            changed: status["files"].as_array().and_then(|files| {
                status["changed"]
                    .as_u64()
                    .filter(|n| *n >= files.len() as u64)
            }),
        }
    }

    pub fn branch_label(&self, l: Lang) -> &str {
        if self.detached {
            l.t("Отдельный HEAD", "Detached HEAD", "Losgelöster HEAD")
        } else {
            self.branch.as_deref().unwrap_or("Git")
        }
    }

    pub fn changed(&self) -> Option<u64> {
        self.changed
    }
}

pub(super) struct Strip {
    pub root: gtk4::Box,
    folder: gtk4::Button,
    folder_label: gtk4::Label,
    git: gtk4::Button,
    git_label: gtk4::Label,
    git_count: gtk4::Label,
    state: RefCell<Option<(Scope, Option<GitSummary>)>>,
    rendered_lang: std::cell::Cell<Option<Lang>>,
}

fn action(icon: &str, width: i32) -> (gtk4::Button, gtk4::Box, gtk4::Label) {
    let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    line.append(&gtk4::Image::from_icon_name(icon));
    let label = gtk4::Label::builder()
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .max_width_chars(width)
        .single_line_mode(true)
        .xalign(0.)
        .build();
    line.append(&label);
    let button = gtk4::Button::builder()
        .child(&line)
        .css_classes(["flat", "workspace-shortcut", "caption"])
        .build();
    (button, line, label)
}

impl Strip {
    pub fn new() -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .visible(false)
            .css_classes(["workspace-shortcuts"])
            .build();
        let (folder, _, folder_label) = action("folder-symbolic", 23);
        let (git, git_children, git_label) = action("document-properties-symbolic", 14);
        let git_count = gtk4::Label::builder()
            .visible(false)
            .css_classes(["workspace-change-count"])
            .build();
        git_children.append(&git_count);
        root.append(&folder);
        root.append(&git);
        Self {
            root,
            folder,
            folder_label,
            git,
            git_label,
            git_count,
            state: RefCell::default(),
            rendered_lang: Default::default(),
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        for (button, route) in [
            (&self.folder, desktop::Route::Workspace),
            (&self.git, desktop::Route::Git),
        ] {
            let inner = Rc::downgrade(&mw.inner);
            let window = mw.window.downgrade();
            button.connect_clicked(move |_| {
                if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                    route.open(&MainWindow { inner, window });
                }
            });
        }
    }

    fn set_scope(&self, scope: Option<Scope>, shown: bool, l: Lang) {
        let mut current = self.state.borrow_mut();
        let changed = match (current.as_ref(), scope.as_ref()) {
            (Some((a, _)), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            *current = scope.map(|s| (s, None));
        }
        let visible = shown && current.is_some();
        let language_changed = self.rendered_lang.replace(Some(l)) != Some(l);
        if !changed && !language_changed && self.root.is_visible() == visible {
            return;
        }
        self.root.set_visible(visible);
        if !visible {
            return;
        }
        let (scope, summary) = current.as_ref().unwrap();
        let file_name = scope
            .cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&scope.cwd);
        self.folder_label.set_label(file_name);
        let folder_tip = format!(
            "{} · {}",
            desktop::Route::Workspace.label(l),
            crate::ui::display_path::display_path(&scope.cwd, None)
        );
        self.folder.set_tooltip_text(Some(&folder_tip));
        self.folder
            .update_property(&[gtk4::accessible::Property::Label(&folder_tip)]);
        self.git.set_visible(scope.supports_git());
        let title = desktop::Route::Git.label(l);
        let branch = summary.as_ref().map(|g| g.branch_label(l)).unwrap_or("Git");
        self.git_label.set_label(branch);
        let count = summary.as_ref().and_then(GitSummary::changed);
        self.git_count.set_visible(count.is_some());
        if let Some(n) = count {
            self.git_count.set_text(&n.to_string());
        }
        let mut tip = title.to_owned();
        if let Some(git) = summary {
            let last = l.t("Последняя проверка", "Last checked", "Zuletzt geprüft");
            tip.push_str(&format!(" · {last}: {}", git.branch_label(l)));
            if let Some(n) = count {
                let changed = l.t("Изменённых файлов", "Changed files", "Geänderte Dateien");
                tip.push_str(&format!(" · {changed}: {n}"));
            }
        }
        self.git.set_tooltip_text(Some(&tip));
        self.git
            .update_property(&[gtk4::accessible::Property::Label(&tip)]);
    }
}

impl MainWindow {
    pub(in crate::ui) fn workspace_scope(&self) -> Option<Scope> {
        if self.inner.opening.get().is_some() {
            return None;
        }
        let api = self.api()?;
        let (cwd, session, backend) = self.workspace();
        if cwd.is_empty() || session.is_empty() {
            return None;
        }
        let live = self.active_id()?;
        let st = self.state().borrow();
        let info = &st.live_sessions.get(&live)?.info;
        if info["profile_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .is_some_and(|p| p != api.profile)
        {
            return None;
        }
        Some(Scope {
            api,
            cwd,
            session,
            backend,
            live,
        })
    }

    pub(in crate::ui) fn workspace_is_current(&self, scope: &Scope) -> bool {
        self.workspace_scope().is_some_and(|s| s.same(scope))
    }

    pub(in crate::ui) fn workspace_generation(&self, scope: &Scope) -> Option<u64> {
        if !self.workspace_is_current(scope) {
            return None;
        }
        self.state()
            .borrow()
            .live_sessions
            .get(&scope.live)
            .map(|s| s.execution_generation)
    }

    pub(in crate::ui) fn refresh_workspace(&self) {
        let scope = self.workspace_scope();
        let desktop = self.uses_desktop_shell();
        if self
            .inner
            .workspace_pane
            .borrow()
            .as_ref()
            .is_some_and(|p| !desktop || scope.as_ref().is_none_or(|s| !p.same(s)))
        {
            // Do not display files or diffs for a different conversation.
            self.inner.inspector.show_overview();
            self.inner.workspace_pane.replace(None);
        }
        // A preview/diff has a separate surface from the inspector. Close
        // just the dialogs with invalidated workspace ownership.
        let mut stale = Vec::new();
        self.inner
            .workspace_dialogs
            .borrow_mut()
            .retain(|(owner, weak)| {
                let Some(dialog) = weak.upgrade() else {
                    return false;
                };
                if scope.as_ref().is_some_and(|s| owner.same(s)) {
                    true
                } else {
                    stale.push(dialog);
                    false
                }
            });
        // Closing emits a signal that also removes that dialog's registration.
        for dialog in stale {
            // Run the ordinary close transition and keep the dialog alive
            // until GTK has unwound the current signal/frame.
            if dialog.root().is_some() {
                dialog.set_can_close(true);
                dialog.close();
                glib::idle_add_local_once(move || drop(dialog));
            }
        }
        self.inner
            .inspector
            .update_workspace_actions(scope.as_ref());
        self.inner
            .workspace_shortcuts
            .set_scope(scope, desktop, self.lang());
    }

    pub(in crate::ui) fn track_workspace_dialog(&self, dialog: &adw::Dialog, scope: &Scope) {
        self.inner
            .workspace_dialogs
            .borrow_mut()
            .push((scope.clone(), dialog.downgrade()));
        let inner = Rc::downgrade(&self.inner);
        dialog.connect_closed(move |closed| {
            if let Some(inner) = inner.upgrade() {
                inner
                    .workspace_dialogs
                    .borrow_mut()
                    .retain(|(_, w)| w.upgrade().is_some_and(|d| d != *closed));
            }
        });
    }

    pub(in crate::ui) fn show_workspace_pane(
        &self,
        widget: &impl IsA<gtk4::Widget>,
        scope: &Scope,
    ) {
        if !self.workspace_is_current(scope) {
            return;
        }
        self.return_to_chat();
        self.inner.inspector.show_pane(widget);
        self.inner.workspace_pane.replace(Some(scope.clone()));
        self.inner.chat_split.set_show_sidebar(true);
    }

    pub(in crate::ui) fn workspace_pane_is_visible(&self, widget: &impl IsA<gtk4::Widget>) -> bool {
        self.uses_desktop_shell()
            && self.inner.chat_split.shows_sidebar()
            && self.inner.inspector.is_pane(widget)
            && widget.is_mapped()
    }

    pub(in crate::ui) fn back_to_inspector(
        &self,
        widget: &impl IsA<gtk4::Widget>,
        from: desktop::Route,
    ) {
        if self.inner.inspector.is_pane(widget) {
            self.inner.inspector.show_overview();
            self.inner.workspace_pane.replace(None);
            self.inner.inspector.update(self);
            self.inner.inspector.focus_workspace_return(from);
        }
    }

    pub(in crate::ui) fn close_workspace_pane(&self, widget: &impl IsA<gtk4::Widget>) {
        if self.inner.inspector.is_pane(widget) {
            self.close_inspector();
        }
    }

    pub(super) fn close_inspector(&self) {
        let workspace = self.inner.workspace_pane.borrow().is_some();
        self.inner.chat_split.set_show_sidebar(false);
        if workspace {
            self.inner.input_view.grab_focus();
        } else {
            self.inner.inspector_btn.grab_focus();
        }
    }

    pub(in crate::ui) fn remember_git_summary(&self, scope: &Scope, summary: Option<GitSummary>) {
        if !self.workspace_is_current(scope) {
            return;
        }
        let strip = &self.inner.workspace_shortcuts;
        strip.set_scope(Some(scope.clone()), self.uses_desktop_shell(), self.lang());
        if let Some((_, result)) = strip
            .state
            .borrow_mut()
            .as_mut()
            .filter(|(s, _)| s.same(scope))
        {
            if *result == summary {
                return;
            }
            *result = summary;
        }
        strip.rendered_lang.set(None);
        self.refresh_workspace();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_valid_total_or_real_branch_appear_on_review_badges() {
        let summary = |v: Value| GitSummary::from_status(&v);
        let s =
            summary(json!({"branch":"feature/local", "files":[{"path":"one"}], "changed":1051}));
        assert_eq!(s.branch_label(Lang::En), "feature/local");
        assert_eq!(s.changed(), Some(1051));
        assert_eq!(
            summary(json!({"files":[{"path":"one"}],"changed":0})).changed(),
            None
        );
        assert_eq!(summary(json!({"files":[],"changed":"2"})).changed(), None);
        assert_eq!(summary(json!({"files":[],"changed":0})).changed(), Some(0));
        assert_eq!(
            summary(json!({"files":[],"branch":"", "detached":true})).branch_label(Lang::En),
            "Detached HEAD"
        );
        assert_eq!(summary(json!({"files":[]})).branch_label(Lang::En), "Git");
    }
}
