use std::collections::HashMap;
use std::fs;
use std::io::{Error, ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, FixedOffset};
use desk_protocol::{Session, SessionSnapshot, SessionStatus, Turn, TurnStatus};
use gpui::prelude::*;
use gpui::{Div, Hsla, SharedString, div, px, rgb};

use crate::icons::{IconName, icon_svg};
use crate::project_home_starters::{
    PROJECT_PROBLEM_SESSION_ROW, ResumeSessionAction, ResumeSessionHint,
};
use crate::theme::{ThemePalette, component_size, radius, space, type_scale};
use crate::ui_components::render_toolbar_icon_button;

const HIDDEN_FILE: &str = "hidden-problems.json";
const HIDDEN_LIMIT: usize = 200;
const MAX_HIDDEN_FILE_BYTES: u64 = 64 * 1024;
const UNKNOWN_REASON: &str = "작업이 멈췄어요. 까닭은 이전 대화에서 확인해 주세요.";
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastTurnRead {
    session_id: String,
    updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastTurn {
    Fine,
    Failed {
        turn_id: String,
        code: Option<String>,
    },
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HiddenSave {
    pub path: PathBuf,
    pub epoch: u64,
    pub seq: u64,
    pub hidden: Vec<String>,
    pub hiding_key: Option<String>,
    pub request_connection: Option<u64>,
    pub request_project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub key: String,
    pub hint: ResumeSessionHint,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HideOutcome {
    Save(HiddenSave),
    Applied,
    Ignored,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Show(Problem),
    Ask(LastTurnRead),
    Nothing,
}

struct Conversation {
    id: String,
    project_id: Option<String>,
    title: String,
    status: SessionStatus,
    updated_at: String,
}

impl Conversation {
    fn moment(&self) -> (Option<DateTime<FixedOffset>>, &str) {
        (
            DateTime::parse_from_rfc3339(&self.updated_at).ok(),
            self.id.as_str(),
        )
    }

    fn read(&self) -> LastTurnRead {
        LastTurnRead {
            session_id: self.id.clone(),
            updated_at: self.updated_at.clone(),
        }
    }

    fn problem(&self, key: String, reason: &str) -> Problem {
        let title = if self.title.trim().is_empty() {
            "이전 문제 대화로 이동".to_string()
        } else {
            self.title.clone()
        };
        Problem {
            key,
            hint: ResumeSessionHint {
                session_id: self.id.clone(),
                title,
                subtitle: reason.to_string(),
            },
        }
    }
}

fn status_mark(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Waiting => "waiting",
        SessionStatus::Failed => "failed",
        _ => "",
    }
}

fn hidden_file_path(home: Option<&Path>) -> Option<PathBuf> {
    crate::cloud_targets::resolve_registry_path(home).map(|path| path.with_file_name(HIDDEN_FILE))
}

fn push_hidden_key(hidden: &mut Vec<String>, key: String) {
    if !hidden.contains(&key) {
        hidden.push(key);
    }
    let extra = hidden.len().saturating_sub(HIDDEN_LIMIT);
    hidden.drain(..extra);
}

#[cfg(unix)]
fn no_follow_flag() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "aarch64", target_arch = "arm")
    ))]
    {
        0o100000
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        not(any(target_arch = "aarch64", target_arch = "arm"))
    ))]
    {
        0o400000
    }
}

#[cfg(unix)]
fn non_block_flag() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0004
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        0o4000
    }
}

#[cfg(unix)]
fn node_id(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn node_id(_meta: &fs::Metadata) {}

#[cfg(unix)]
type NodeId = (u64, u64);

#[cfg(not(unix))]
type NodeId = ();

fn check_regular_dir(dir: &Path) -> std::io::Result<NodeId> {
    let meta = fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "hidden problems parent is not a regular directory",
        ));
    }
    Ok(node_id(&meta))
}

fn verify_same_dir(dir: &Path, expected: NodeId) -> std::io::Result<()> {
    let current = check_regular_dir(dir)?;
    if current != expected {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "hidden problems parent changed during access",
        ));
    }
    Ok(())
}

fn check_not_symlink_file_if_present(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "hidden problems path is not a regular file",
                ));
            }
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn remove_temp_if_same(parent: &Path, parent_id: NodeId, tmp: &Path, expected: NodeId) {
    if verify_same_dir(parent, parent_id).is_ok()
        && let Ok(meta) = fs::symlink_metadata(tmp)
        && !meta.file_type().is_symlink()
        && meta.file_type().is_file()
        && node_id(&meta) == expected
    {
        let _ = fs::remove_file(tmp);
    }
}

