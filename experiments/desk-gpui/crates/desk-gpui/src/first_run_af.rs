use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use desk_ui_kit::nara::{
    NaraDisplayLang, NaraNote, PartState, nara_action_button, nara_note_with_detail_and_actions,
};
use gpui::{
    App, Div, InteractiveElement, IntoElement, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};

use crate::server_host::BundledAfSyncReport;
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, nara_layout, radius, space, type_scale};

pub(crate) const FIRST_RUN_AF_PREFS_FILE: &str = "first-run-af-prefs.json";
pub(crate) const SCOPE_INIT_COMMAND: &str = "af scope init";

static PREFS_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstRunAfNotice {
    pub(crate) state_root: Option<PathBuf>,
    pub(crate) path_export_line: Option<String>,
    pub(crate) scope_init_missing: bool,
    pub(crate) tools_resolve_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FirstRunAfCopyTarget {
    Path,
    ScopeInit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisibleFirstRunAf<'a> {
    pub(crate) path_export_line: Option<&'a str>,
    pub(crate) show_scope_init: bool,
    pub(crate) tools_resolve_error: Option<&'a str>,
}

impl VisibleFirstRunAf<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.path_export_line.is_none()
            && !self.show_scope_init
            && self.tools_resolve_error.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FirstRunAfPrefs {
    pub(crate) dismissed_path_line: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FirstRunAfState {
    notice: Option<FirstRunAfNotice>,
    dismissed_path_line: Option<String>,
    session_dismissed_error: Option<String>,
    last_copied: Option<FirstRunAfCopyTarget>,
    was_window_active: bool,
    prefs_path: Option<PathBuf>,
}

impl FirstRunAfState {
    pub(crate) fn from_startup(
        prefs_path: Option<PathBuf>,
        report: Option<&BundledAfSyncReport>,
    ) -> Self {
        let prefs = prefs_path.as_deref().map(load_prefs).unwrap_or_default();
        let notice = report.and_then(notice_from_report);
        Self {
            notice,
            dismissed_path_line: prefs.dismissed_path_line,
            session_dismissed_error: None,
            last_copied: None,
            was_window_active: false,
            prefs_path,
        }
    }

    pub(crate) fn set_notice(&mut self, notice: Option<FirstRunAfNotice>) {
        if self
            .notice
            .as_ref()
            .and_then(|n| n.tools_resolve_error.as_deref())
            != notice
                .as_ref()
                .and_then(|n| n.tools_resolve_error.as_deref())
        {
            self.session_dismissed_error = None;
        }
        if self
            .notice
            .as_ref()
            .and_then(|n| n.path_export_line.as_deref())
            != notice.as_ref().and_then(|n| n.path_export_line.as_deref())
            && self.last_copied == Some(FirstRunAfCopyTarget::Path)
        {
            self.last_copied = None;
        }
        self.notice = notice;
    }

    pub(crate) fn visible_for_mode(&self, is_remote: bool) -> VisibleFirstRunAf<'_> {
        if is_remote {
            return VisibleFirstRunAf {
                path_export_line: None,
                show_scope_init: false,
                tools_resolve_error: None,
            };
        }
        let Some(notice) = self.notice.as_ref() else {
            return VisibleFirstRunAf {
                path_export_line: None,
                show_scope_init: false,
                tools_resolve_error: None,
            };
        };
        let path_export_line = notice
            .path_export_line
            .as_deref()
            .filter(|line| self.dismissed_path_line.as_deref() != Some(*line));
        let show_scope_init = notice.scope_init_missing;
        let tools_resolve_error = notice
            .tools_resolve_error
            .as_deref()
            .filter(|err| self.session_dismissed_error.as_deref() != Some(*err));
        VisibleFirstRunAf {
            path_export_line,
            show_scope_init,
            tools_resolve_error,
        }
    }

    pub(crate) fn last_copied(&self) -> Option<FirstRunAfCopyTarget> {
        self.last_copied
    }

    pub(crate) fn mark_copied(&mut self, target: FirstRunAfCopyTarget) {
        self.last_copied = Some(target);
    }

    pub(crate) fn dismiss_path(&mut self) -> Result<bool> {
        let Some(line) = self
            .notice
            .as_ref()
            .and_then(|n| n.path_export_line.clone())
        else {
            return Ok(false);
        };
        self.dismissed_path_line = Some(line.clone());
        if self.last_copied == Some(FirstRunAfCopyTarget::Path) {
            self.last_copied = None;
        }
        if let Some(path) = self.prefs_path.as_deref() {
            save_prefs_atomic(
                path,
                &FirstRunAfPrefs {
                    dismissed_path_line: Some(line),
                },
            )?;
        }
        Ok(true)
    }

    pub(crate) fn dismiss_error(&mut self) {
        self.session_dismissed_error = self
            .notice
            .as_ref()
            .and_then(|n| n.tools_resolve_error.clone());
    }

    pub(crate) fn refresh_scope_status(&mut self) -> bool {
        let Some(notice) = self.notice.as_mut() else {
            return false;
        };
        let Some(state_root) = notice.state_root.as_deref() else {
            return false;
        };
        let missing = !is_scope_initialized(state_root);
        let changed = notice.scope_init_missing != missing;
        notice.scope_init_missing = missing;
        if !missing && self.last_copied == Some(FirstRunAfCopyTarget::ScopeInit) {
            self.last_copied = None;
        }
        changed
    }

    pub(crate) fn observe_window_active(&mut self, is_active: bool, is_remote: bool) -> bool {
        let became_active = is_active && !self.was_window_active;
        self.was_window_active = is_active;
        if became_active
            && !is_remote
            && self
                .notice
                .as_ref()
                .and_then(|n| n.state_root.as_deref())
                .is_some()
        {
            return self.refresh_scope_status();
        }
        false
    }
}

#[derive(Debug, Deserialize)]
struct ScopeTemplateDoc {
    schema: Option<u64>,
    root: Option<String>,
    grade: Option<String>,
}

pub(crate) fn is_scope_initialized(state_root: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(state_root.join("scope.json")) else {
        return false;
    };
    let Ok(doc) = serde_json::from_str::<ScopeTemplateDoc>(&raw) else {
        return false;
    };
    let valid_schema = doc.schema == Some(1);
    let valid_root = doc.root.as_deref().is_some_and(|root| {
        !root.is_empty()
            && !root.contains('\0')
            && Path::new(root).is_absolute()
            && !Path::new(root)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
    });
    let valid_grade = matches!(doc.grade.as_deref(), Some("A" | "C" | "D"));
    valid_schema && valid_root && valid_grade
}

pub(crate) fn format_path_export_line(dir: &Path) -> String {
    let raw = dir.to_string_lossy();
    if !raw.contains(['\'', '"', '$', '`', '\\', '!', '\n', '\r']) {
        format!("export PATH=\"{raw}:$PATH\"")
    } else {
        let escaped = raw.replace('\'', "'\\''");
        format!("export PATH='{escaped}':\"$PATH\"")
    }
}

pub(crate) fn notice_from_report(report: &BundledAfSyncReport) -> Option<FirstRunAfNotice> {
    let path_export_line = report
        .current_bin_dir
        .as_deref()
        .map(format_path_export_line);
    let scope_init_missing = report
        .state_root
        .as_deref()
        .is_some_and(|root| !is_scope_initialized(root));
    let tools_resolve_error = report
        .tools_resolve_error
        .as_deref()
        .map(str::trim)
        .filter(|err| !err.is_empty())
        .map(str::to_string);
    if report.state_root.is_none()
        && path_export_line.is_none()
        && !scope_init_missing
        && tools_resolve_error.is_none()
    {
        return None;
    }
    Some(FirstRunAfNotice {
        state_root: report.state_root.clone(),
        path_export_line,
        scope_init_missing,
        tools_resolve_error,
    })
}

fn non_empty_trimmed_os_path(value: Option<&OsStr>) -> Option<PathBuf> {
    let raw = value?.to_string_lossy();
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

pub(crate) fn resolve_prefs_path_from(
    state_dir_env: Option<&OsStr>,
    explicit_home: Option<&Path>,
    home_env: Option<&OsStr>,
    allow_default_home: bool,
) -> Option<PathBuf> {
    if let Some(home) = explicit_home.filter(|p| !p.as_os_str().is_empty()) {
        return Some(home.join(FIRST_RUN_AF_PREFS_FILE));
    }
    if let Some(state_dir) = non_empty_trimmed_os_path(state_dir_env) {
        return Some(state_dir.join(FIRST_RUN_AF_PREFS_FILE));
    }
    if !allow_default_home {
        return None;
    }
    let user_home = non_empty_trimmed_os_path(home_env)?;
    Some(
        user_home
            .join(".agentflow-desk")
            .join(FIRST_RUN_AF_PREFS_FILE),
    )
}

pub(crate) fn resolve_prefs_path(
    state_dir_env: Option<&OsStr>,
    explicit_home: Option<&Path>,
) -> Option<PathBuf> {
    resolve_prefs_path_from(
        state_dir_env,
        explicit_home,
        std::env::var_os("HOME").as_deref(),
        !cfg!(any(test, feature = "test-support")),
    )
}

pub(crate) fn load_prefs(path: &Path) -> FirstRunAfPrefs {
    let Ok(raw) = fs::read_to_string(path) else {
        return FirstRunAfPrefs::default();
    };
    serde_json::from_str::<FirstRunAfPrefs>(&raw).unwrap_or_default()
}

pub(crate) fn save_prefs_atomic(path: &Path, prefs: &FirstRunAfPrefs) -> Result<()> {
    let parent = path
        .parent()
        .context("first-run-af-prefs.json must have a parent directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec_pretty(prefs)?;
    let seq = PREFS_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".first-run-af-prefs.{}.{}.tmp", std::process::id(), seq);
    let tmp_path = parent.join(tmp_name);
    let write_res = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn render_command_pill(command: &str, palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg))
        .child(command.to_string())
}

pub(crate) struct FirstRunAfCallbacks {
    pub(crate) on_copy_path: Box<dyn Fn(String, &mut App) + 'static>,
    pub(crate) on_dismiss_path: Box<dyn Fn(&mut App) + 'static>,
    pub(crate) on_copy_scope: Box<dyn Fn(&mut App) + 'static>,
    pub(crate) on_recheck_scope: Box<dyn Fn(&mut App) + 'static>,
    pub(crate) on_dismiss_error: Box<dyn Fn(&mut App) + 'static>,
}

pub(crate) fn render_first_run_af_banner(
    state: &FirstRunAfState,
    is_remote: bool,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
    callbacks: FirstRunAfCallbacks,
) -> Option<Stateful<Div>> {
    let visible = state.visible_for_mode(is_remote);
    if visible.is_empty() {
        return None;
    }
    let copied = state.last_copied();
    let mut stack = div()
        .id("first-run-af-banner")
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .px(px(space::S4U))
        .pt(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if let Some(err) = visible.tools_resolve_error {
        let on_dismiss_error = callbacks.on_dismiss_error;
        let actions = nara_action_button(
            "first-run-af-error-dismiss",
            lang.text("닫기", "Dismiss"),
            false,
            false,
            palette,
        )
        .cursor_pointer()
        .on_click(move |_, _, cx| on_dismiss_error(cx))
        .into_any_element();
        stack = stack.child(nara_note_with_detail_and_actions(
            NaraNote {
                title: lang
                    .text(
                        "af 도구 설정을 마치지 못했어요",
                        "Could not finish af tool setup",
                    )
                    .to_string(),
                reason: match lang {
                    NaraDisplayLang::Ko => format!("tools resolve 실패: {err}"),
                    NaraDisplayLang::En => format!("tools resolve failed: {err}"),
                },
                action_label: String::new(),
                state: PartState::Failed,
            },
            None,
            Some(actions),
            palette,
        ));
    }

    if let Some(line) = visible.path_export_line {
        let line_owned = line.to_string();
        let on_copy_path = callbacks.on_copy_path;
        let on_dismiss_path = callbacks.on_dismiss_path;
        let copy_label = if copied == Some(FirstRunAfCopyTarget::Path) {
            lang.text("복사됨", "Copied")
        } else {
            lang.text("복사", "Copy")
        };
        let actions = div()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                nara_action_button("first-run-af-path-copy", copy_label, false, false, palette)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| on_copy_path(line_owned.clone(), cx)),
            )
            .child(
                nara_action_button(
                    "first-run-af-path-dismiss",
                    lang.text("닫기", "Dismiss"),
                    false,
                    false,
                    palette,
                )
                .cursor_pointer()
                .on_click(move |_, _, cx| on_dismiss_path(cx)),
            )
            .into_any_element();
        stack = stack.child(nara_note_with_detail_and_actions(
            NaraNote {
                title: lang
                    .text("터미널에서 af 쓰기", "Use af in your terminal")
                    .to_string(),
                reason: lang
                    .text(
                        "셸 설정 파일은 고치지 않아요. 아래 한 줄을 터미널에 넣어 PATH에 추가하세요.",
                        "Shell config files are not modified. Add this line to your shell PATH.",
                    )
                    .to_string(),
                action_label: String::new(),
                state: PartState::Waiting,
            },
            Some(render_command_pill(line, palette).into_any_element()),
            Some(actions),
            palette,
        ));
    }

    if visible.show_scope_init {
        let on_copy_scope = callbacks.on_copy_scope;
        let on_recheck_scope = callbacks.on_recheck_scope;
        let copy_label = if copied == Some(FirstRunAfCopyTarget::ScopeInit) {
            lang.text("복사됨", "Copied")
        } else {
            lang.text("복사", "Copy")
        };
        let actions = div()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                nara_action_button("first-run-af-scope-copy", copy_label, false, false, palette)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| on_copy_scope(cx)),
            )
            .child(
                nara_action_button(
                    "first-run-af-scope-recheck",
                    lang.text("다시 확인", "Check again"),
                    false,
                    false,
                    palette,
                )
                .cursor_pointer()
                .on_click(move |_, _, cx| on_recheck_scope(cx)),
            )
            .into_any_element();
        stack = stack.child(nara_note_with_detail_and_actions(
            NaraNote {
                title: lang
                    .text("af scope init 한 번 실행하기", "Run af scope init once")
                    .to_string(),
                reason: lang
                    .text(
                        "아직 범위 설정이 없어요. 앱이 대신 실행하지 않으니 터미널에서 실행한 뒤 다시 확인해 주세요.",
                        "Scope setup is missing. Run it in your terminal, then check again. The app never runs it for you.",
                    )
                    .to_string(),
                action_label: String::new(),
                state: PartState::Waiting,
            },
            Some(render_command_pill(SCOPE_INIT_COMMAND, palette).into_any_element()),
            Some(actions),
            palette,
        ));
    }

    Some(stack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-first-run-af-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_scope_json(state_root: &Path, body: &str) {
        fs::write(state_root.join("scope.json"), body).unwrap();
    }

    #[test]
    fn path_export_line_quotes_safely_for_spaces_and_special_chars() {
        assert_eq!(
            format_path_export_line(Path::new("/Users/alice/.agentflow/install/current")),
            "export PATH=\"/Users/alice/.agentflow/install/current:$PATH\""
        );
        assert_eq!(
            format_path_export_line(Path::new("/Users/홍길동/응용 프로그램/install/current")),
            "export PATH=\"/Users/홍길동/응용 프로그램/install/current:$PATH\""
        );
        assert_eq!(
            format_path_export_line(Path::new("/Users/a'b/$HOME/install/current")),
            "export PATH='/Users/a'\\''b/$HOME/install/current':\"$PATH\""
        );
    }

    #[test]
    fn scope_json_validation_accepts_complete_template_and_rejects_invalid() {
        let root = temp_dir("scope-check");
        assert!(!is_scope_initialized(&root));

        write_scope_json(&root, "not json");
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":2,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(&root, r#"{"schema":1,"root":"relative/path","grade":"A"}"#);
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":""}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"B"}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/../afdesk","grade":"A"}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":" /sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":" A "}"#,
        );
        assert!(!is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        assert!(is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"C"}"#,
        );
        assert!(is_scope_initialized(&root));

        write_scope_json(
            &root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"D"}"#,
        );
        assert!(is_scope_initialized(&root));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dismissed_path_persists_across_restarts_and_reappears_when_path_changes() {
        let root = temp_dir("dismiss-persist");
        let desk_home = root.join("desk");
        let state_a = root.join("state-a");
        let current_a = state_a.join("install/current");
        let state_b = root.join("state-b");
        let current_b = state_b.join("install/current");
        fs::create_dir_all(&current_a).unwrap();
        fs::create_dir_all(&current_b).unwrap();
        let prefs_path = desk_home.join(FIRST_RUN_AF_PREFS_FILE);

        let report_a = BundledAfSyncReport {
            state_root: Some(state_a.clone()),
            current_bin_dir: Some(current_a.clone()),
            tools_resolve_error: None,
        };
        let mut state = FirstRunAfState::from_startup(Some(prefs_path.clone()), Some(&report_a));
        let vis = state.visible_for_mode(false);
        assert_eq!(
            vis.path_export_line,
            Some(format_path_export_line(&current_a)).as_deref()
        );
        assert!(vis.show_scope_init);
        assert!(vis.tools_resolve_error.is_none());

        assert!(state.dismiss_path().unwrap());
        let vis_after = state.visible_for_mode(false);
        assert!(vis_after.path_export_line.is_none());
        assert!(vis_after.show_scope_init);

        let reloaded = FirstRunAfState::from_startup(Some(prefs_path.clone()), Some(&report_a));
        let vis_reloaded = reloaded.visible_for_mode(false);
        assert!(vis_reloaded.path_export_line.is_none());
        assert!(vis_reloaded.show_scope_init);

        let report_b = BundledAfSyncReport {
            state_root: Some(state_b.clone()),
            current_bin_dir: Some(current_b.clone()),
            tools_resolve_error: None,
        };
        let reloaded_b = FirstRunAfState::from_startup(Some(prefs_path), Some(&report_b));
        let vis_b = reloaded_b.visible_for_mode(false);
        assert_eq!(
            vis_b.path_export_line,
            Some(format_path_export_line(&current_b)).as_deref()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scope_notice_clears_after_scope_init_and_remote_mode_hides_everything() {
        let root = temp_dir("scope-and-remote");
        let state_root = root.join("state");
        let current = state_root.join("install/current");
        fs::create_dir_all(&current).unwrap();
        let report = BundledAfSyncReport {
            state_root: Some(state_root.clone()),
            current_bin_dir: Some(current),
            tools_resolve_error: Some("missing helper".to_string()),
        };

        let mut state = FirstRunAfState::from_startup(None, Some(&report));
        let remote_vis = state.visible_for_mode(true);
        assert!(remote_vis.is_empty());

        let local_vis = state.visible_for_mode(false);
        assert!(local_vis.path_export_line.is_some());
        assert!(local_vis.show_scope_init);
        assert_eq!(local_vis.tools_resolve_error, Some("missing helper"));

        assert!(!state.observe_window_active(true, false));
        assert!(state.visible_for_mode(false).show_scope_init);

        assert!(!state.observe_window_active(false, false));
        write_scope_json(
            &state_root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        assert!(state.observe_window_active(true, false));
        assert!(!state.visible_for_mode(false).show_scope_init);
        assert_eq!(
            state.visible_for_mode(false).tools_resolve_error,
            Some("missing helper")
        );

        assert!(!state.observe_window_active(false, false));
        fs::remove_file(state_root.join("scope.json")).unwrap();
        assert!(state.observe_window_active(true, false));
        assert!(state.visible_for_mode(false).show_scope_init);

        assert!(!state.observe_window_active(false, false));
        write_scope_json(
            &state_root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"D"}"#,
        );
        assert!(state.observe_window_active(true, false));
        assert!(!state.visible_for_mode(false).show_scope_init);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn valid_scope_at_startup_reappears_when_deleted_before_window_reactivation() {
        let root = temp_dir("scope-valid-then-deleted");
        let state_root = root.join("state");
        fs::create_dir_all(&state_root).unwrap();
        write_scope_json(
            &state_root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        let report = BundledAfSyncReport {
            state_root: Some(state_root.clone()),
            current_bin_dir: None,
            tools_resolve_error: None,
        };
        let mut state = FirstRunAfState::from_startup(None, Some(&report));
        assert!(state.visible_for_mode(false).is_empty());

        fs::remove_file(state_root.join("scope.json")).unwrap();
        assert!(state.observe_window_active(true, false));
        assert!(state.visible_for_mode(false).show_scope_init);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn save_prefs_atomic_only_chmods_newly_created_parent_dir() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("prefs-dir-mode");
        let existing_dir = root.join("existing");
        fs::create_dir_all(&existing_dir).unwrap();
        fs::set_permissions(&existing_dir, fs::Permissions::from_mode(0o755)).unwrap();

        save_prefs_atomic(
            &existing_dir.join(FIRST_RUN_AF_PREFS_FILE),
            &FirstRunAfPrefs {
                dismissed_path_line: Some("export PATH=\"/a:$PATH\"".to_string()),
            },
        )
        .unwrap();
        let existing_mode = fs::metadata(&existing_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(existing_mode, 0o755);

        let fresh_dir = root.join("fresh");
        save_prefs_atomic(
            &fresh_dir.join(FIRST_RUN_AF_PREFS_FILE),
            &FirstRunAfPrefs {
                dismissed_path_line: Some("export PATH=\"/b:$PATH\"".to_string()),
            },
        )
        .unwrap();
        let fresh_mode = fs::metadata(&fresh_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(fresh_mode, 0o700);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn state_root_failure_shows_error_without_false_scope_prompt() {
        let report = BundledAfSyncReport {
            state_root: None,
            current_bin_dir: None,
            tools_resolve_error: Some("state-root exited with 1".to_string()),
        };
        let state = FirstRunAfState::from_startup(None, Some(&report));
        let vis = state.visible_for_mode(false);
        assert!(vis.path_export_line.is_none());
        assert!(!vis.show_scope_init);
        assert_eq!(vis.tools_resolve_error, Some("state-root exited with 1"));
    }

    #[test]
    fn prefs_persistence_never_touches_shell_rc_files() {
        let root = temp_dir("no-shell-rc");
        let fake_home = root.join("home");
        let desk_home = fake_home.join(".agentflow-desk");
        let state_root = root.join("state");
        let current = state_root.join("install/current");
        fs::create_dir_all(&fake_home).unwrap();
        fs::create_dir_all(&desk_home).unwrap();
        fs::create_dir_all(&current).unwrap();
        let zshrc = fake_home.join(".zshrc");
        let bashrc = fake_home.join(".bashrc");
        fs::write(&zshrc, "export FOO=bar\n").unwrap();
        fs::write(&bashrc, "export BAZ=qux\n").unwrap();

        let report = BundledAfSyncReport {
            state_root: Some(state_root),
            current_bin_dir: Some(current),
            tools_resolve_error: None,
        };
        let prefs_path =
            resolve_prefs_path_from(None, Some(&desk_home), Some(fake_home.as_os_str()), true);
        let mut state = FirstRunAfState::from_startup(prefs_path, Some(&report));
        assert!(state.dismiss_path().unwrap());

        assert_eq!(fs::read_to_string(&zshrc).unwrap(), "export FOO=bar\n");
        assert_eq!(fs::read_to_string(&bashrc).unwrap(), "export BAZ=qux\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn banner_render_returns_none_when_remote_or_all_cleared() {
        let root = temp_dir("render-none");
        let state_root = root.join("state");
        let current = state_root.join("install/current");
        fs::create_dir_all(&current).unwrap();
        let report = BundledAfSyncReport {
            state_root: Some(state_root.clone()),
            current_bin_dir: Some(current),
            tools_resolve_error: None,
        };
        let mut state = FirstRunAfState::from_startup(None, Some(&report));
        let palette = ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
        let make_callbacks = || FirstRunAfCallbacks {
            on_copy_path: Box::new(|_, _| {}),
            on_dismiss_path: Box::new(|_| {}),
            on_copy_scope: Box::new(|_| {}),
            on_recheck_scope: Box::new(|_| {}),
            on_dismiss_error: Box::new(|_| {}),
        };
        assert!(
            render_first_run_af_banner(
                &state,
                true,
                NaraDisplayLang::Ko,
                palette,
                make_callbacks()
            )
            .is_none()
        );
        assert!(
            render_first_run_af_banner(
                &state,
                false,
                NaraDisplayLang::Ko,
                palette,
                make_callbacks()
            )
            .is_some()
        );
        assert!(state.dismiss_path().unwrap());
        write_scope_json(
            &state_root,
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
        );
        assert!(state.refresh_scope_status());
        assert!(
            render_first_run_af_banner(
                &state,
                false,
                NaraDisplayLang::Ko,
                palette,
                make_callbacks()
            )
            .is_none()
        );

        let _ = fs::remove_dir_all(&root);
    }
}
