use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const TURN_BOOKMARKS_FILE: &str = "turn-bookmarks-v1.json";
pub const BOOKMARK_FORMAT_VERSION: u32 = 1;
const DESK_STATE_DIR_ENV: &str = "AGENTFLOW_DESK_STATE_DIR";

static BOOKMARK_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BookmarkScope {
    #[serde(rename_all = "camelCase")]
    Session {
        session_id: String,
        thread_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Bot {
        bot_id: String,
        conversation_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BookmarkTarget {
    #[serde(rename_all = "camelCase")]
    Turn { turn_id: String },
    #[serde(rename_all = "camelCase")]
    Message { message_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnBookmarkRecord {
    pub version: u32,
    pub profile_id: String,
    pub scope: BookmarkScope,
    pub target: BookmarkTarget,
    pub saved_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnBookmarkFile {
    version: u32,
    #[serde(default)]
    records: Vec<TurnBookmarkRecord>,
}

impl Default for TurnBookmarkFile {
    fn default() -> Self {
        Self {
            version: BOOKMARK_FORMAT_VERSION,
            records: Vec::new(),
        }
    }
}

pub fn opaque_profile_id_from_scope(raw_scope: &str) -> Option<String> {
    let trimmed = raw_scope.trim();
    if trimmed.is_empty() {
        return None;
    }
    let input = format!("turn-bookmarks-v1:{trimmed}");
    let hex = desk_protocol::sha256_hex(input.as_bytes());
    Some(format!("p-{}", &hex[..24]))
}

pub fn bookmark_key(profile_id: &str, scope: &BookmarkScope, target: &BookmarkTarget) -> String {
    let parts: Vec<&str> = match (scope, target) {
        (
            BookmarkScope::Session {
                session_id,
                thread_id,
            },
            BookmarkTarget::Turn { turn_id },
        ) => vec![
            profile_id, "session", session_id, thread_id, "turn", turn_id,
        ],
        (
            BookmarkScope::Session {
                session_id,
                thread_id,
            },
            BookmarkTarget::Message { message_id },
        ) => vec![
            profile_id, "session", session_id, thread_id, "message", message_id,
        ],
        (
            BookmarkScope::Bot {
                bot_id,
                conversation_id,
            },
            BookmarkTarget::Turn { turn_id },
        ) => vec![profile_id, "bot", bot_id, conversation_id, "turn", turn_id],
        (
            BookmarkScope::Bot {
                bot_id,
                conversation_id,
            },
            BookmarkTarget::Message { message_id },
        ) => vec![
            profile_id,
            "bot",
            bot_id,
            conversation_id,
            "message",
            message_id,
        ],
    };
    serde_json::to_string(&parts).unwrap_or_default()
}

pub fn resolve_bookmarks_path_from(
    state_dir_env: Option<&OsStr>,
    explicit_home: Option<&Path>,
    home_env: Option<&OsStr>,
    allow_default_home: bool,
) -> Option<PathBuf> {
    let trim_os = |raw: Option<&OsStr>| -> Option<PathBuf> {
        let value = raw?;
        if value.is_empty() {
            return None;
        }
        if let Some(text) = value.to_str() {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            return Some(PathBuf::from(trimmed));
        }
        Some(PathBuf::from(value))
    };
    if let Some(home) = explicit_home.filter(|p| !p.as_os_str().is_empty()) {
        return Some(home.join(TURN_BOOKMARKS_FILE));
    }
    if let Some(state_dir) = trim_os(state_dir_env) {
        return Some(state_dir.join(TURN_BOOKMARKS_FILE));
    }
    if !allow_default_home {
        return None;
    }
    let user_home = trim_os(home_env)?;
    Some(user_home.join(".agentflow-desk").join(TURN_BOOKMARKS_FILE))
}

pub fn resolve_bookmarks_path(explicit_home: Option<&Path>) -> Option<PathBuf> {
    resolve_bookmarks_path_from(
        std::env::var_os(DESK_STATE_DIR_ENV).as_deref(),
        explicit_home,
        std::env::var_os("HOME").as_deref(),
        !cfg!(any(test, feature = "test-support")),
    )
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn atomic_write_json(path: &Path, file: &TurnBookmarkFile) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = BOOKMARK_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = parent.join(format!(".{TURN_BOOKMARKS_FILE}.{pid}.{seq}.tmp"));
    let payload = serde_json::to_vec_pretty(file)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    if let Err(err) = std::fs::write(&tmp_path, payload) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkToggleOutcome {
    Saved { saved_at_ms: u64 },
    Removed,
    Locked,
}

#[derive(Debug, Clone, Default)]
pub struct TurnBookmarkStore {
    path: Option<PathBuf>,
    active_profile_id: Option<String>,
    records_by_key: BTreeMap<String, TurnBookmarkRecord>,
    in_flight_keys: HashSet<String>,
    read_only_unknown_version: bool,
}

impl TurnBookmarkStore {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut store = Self {
            path,
            active_profile_id: None,
            records_by_key: BTreeMap::new(),
            in_flight_keys: HashSet::new(),
            read_only_unknown_version: false,
        };
        store.reload_from_disk();
        store
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn set_active_profile_id(&mut self, profile_id: Option<String>) -> bool {
        let next = profile_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        if self.active_profile_id == next {
            return false;
        }
        self.active_profile_id = next;
        self.in_flight_keys.clear();
        true
    }

    pub fn reload_from_disk(&mut self) {
        self.read_only_unknown_version = false;
        self.records_by_key.clear();
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as u32;
        if version > BOOKMARK_FORMAT_VERSION {
            self.read_only_unknown_version = true;
            return;
        }
        let Ok(parsed) = serde_json::from_value::<TurnBookmarkFile>(value) else {
            return;
        };
        for record in parsed.records {
            if record.version > BOOKMARK_FORMAT_VERSION {
                self.read_only_unknown_version = true;
                self.records_by_key.clear();
                return;
            }
            if record.profile_id.trim().is_empty() {
                continue;
            }
            let key = bookmark_key(&record.profile_id, &record.scope, &record.target);
            self.records_by_key.insert(key, record);
        }
    }

    fn persist_current(&self) -> std::io::Result<()> {
        if self.read_only_unknown_version {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unsupported bookmark format version",
            ));
        }
        let Some(path) = self.path.as_deref() else {
            return Ok(());
        };
        let file = TurnBookmarkFile {
            version: BOOKMARK_FORMAT_VERSION,
            records: self.records_by_key.values().cloned().collect(),
        };
        atomic_write_json(path, &file)
    }

    pub fn saved_at_ms(&self, scope: &BookmarkScope, target: &BookmarkTarget) -> Option<u64> {
        let profile = self.active_profile_id.as_deref()?;
        let key = bookmark_key(profile, scope, target);
        self.records_by_key.get(&key).map(|r| r.saved_at_ms)
    }

    pub fn toggle(
        &mut self,
        scope: BookmarkScope,
        target: BookmarkTarget,
    ) -> std::io::Result<BookmarkToggleOutcome> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(BookmarkToggleOutcome::Locked);
        };
        if self.read_only_unknown_version {
            return Ok(BookmarkToggleOutcome::Locked);
        }
        let key = bookmark_key(&profile_id, &scope, &target);
        if !self.in_flight_keys.insert(key.clone()) {
            return Ok(BookmarkToggleOutcome::Locked);
        }
        let result = if let Some(prev) = self.records_by_key.remove(&key) {
            match self.persist_current() {
                Ok(()) => Ok(BookmarkToggleOutcome::Removed),
                Err(err) => {
                    self.records_by_key.insert(key.clone(), prev);
                    Err(err)
                }
            }
        } else {
            let saved_at_ms = now_epoch_ms();
            let record = TurnBookmarkRecord {
                version: BOOKMARK_FORMAT_VERSION,
                profile_id,
                scope,
                target,
                saved_at_ms,
            };
            self.records_by_key.insert(key.clone(), record);
            match self.persist_current() {
                Ok(()) => Ok(BookmarkToggleOutcome::Saved { saved_at_ms }),
                Err(err) => {
                    self.records_by_key.remove(&key);
                    Err(err)
                }
            }
        };
        self.in_flight_keys.remove(&key);
        result
    }

    pub fn upgrade_message_to_turn(
        &mut self,
        scope: &BookmarkScope,
        message_id: &str,
        turn_id: &str,
    ) -> std::io::Result<bool> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(false);
        };
        if self.read_only_unknown_version {
            return Ok(false);
        }
        let old_target = BookmarkTarget::Message {
            message_id: message_id.to_string(),
        };
        let old_key = bookmark_key(&profile_id, scope, &old_target);
        let Some(old_record) = self.records_by_key.remove(&old_key) else {
            return Ok(false);
        };
        let new_target = BookmarkTarget::Turn {
            turn_id: turn_id.to_string(),
        };
        let new_key = bookmark_key(&profile_id, scope, &new_target);
        let replaced = self.records_by_key.insert(
            new_key.clone(),
            TurnBookmarkRecord {
                version: BOOKMARK_FORMAT_VERSION,
                profile_id,
                scope: scope.clone(),
                target: new_target,
                saved_at_ms: old_record.saved_at_ms,
            },
        );
        if let Err(err) = self.persist_current() {
            match replaced {
                Some(prev) => {
                    self.records_by_key.insert(new_key, prev);
                }
                None => {
                    self.records_by_key.remove(&new_key);
                }
            }
            self.records_by_key.insert(old_key, old_record);
            return Err(err);
        }
        Ok(true)
    }

    pub fn remove_session(&mut self, session_id: &str) -> std::io::Result<usize> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(0);
        };
        self.remove_matching(|rec| {
            rec.profile_id == profile_id
                && matches!(
                    &rec.scope,
                    BookmarkScope::Session { session_id: sid, .. } if sid == session_id
                )
        })
    }

    pub fn remove_bot(&mut self, bot_id: &str) -> std::io::Result<usize> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(0);
        };
        self.remove_matching(|rec| {
            rec.profile_id == profile_id
                && matches!(
                    &rec.scope,
                    BookmarkScope::Bot { bot_id: bid, .. } if bid == bot_id
                )
        })
    }

    fn remove_matching<F>(&mut self, mut predicate: F) -> std::io::Result<usize>
    where
        F: FnMut(&TurnBookmarkRecord) -> bool,
    {
        if self.read_only_unknown_version {
            return Ok(0);
        }
        let keys: Vec<String> = self
            .records_by_key
            .iter()
            .filter(|(_, rec)| predicate(rec))
            .map(|(k, _)| k.clone())
            .collect();
        if keys.is_empty() {
            return Ok(0);
        }
        let mut removed = Vec::with_capacity(keys.len());
        for key in &keys {
            self.in_flight_keys.remove(key);
            if let Some(rec) = self.records_by_key.remove(key) {
                removed.push((key.clone(), rec));
            }
        }
        if let Err(err) = self.persist_current() {
            for (k, rec) in removed {
                self.records_by_key.insert(k, rec);
            }
            return Err(err);
        }
        Ok(removed.len())
    }
}