fn key_matches_current(key: &str, conversations: &[Conversation]) -> bool {
    match key.split_once('@') {
        Some((id, mark)) => conversations
            .iter()
            .find(|known| known.id == id)
            .is_none_or(|known| status_mark(known.status) == mark),
        None => true,
    }
}

pub(crate) fn read_hidden_file(path: &Path) -> std::io::Result<Vec<String>> {
    let parent_id = match path.parent() {
        Some(parent) => match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "hidden problems parent is not a regular directory",
                    ));
                }
                Some((parent, node_id(&meta)))
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        },
        None => None,
    };
    if !check_not_symlink_file_if_present(path)? {
        return Ok(Vec::new());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(no_follow_flag() | non_block_flag());
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "hidden problems path is not a regular file",
        ));
    }
    if let Some((parent, expected)) = parent_id {
        verify_same_dir(parent, expected)?;
    }
    let mut raw = Vec::new();
    file.take(MAX_HIDDEN_FILE_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_HIDDEN_FILE_BYTES {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "hidden problems file exceeds size limit",
        ));
    }
    let mut hidden: Vec<String> = serde_json::from_slice(&raw).unwrap_or_default();
    let extra = hidden.len().saturating_sub(HIDDEN_LIMIT);
    hidden.drain(..extra);
    Ok(hidden)
}

pub(crate) fn write_hidden_file_atomic(path: &Path, hidden: &[String]) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let parent_id = match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "hidden problems parent is not a regular directory",
                ));
            }
            node_id(&meta)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.recursive(true).create(parent)?;
            check_regular_dir(parent)?
        }
        Err(err) => return Err(err),
    };
    let _ = check_not_symlink_file_if_present(path)?;
    let payload = serde_json::to_vec(hidden)
        .map_err(|err| Error::new(ErrorKind::InvalidData, err.to_string()))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{HIDDEN_FILE}.{}.{nanos}.{seq}.tmp",
        std::process::id()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(no_follow_flag());
    }
    verify_same_dir(parent, parent_id)?;
    let mut file = options.open(&tmp)?;
    let tmp_meta = file.metadata()?;
    if !tmp_meta.file_type().is_file() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "hidden problems temp path is not a regular file",
        ));
    }
    let tmp_id = node_id(&tmp_meta);
    let result = (|| -> std::io::Result<()> {
        verify_same_dir(parent, parent_id)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        drop(file);
        verify_same_dir(parent, parent_id)?;
        let current_tmp = fs::symlink_metadata(&tmp)?;
        if current_tmp.file_type().is_symlink()
            || !current_tmp.file_type().is_file()
            || node_id(&current_tmp) != tmp_id
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "hidden problems temp file changed before rename",
            ));
        }
        let _ = check_not_symlink_file_if_present(path)?;
        fs::rename(&tmp, path)?;
        verify_same_dir(parent, parent_id)?;
        let published = fs::symlink_metadata(path)?;
        if published.file_type().is_symlink()
            || !published.file_type().is_file()
            || node_id(&published) != tmp_id
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "hidden problems published file changed after rename",
            ));
        }
        Ok(())
    })();
    if result.is_err() {
        remove_temp_if_same(parent, parent_id, &tmp, tmp_id);
    }
    result
}

#[derive(Default)]
pub(crate) struct PreviousProblems {
    off: bool,
    file: Option<PathBuf>,
    hidden: Vec<String>,
    loaded: bool,
    load_epoch: u64,
    saving: bool,
    hiding: bool,
    pending_hide_key: Option<String>,
    save_seq: u64,
    dirty: bool,
    conversations: Vec<Conversation>,
    answers: HashMap<String, (String, Option<LastTurn>)>,
}

impl PreviousProblems {
    pub(crate) fn new(home: Option<&Path>) -> Self {
        let file = hidden_file_path(home);
        let loaded = file.is_none();
        Self {
            off: desk_protocol::is_oncall_repro_disabled(),
            file,
            loaded,
            load_epoch: 1,
            ..Self::default()
        }
    }

    pub(crate) fn pending_load(&self) -> Option<(PathBuf, u64)> {
        (!self.loaded)
            .then(|| self.file.clone().map(|path| (path, self.load_epoch)))
            .flatten()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn begin_reload(&mut self, home: Option<&Path>) -> Option<(PathBuf, u64)> {
        self.load_epoch = self.load_epoch.saturating_add(1);
        self.file = hidden_file_path(home);
        self.hidden.clear();
        self.saving = false;
        self.hiding = false;
        self.pending_hide_key = None;
        self.dirty = false;
        self.loaded = self.file.is_none();
        self.pending_load()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub(crate) fn is_hiding(&self) -> bool {
        !self.loaded || self.saving
    }

    pub(crate) fn reset_connection(&mut self) {
        self.off = desk_protocol::is_oncall_repro_disabled();
        self.conversations.clear();
        self.answers.clear();
    }

    pub(crate) fn apply_loaded(
        &mut self,
        epoch: u64,
        result: Result<Vec<String>, ()>,
    ) -> Option<HiddenSave> {
        if epoch != self.load_epoch {
            return None;
        }
        self.loaded = true;
        let Ok(hidden) = result else {
            self.hidden.clear();
            return None;
        };
        self.hidden = hidden;
        self.prune_hidden()
    }

    pub(crate) fn remember<'a>(
        &mut self,
        sessions: impl Iterator<Item = (&'a Session, String)>,
    ) -> Option<HiddenSave> {
        self.conversations = sessions
            .filter(|(session, _)| {
                session.role != "orchestrator"
                    && session
                        .forked_from
                        .as_ref()
                        .and_then(|origin| origin.kind.as_deref())
                        != Some("side_chat")
            })
            .map(|(session, title)| Conversation {
                id: session.id.clone(),
                project_id: session.project_id.clone(),
                title,
                status: session.status,
                updated_at: session.updated_at.clone(),
            })
            .collect();
        let conversations = &self.conversations;
        self.answers.retain(|id, (updated_at, answer)| {
            *answer != Some(LastTurn::Unreadable)
                && conversations
                    .iter()
                    .any(|known| known.id == *id && known.updated_at == *updated_at)
        });
        if !self.loaded {
            return None;
        }
        self.prune_hidden()
    }

    fn prune_hidden(&mut self) -> Option<HiddenSave> {
        let before = self.hidden.len();
        let conversations = &self.conversations;
        self.hidden
            .retain(|key| key_matches_current(key, conversations));
        if self
            .pending_hide_key
            .as_deref()
            .is_some_and(|key| !key_matches_current(key, conversations))
        {
            self.pending_hide_key = None;
            self.dirty = true;
        }
        if self.hidden.len() == before {
            return None;
        }
        self.enqueue_save(self.hidden.clone(), None, None, None)
    }

    fn enqueue_save(
        &mut self,
        hidden: Vec<String>,
        hiding_key: Option<String>,
        request_connection: Option<u64>,
        request_project_id: Option<String>,
    ) -> Option<HiddenSave> {
        let path = self.file.clone()?;
        if self.saving {
            self.dirty = true;
            return None;
        }
        self.saving = true;
        self.hiding = hiding_key.is_some();
        self.pending_hide_key = hiding_key.clone();
        self.save_seq = self.save_seq.saturating_add(1);
        Some(HiddenSave {
            path,
            epoch: self.load_epoch,
            seq: self.save_seq,
            hidden,
            hiding_key,
            request_connection,
            request_project_id,
        })
    }

    pub(crate) fn forget(&mut self, session_id: &str) {
        self.conversations.retain(|known| known.id != session_id);
    }

    pub(crate) fn set_off(&mut self, off: bool) {
        self.off = off || desk_protocol::is_oncall_repro_disabled();
    }

    pub(crate) fn can_hide(&self) -> bool {
        !self.off && self.loaded
    }

    pub(crate) fn next(&self, project_id: &str, leading_session: Option<&str>) -> Next {
        let mut here: Vec<_> = self
            .conversations
            .iter()
            .filter(|known| {
                known.project_id.as_deref() == Some(project_id)
                    && Some(known.id.as_str()) != leading_session
            })
            .collect();
        here.sort_by(|left, right| right.moment().cmp(&left.moment()));
        let with = |status: SessionStatus| here.iter().filter(move |known| known.status == status);
        if self.off {
            return with(SessionStatus::Failed)
                .chain(with(SessionStatus::Waiting))
                .next()
                .map_or(Next::Nothing, |known| {
                    let reason = format!(
                        "문제 상태 · {}",
                        crate::task_pane::session_status_label(status_mark(known.status))
                    );
                    Next::Show(known.problem(known.id.clone(), &reason))
                });
        }
        if !self.loaded {
            return Next::Nothing;
        }
        let latest = here
            .first()
            .filter(|known| known.status == SessionStatus::Idle);
        for known in with(SessionStatus::Failed)
            .chain(with(SessionStatus::Waiting))
            .chain(latest)
        {
            if let Some(next) = self.check(known) {
                return next;
            }
        }
        Next::Nothing
    }

    fn check(&self, known: &Conversation) -> Option<Next> {
        let marker = format!("{}@{}", known.id, status_mark(known.status));
        if known.status == SessionStatus::Failed && self.hidden.contains(&marker) {
            return None;
        }
        let (key, reason) = if known.status == SessionStatus::Waiting {
            (marker, "확인을 기다리고 있어요")
        } else {
            match self.answers.get(&known.id) {
                None => return Some(Next::Ask(known.read())),
                Some((_, None)) => return Some(Next::Nothing),
                Some((_, Some(LastTurn::Failed { turn_id, code }))) => {
                    (turn_id.clone(), reason_line(code.as_deref()))
                }
                Some(_) if known.status == SessionStatus::Failed => (marker, UNKNOWN_REASON),
                Some(_) => return None,
            }
        };
        (!self.hidden.contains(&key)).then(|| Next::Show(known.problem(key, reason)))
    }

    pub(crate) fn asked(&mut self, read: &LastTurnRead) {
        self.answers
            .insert(read.session_id.clone(), (read.updated_at.clone(), None));
    }

    pub(crate) fn answered(&mut self, read: LastTurnRead, answer: LastTurn) {
        if let Some((updated_at, slot)) = self.answers.get_mut(&read.session_id)
            && *updated_at == read.updated_at
        {
            *slot = Some(answer);
        }
    }

    pub(crate) fn begin_hide(
        &mut self,
        key: String,
        connection: u64,
        project_id: Option<String>,
    ) -> HideOutcome {
        if !self.loaded || self.saving {
            return HideOutcome::Ignored;
        }
        if self.file.is_none() {
            push_hidden_key(&mut self.hidden, key);
            return HideOutcome::Applied;
        }
        let mut next = self.hidden.clone();
        push_hidden_key(&mut next, key.clone());
        match self.enqueue_save(next, Some(key), Some(connection), project_id) {
            Some(save) => HideOutcome::Save(save),
            None => HideOutcome::Ignored,
        }
    }

    pub(crate) fn finish_save(
        &mut self,
        epoch: u64,
        seq: u64,
        hiding_key: Option<String>,
        ok: bool,
    ) -> (bool, Option<HiddenSave>) {
        if epoch != self.load_epoch || seq != self.save_seq {
            return (false, None);
        }
        self.saving = false;
        let was_hide = std::mem::take(&mut self.hiding);
        let pending_hide = self.pending_hide_key.take();
        if !ok {
            self.dirty = false;
            return (was_hide, None);
        }
        if let Some(key) = hiding_key {
            if pending_hide.as_deref() == Some(key.as_str())
                && key_matches_current(&key, &self.conversations)
            {
                push_hidden_key(&mut self.hidden, key);
            } else {
                self.dirty = true;
            }
        }
        let follow_up = if self.dirty {
            self.dirty = false;
            self.enqueue_save(self.hidden.clone(), None, None, None)
        } else {
            None
        };
        (was_hide, follow_up)
    }
}

impl LastTurnRead {
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }
}

pub(crate) fn last_turn(snapshot: &SessionSnapshot) -> LastTurn {
    let root = snapshot
        .session
        .root_thread_id
        .as_deref()
        .filter(|id| !id.is_empty());
    let order = |turn: &&Turn| {
        (
            turn.row_id,
            DateTime::parse_from_rfc3339(&turn.started_at).ok(),
        )
    };
    let latest = snapshot
        .turns
        .iter()
        .filter(|turn| root.is_none_or(|id| turn.thread_id == id))
        .max_by_key(order);
    match latest {
        Some(turn) if turn.status == TurnStatus::Failed => LastTurn::Failed {
            turn_id: turn.id.clone(),
            code: turn.error.as_ref().and_then(|error| error.code.clone()),
        },
        _ => LastTurn::Fine,
    }
}

fn reason_line(code: Option<&str>) -> &'static str {
    match code.map(str::trim).unwrap_or_default() {
        "auth_required" => "로그인이나 키를 확인해야 해서 작업이 멈췄어요",
        "usage_limit_reached" => "사용 한도에 도달해 작업이 멈췄어요",
        "account_unavailable" => "연결한 계정을 쓸 수 없어 작업이 멈췄어요",
        "account_login_required" => "계정 로그인이 필요해 작업이 멈췄어요",
        "account_identity_unverified" => "계정 신원을 확인하지 못해 작업이 멈췄어요",
        "context_full" => "대화가 너무 길어져 작업이 멈췄어요",
        "turn_timeout" | "cli_startup_timeout" => "응답이 너무 늦어 작업이 멈췄어요",
        "worktree_missing" | "invalid_session_cwd" => "작업 폴더를 찾지 못해 작업이 멈췄어요",
        "model_not_found" | "unsupported_model" | "model_not_allowed" => {
            "고른 모델을 쓸 수 없어 작업이 멈췄어요"
        }
        _ => UNKNOWN_REASON,
    }
}