#[derive(Clone, Default)]
pub struct TurnBookmarkHandle(Arc<Mutex<TurnBookmarkStore>>);

impl TurnBookmarkHandle {
    pub fn open(path: Option<PathBuf>) -> Self {
        Self(Arc::new(Mutex::new(TurnBookmarkStore::open(path))))
    }

    pub fn in_memory() -> Self {
        Self(Arc::new(Mutex::new(TurnBookmarkStore::in_memory())))
    }

    pub fn set_active_profile_id(&self, profile_id: Option<String>) -> bool {
        self.0
            .lock()
            .expect("turn bookmark store")
            .set_active_profile_id(profile_id)
    }

    pub fn saved_at_ms(&self, scope: &BookmarkScope, target: &BookmarkTarget) -> Option<u64> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .saved_at_ms(scope, target)
    }

    pub fn toggle(
        &self,
        scope: BookmarkScope,
        target: BookmarkTarget,
    ) -> std::io::Result<BookmarkToggleOutcome> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .toggle(scope, target)
    }

    pub fn upgrade_message_to_turn(
        &self,
        scope: &BookmarkScope,
        message_id: &str,
        turn_id: &str,
    ) -> std::io::Result<bool> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .upgrade_message_to_turn(scope, message_id, turn_id)
    }

    pub fn remove_session(&self, session_id: &str) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .remove_session(session_id)
    }

    pub fn remove_bot(&self, bot_id: &str) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .remove_bot(bot_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestTempDir(PathBuf);

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_bookmarks_path(label: &str) -> (TestTempDir, PathBuf) {
        let seq = BOOKMARK_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-turn-bookmarks-test-{}-{}-{label}-{seq}",
            std::process::id(),
            now_epoch_ms()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join(format!("{label}-{TURN_BOOKMARKS_FILE}"));
        (TestTempDir(dir), path)
    }

    #[test]
    fn key_serialization_prevents_delimiter_collisions() {
        let a = bookmark_key(
            "p1",
            &BookmarkScope::Session {
                session_id: "a/b".to_string(),
                thread_id: "c".to_string(),
            },
            &BookmarkTarget::Turn {
                turn_id: "t1".to_string(),
            },
        );
        let b = bookmark_key(
            "p1",
            &BookmarkScope::Session {
                session_id: "a".to_string(),
                thread_id: "b/c".to_string(),
            },
            &BookmarkTarget::Turn {
                turn_id: "t1".to_string(),
            },
        );
        assert_ne!(a, b);
    }

    #[test]
    fn atomic_persistence_profile_isolation_and_delete_cleanup() {
        let (_dir, path) = temp_bookmarks_path("persist");
        let mut store = TurnBookmarkStore::open(Some(path.clone()));
        let p1 = opaque_profile_id_from_scope("http://127.0.0.1:4100").unwrap();
        let p2 = opaque_profile_id_from_scope("http://127.0.0.1:4200").unwrap();
        assert_ne!(p1, p2);

        let scope_s1_t1 = BookmarkScope::Session {
            session_id: "s1".to_string(),
            thread_id: "th1".to_string(),
        };
        let scope_s1_t2 = BookmarkScope::Session {
            session_id: "s1".to_string(),
            thread_id: "th2".to_string(),
        };
        let scope_b1 = BookmarkScope::Bot {
            bot_id: "b1".to_string(),
            conversation_id: "c1".to_string(),
        };
        let turn_1 = BookmarkTarget::Turn {
            turn_id: "t1".to_string(),
        };
        let msg_1 = BookmarkTarget::Message {
            message_id: "m1".to_string(),
        };

        assert_eq!(
            store.toggle(scope_s1_t1.clone(), turn_1.clone()).unwrap(),
            BookmarkToggleOutcome::Locked
        );

        store.set_active_profile_id(Some(p1.clone()));
        assert!(matches!(
            store.toggle(scope_s1_t1.clone(), turn_1.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(scope_s1_t2.clone(), msg_1.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(scope_b1.clone(), msg_1.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(store.saved_at_ms(&scope_s1_t1, &turn_1).is_some());
        assert!(
            store
                .upgrade_message_to_turn(&scope_s1_t2, "m1", "t99")
                .unwrap()
        );
        assert!(
            store
                .saved_at_ms(
                    &scope_s1_t2,
                    &BookmarkTarget::Turn {
                        turn_id: "t99".to_string()
                    }
                )
                .is_some()
        );

        let mut reloaded = TurnBookmarkStore::open(Some(path.clone()));
        reloaded.set_active_profile_id(Some(p2));
        assert!(reloaded.saved_at_ms(&scope_s1_t1, &turn_1).is_none());

        reloaded.set_active_profile_id(Some(p1));
        assert!(reloaded.saved_at_ms(&scope_s1_t1, &turn_1).is_some());
        assert_eq!(reloaded.remove_session("s1").unwrap(), 2);
        assert_eq!(reloaded.remove_session("s1").unwrap(), 0);
        assert!(reloaded.saved_at_ms(&scope_s1_t1, &turn_1).is_none());
        assert!(reloaded.saved_at_ms(&scope_b1, &msg_1).is_some());
        assert_eq!(reloaded.remove_bot("b1").unwrap(), 1);
        assert!(reloaded.saved_at_ms(&scope_b1, &msg_1).is_none());
    }

    #[test]
    fn unknown_newer_version_is_never_overwritten() {
        let (_dir, path) = temp_bookmarks_path("future-ver");
        let original = r#"{"version": 99, "records": []}"#;
        std::fs::write(&path, original).unwrap();
        let mut store = TurnBookmarkStore::open(Some(path.clone()));
        store.set_active_profile_id(Some("p-test".to_string()));
        assert!(store.read_only_unknown_version);
        let outcome = store
            .toggle(
                BookmarkScope::Session {
                    session_id: "s1".to_string(),
                    thread_id: "th1".to_string(),
                },
                BookmarkTarget::Turn {
                    turn_id: "t1".to_string(),
                },
            )
            .unwrap();
        assert_eq!(outcome, BookmarkToggleOutcome::Locked);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn resolve_path_respects_test_isolation_and_overrides() {
        assert_eq!(
            resolve_bookmarks_path_from(
                Some(OsStr::new("/tmp/state")),
                Some(Path::new("/tmp/explicit")),
                Some(OsStr::new("/tmp/home")),
                true
            ),
            Some(PathBuf::from("/tmp/explicit").join(TURN_BOOKMARKS_FILE))
        );
        assert_eq!(
            resolve_bookmarks_path_from(
                Some(OsStr::new("/tmp/state")),
                None,
                Some(OsStr::new("/tmp/home")),
                true
            ),
            Some(PathBuf::from("/tmp/state").join(TURN_BOOKMARKS_FILE))
        );
        assert_eq!(
            resolve_bookmarks_path_from(None, None, Some(OsStr::new("/tmp/home")), false),
            None
        );
    }
}