pub(crate) fn render_problem_card(
    hint: &ResumeSessionHint,
    palette: &'static ThemePalette,
    on_open: ResumeSessionAction,
    on_hide: Option<ResumeSessionAction>,
    hide_busy: bool,
) -> Div {
    let opened = hint.session_id.clone();
    let hidden = hint.session_id.clone();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .pr(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .child(
            div()
                .id(PROJECT_PROBLEM_SESSION_ROW.id)
                .tab_index(PROJECT_PROBLEM_SESSION_ROW.tab_index)
                .focus(|s| s.bg(rgb(palette.s2)))
                .hover(|s| s.bg(rgb(palette.s2)))
                .flex_1()
                .min_w(px(0.))
                .px(px(space::S3_5U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .on_click(move |_, window, cx| on_open(opened.clone(), window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .truncate()
                                .child(SharedString::from(hint.title.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg2))
                                .child(SharedString::from(hint.subtitle.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child("이전 대화 열기")
                        .child(icon_svg(
                            IconName::ChevronRight,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                ),
        )
        .when_some(on_hide, |card, on_hide| {
            card.child(
                render_toolbar_icon_button(
                    "project-problem-hide",
                    IconName::Close,
                    "이 문제 숨기기",
                    palette,
                )
                .when(hide_busy, |button| button.cursor_default())
                .when(!hide_busy, |button| {
                    button.on_click(move |_, window, cx| on_hide(hidden.clone(), window, cx))
                }),
            )
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PROJECT: &str = "project";

    fn session(id: &str, status: &str, minute: u32) -> Session {
        serde_json::from_value(json!({
            "id": id, "projectId": PROJECT, "role": "pm", "status": status,
            "updatedAt": format!("2026-12-23T05:{minute:02}:00.123456+00:00"),
        }))
        .expect("session")
    }

    fn problems(sessions: &[Session]) -> PreviousProblems {
        let mut problems = PreviousProblems::new(None);
        problems.file = None;
        problems.loaded = true;
        remember(&mut problems, sessions);
        problems
    }

    fn load_from_disk(home: &Path) -> PreviousProblems {
        let mut problems = PreviousProblems::new(Some(home));
        if let Some((path, epoch)) = problems.pending_load() {
            let loaded = read_hidden_file(&path).map_err(|_| ());
            let _ = problems.apply_loaded(epoch, loaded);
        }
        problems
    }

    fn hide_sync(problems: &mut PreviousProblems, key: String) -> std::io::Result<()> {
        let HideOutcome::Save(save) = problems.begin_hide(key, 1, Some(PROJECT.to_string())) else {
            return Ok(());
        };
        let written = write_hidden_file_atomic(&save.path, &save.hidden);
        let (_, _) = problems.finish_save(save.epoch, save.seq, save.hiding_key, written.is_ok());
        written
    }

    fn remember(problems: &mut PreviousProblems, sessions: &[Session]) {
        if let Some(save) =
            problems.remember(sessions.iter().map(|known| (known, known.id.clone())))
        {
            let ok = write_hidden_file_atomic(&save.path, &save.hidden).is_ok();
            let _ = problems.finish_save(save.epoch, save.seq, save.hiding_key, ok);
        }
    }

    fn failed(turn_id: &str, code: Option<&str>) -> LastTurn {
        LastTurn::Failed {
            turn_id: turn_id.to_string(),
            code: code.map(str::to_string),
        }
    }

    fn answer(problems: &mut PreviousProblems, id: &str, answer: LastTurn) {
        let Next::Ask(read) = problems.next(PROJECT, None) else {
            panic!("nothing was asked");
        };
        assert_eq!(read.session_id(), id);
        problems.asked(&read);
        assert_eq!(problems.next(PROJECT, None), Next::Nothing);
        problems.answered(read, answer);
    }

    fn shown(problems: &PreviousProblems) -> Option<(String, String)> {
        match problems.next(PROJECT, None) {
            Next::Show(problem) => Some((problem.hint.session_id, problem.hint.subtitle)),
            Next::Ask(read) => panic!("asked again: {read:?}"),
            Next::Nothing => None,
        }
    }

    #[test]
    fn different_failures_read_differently_and_an_unknown_one_stays_general() {
        for (code, words) in [
            (
                Some("auth_required"),
                "로그인이나 키를 확인해야 해서 작업이 멈췄어요",
            ),
            (
                Some("usage_limit_reached"),
                "사용 한도에 도달해 작업이 멈췄어요",
            ),
            (Some("a_new_code"), UNKNOWN_REASON),
            (None, UNKNOWN_REASON),
        ] {
            let mut problems = problems(&[session("one", "idle", 1)]);
            answer(&mut problems, "one", failed("turn", code));
            assert_eq!(shown(&problems), Some(("one".into(), words.into())));
        }
    }

    #[test]
    fn only_the_latest_quiet_conversation_is_read() {
        let mut quiet = problems(&[session("old", "idle", 1), session("new", "idle", 9)]);
        answer(&mut quiet, "new", LastTurn::Fine);
        assert_eq!(shown(&quiet), None);

        let busy = problems(&[session("old", "idle", 1), session("new", "running", 9)]);
        assert_eq!(shown(&busy), None);

        let unknown = problems(&[session("new", "a_new_status", 9)]);
        assert_eq!(shown(&unknown), None);

        let elsewhere = problems(&[session("one", "idle", 1)]);
        assert_eq!(elsewhere.next("another", None), Next::Nothing);
        assert_eq!(elsewhere.next(PROJECT, Some("one")), Next::Nothing);
    }

    #[test]
    fn a_waiting_conversation_and_a_failed_one_without_a_reason_never_show_the_raw_status() {
        let waiting = problems(&[session("one", "waiting", 1)]);
        assert_eq!(
            shown(&waiting),
            Some(("one".into(), "확인을 기다리고 있어요".into()))
        );
        for turn in [LastTurn::Fine, LastTurn::Unreadable] {
            let mut stopped = problems(&[session("one", "failed", 1)]);
            answer(&mut stopped, "one", turn);
            assert_eq!(shown(&stopped), Some(("one".into(), UNKNOWN_REASON.into())));
        }
    }

    #[test]
    fn a_side_chat_neither_covers_nor_becomes_the_earlier_problem() {
        let side: Session = serde_json::from_value(json!({
            "id": "side", "projectId": PROJECT, "role": "agent", "status": "idle",
            "updatedAt": "2026-12-23T05:09:00+00:00",
            "forkedFrom": {"kind": "side_chat", "sessionId": "one"},
        }))
        .expect("side chat");
        let mut problems = problems(&[session("one", "idle", 1), side.clone()]);
        answer(&mut problems, "one", failed("turn", None));
        assert_eq!(
            shown(&problems),
            Some(("one".into(), UNKNOWN_REASON.into()))
        );
        let waiting = Session {
            status: SessionStatus::Waiting,
            ..side
        };
        remember(&mut problems, &[waiting]);
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn a_hidden_status_problem_survives_a_rename_and_returns_after_it_was_solved() {
        let mut problems = problems(&[session("one", "waiting", 1)]);
        let Next::Show(problem) = problems.next(PROJECT, None) else {
            panic!("no card");
        };
        hide_sync(&mut problems, problem.key).expect("hide");
        remember(&mut problems, &[session("one", "waiting", 2)]);
        assert_eq!(shown(&problems), None);
        remember(&mut problems, &[session("one", "running", 3)]);
        remember(&mut problems, &[session("one", "waiting", 4)]);
        assert!(shown(&problems).is_some());
    }

    #[test]
    fn switched_off_it_only_names_the_status_and_reads_nothing() {
        let mut problems = problems(&[session("old", "waiting", 1), session("new", "failed", 2)]);
        problems.set_off(true);
        assert!(!problems.can_hide());
        assert_eq!(
            shown(&problems),
            Some(("new".into(), "문제 상태 · 오류".into()))
        );
        remember(&mut problems, &[session("one", "idle", 3)]);
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn a_hidden_problem_stays_hidden_until_another_one_happens() {
        let home = std::env::temp_dir().join(format!("af-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let mut first = load_from_disk(&home);
        remember(&mut first, &[session("one", "idle", 1)]);
        answer(&mut first, "one", failed("turn-1", None));
        hide_sync(&mut first, "turn-1".to_string()).expect("hide");
        assert_eq!(shown(&first), None);

        let mut again = load_from_disk(&home);
        remember(&mut again, &[session("one", "idle", 2)]);
        answer(&mut again, "one", failed("turn-1", None));
        assert_eq!(shown(&again), None);

        remember(&mut again, &[session("one", "idle", 3)]);
        answer(&mut again, "one", failed("turn-2", None));
        assert_eq!(shown(&again), Some(("one".into(), UNKNOWN_REASON.into())));

        for turn in 0..HIDDEN_LIMIT {
            hide_sync(&mut again, format!("later-{turn}")).expect("hide");
        }
        let kept = load_from_disk(&home).hidden;
        assert_eq!(kept.len(), HIDDEN_LIMIT);
        assert!(!kept.contains(&"turn-1".to_string()));
        fs::remove_dir_all(&home).expect("clean up");
    }

    #[test]
    fn duplicate_hide_is_ignored_while_save_is_in_flight() {
        let home = std::env::temp_dir().join(format!("af-hidden-busy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let mut unloaded = PreviousProblems::new(Some(&home));
        assert!(unloaded.is_hiding());
        assert_eq!(
            unloaded.begin_hide("turn-1".to_string(), 1, Some(PROJECT.to_string())),
            HideOutcome::Ignored
        );
        let mut problems = load_from_disk(&home);
        let HideOutcome::Save(save) =
            problems.begin_hide("turn-1".to_string(), 1, Some(PROJECT.to_string()))
        else {
            panic!("expected save");
        };
        assert!(problems.is_hiding());
        assert_eq!(
            problems.begin_hide("turn-1".to_string(), 1, Some(PROJECT.to_string())),
            HideOutcome::Ignored
        );
        let (was_hide, follow_up) =
            problems.finish_save(save.epoch, save.seq, save.hiding_key, true);
        assert!(was_hide);
        assert!(follow_up.is_none());
        assert!(!problems.is_hiding());
        assert_eq!(problems.hidden, vec!["turn-1".to_string()]);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn busy_guard_blocks_hide_during_prune_save_and_drops_stale_in_flight_hide() {
        let home = std::env::temp_dir().join(format!("af-hidden-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let mut problems = load_from_disk(&home);
        remember(&mut problems, &[session("one", "waiting", 1)]);
        let HideOutcome::Save(hide_save) =
            problems.begin_hide("one@waiting".to_string(), 1, Some(PROJECT.to_string()))
        else {
            panic!("expected hide save");
        };
        assert!(problems.is_hiding());
        assert!(
            problems
                .remember(
                    [session("one", "running", 2)]
                        .iter()
                        .map(|s| (s, s.id.clone()))
                )
                .is_none()
        );
        write_hidden_file_atomic(&hide_save.path, &hide_save.hidden).expect("write stale hide");
        let (was_hide, follow_up) =
            problems.finish_save(hide_save.epoch, hide_save.seq, hide_save.hiding_key, true);
        assert!(was_hide);
        assert!(!problems.hidden.contains(&"one@waiting".to_string()));
        let follow_up = follow_up.expect("expected follow-up prune save");
        assert!(follow_up.hidden.is_empty());
        assert!(problems.is_hiding());
        assert_eq!(
            problems.begin_hide("one@waiting".to_string(), 1, Some(PROJECT.to_string())),
            HideOutcome::Ignored
        );
        write_hidden_file_atomic(&follow_up.path, &follow_up.hidden).expect("write follow-up");
        let (follow_was_hide, next) =
            problems.finish_save(follow_up.epoch, follow_up.seq, follow_up.hiding_key, true);
        assert!(!follow_was_hide);
        assert!(next.is_none());
        assert!(!problems.is_hiding());
        assert!(read_hidden_file(&follow_up.path).expect("read").is_empty());
        remember(&mut problems, &[session("one", "waiting", 3)]);
        assert!(shown(&problems).is_some());
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_target_and_parent_are_rejected() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("af-hidden-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let real_dir = root.join("real");
        let target = root.join("target.json");
        let link_file = real_dir.join(HIDDEN_FILE);
        let link_dir = root.join("linked-home");
        fs::create_dir_all(&real_dir).expect("mkdir");
        fs::write(&target, "[]").expect("write target");
        symlink(&target, &link_file).expect("symlink file");
        symlink(&real_dir, &link_dir).expect("symlink dir");

        assert!(read_hidden_file(&link_file).is_err());
        assert!(write_hidden_file_atomic(&link_file, &["turn-1".to_string()]).is_err());
        assert!(read_hidden_file(&link_dir.join(HIDDEN_FILE)).is_err());
        assert!(
            write_hidden_file_atomic(&link_dir.join(HIDDEN_FILE), &["turn-1".to_string()]).is_err()
        );
        assert_eq!(fs::read_to_string(&target).expect("read target"), "[]");

        fs::remove_dir_all(&root).expect("clean up");
    }

    #[cfg(unix)]
    #[test]
    fn fifo_path_is_rejected_without_blocking() {
        let root = std::env::temp_dir().join(format!("af-hidden-fifo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        let fifo = root.join(HIDDEN_FILE);
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success());

        assert!(read_hidden_file(&fifo).is_err());
        assert!(write_hidden_file_atomic(&fifo, &["turn-1".to_string()]).is_err());

        fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn a_lower_priority_problem_waits_for_an_earlier_read_in_flight() {
        let mut problems = problems(&[
            session("failed-a", "failed", 2),
            session("failed-c", "failed", 1),
            session("waiting-b", "waiting", 3),
        ]);
        let Next::Ask(read) = problems.next(PROJECT, None) else {
            panic!("failed-a was not asked");
        };
        assert_eq!(read.session_id(), "failed-a");
        problems.asked(&read);
        assert_eq!(problems.next(PROJECT, None), Next::Nothing);
        hide_sync(&mut problems, "turn-a".to_string()).expect("hide");
        problems.answered(read, failed("turn-a", None));
        answer(&mut problems, "failed-c", failed("turn-c", None));
        hide_sync(&mut problems, "turn-c".to_string()).expect("hide");
        assert_eq!(
            shown(&problems),
            Some(("waiting-b".into(), "확인을 기다리고 있어요".into()))
        );
    }

    #[test]
    fn an_unseen_provider_without_login_uses_the_same_plain_words() {
        let unseen = |id: &str, status: &str| -> Session {
            serde_json::from_value(json!({
                "id": id, "projectId": PROJECT, "role": "pm",
                "provider": "my-local-llm", "status": status,
                "updatedAt": "2026-12-23T05:01:00+00:00",
            }))
            .expect("unseen provider session")
        };
        let mut problems_idle = problems(&[unseen("local", "idle")]);
        answer(&mut problems_idle, "local", failed("local-turn", None));
        assert_eq!(
            shown(&problems_idle),
            Some(("local".into(), UNKNOWN_REASON.into()))
        );
        remember(&mut problems_idle, &[unseen("local", "waiting")]);
        assert_eq!(
            shown(&problems_idle),
            Some(("local".into(), "확인을 기다리고 있어요".into()))
        );
        let mut failed_local = problems(&[unseen("local", "failed")]);
        answer(&mut failed_local, "local", LastTurn::Fine);
        assert_eq!(
            shown(&failed_local),
            Some(("local".into(), UNKNOWN_REASON.into()))
        );
    }

    #[test]
    fn a_failed_read_is_tried_again_and_a_late_answer_is_dropped() {
        let mut problems = problems(&[session("one", "idle", 1)]);
        answer(&mut problems, "one", LastTurn::Unreadable);
        assert_eq!(shown(&problems), None);
        remember(&mut problems, &[session("one", "idle", 1)]);
        let Next::Ask(late) = problems.next(PROJECT, None) else {
            panic!("the read was not tried again");
        };
        problems.asked(&late);
        remember(&mut problems, &[session("one", "idle", 2)]);
        answer(&mut problems, "one", LastTurn::Fine);
        problems.answered(late, failed("turn", None));
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn the_last_turn_of_the_main_thread_decides() {
        let turn = |id: &str, thread: &str, status: &str, minute: u32| {
            json!({
                "id": id, "threadId": thread, "sessionId": "one", "status": status,
                "startedAt": format!("2026-12-23T05:{minute:02}:00+00:00"),
                "error": {"code": "auth_required", "message": "raw text"},
            })
        };
        let read = |turns: Vec<serde_json::Value>| {
            let snapshot = serde_json::from_value(json!({
                "seq": 1,
                "session": {"id": "one", "status": "idle", "rootThreadId": "main"},
                "turns": turns,
            }))
            .expect("snapshot");
            last_turn(&snapshot)
        };
        assert_eq!(
            read(vec![
                turn("new", "main", "failed", 5),
                turn("old", "main", "completed", 1),
                turn("side", "helper", "completed", 9),
            ]),
            failed("new", Some("auth_required"))
        );
        for status in ["completed", "running", "interrupted", "a_new_status"] {
            assert_eq!(read(vec![turn("new", "main", status, 5)]), LastTurn::Fine);
        }
        assert_eq!(read(Vec::new()), LastTurn::Fine);
    }
}
