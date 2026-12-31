use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::Write;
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
    #[serde(rename_all = "camelCase")]
    Room { room_id: String },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileStamp {
    Absent,
    Present { modified: SystemTime, len: u64 },
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    match std::fs::metadata(path) {
        Ok(meta) => Some(FileStamp::Present {
            modified: meta.modified().ok()?,
            len: meta.len(),
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(FileStamp::Absent),
        Err(_) => None,
    }
}

struct LoadedBookmarkFile {
    records_by_key: BTreeMap<String, TurnBookmarkRecord>,
    read_only_unknown_version: bool,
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
        (BookmarkScope::Room { room_id }, BookmarkTarget::Turn { turn_id }) => {
            vec![profile_id, "room", room_id, "turn", turn_id]
        }
        (BookmarkScope::Room { room_id }, BookmarkTarget::Message { message_id }) => {
            vec![profile_id, "room", room_id, "message", message_id]
        }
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

fn lock_path_for(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(TURN_BOOKMARKS_FILE);
    parent.join(format!(".{name}.lock"))
}

fn with_file_lock<T>(path: &Path, f: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock_path_for(path))?;
    lock_file.lock()?;
    let result = f();
    let _ = lock_file.unlock();
    result
}

fn load_file_from_disk(path: &Path) -> std::io::Result<LoadedBookmarkFile> {
    let raw = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LoadedBookmarkFile {
                records_by_key: BTreeMap::new(),
                read_only_unknown_version: false,
            });
        }
        Err(err) => return Err(err),
    };
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "missing bookmark format version",
            )
        })? as u32;
    if version > BOOKMARK_FORMAT_VERSION {
        return Ok(LoadedBookmarkFile {
            records_by_key: BTreeMap::new(),
            read_only_unknown_version: true,
        });
    }
    let parsed: TurnBookmarkFile = serde_json::from_value(value)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut records_by_key = BTreeMap::new();
    for record in parsed.records {
        if record.version > BOOKMARK_FORMAT_VERSION {
            return Ok(LoadedBookmarkFile {
                records_by_key: BTreeMap::new(),
                read_only_unknown_version: true,
            });
        }
        if record.profile_id.trim().is_empty() {
            continue;
        }
        let key = bookmark_key(&record.profile_id, &record.scope, &record.target);
        records_by_key.insert(key, record);
    }
    Ok(LoadedBookmarkFile {
        records_by_key,
        read_only_unknown_version: false,
    })
}

fn atomic_write_json(path: &Path, file: &TurnBookmarkFile) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = BOOKMARK_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = parent.join(format!(".{TURN_BOOKMARKS_FILE}.{pid}.{seq}.tmp"));
    let payload = serde_json::to_vec_pretty(file)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let write_res = (|| -> std::io::Result<()> {
        let mut tmp_file = File::create(&tmp_path)?;
        tmp_file.write_all(&payload)?;
        tmp_file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn persist_records(
    path: &Path,
    records_by_key: &BTreeMap<String, TurnBookmarkRecord>,
) -> std::io::Result<()> {
    let file = TurnBookmarkFile {
        version: BOOKMARK_FORMAT_VERSION,
        records: records_by_key.values().cloned().collect(),
    };
    atomic_write_json(path, &file)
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
    load_error: bool,
    seen_on_disk: Option<FileStamp>,
}

impl TurnBookmarkStore {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut store = Self {
            path,
            active_profile_id: None,
            records_by_key: BTreeMap::new(),
            in_flight_keys: HashSet::new(),
            read_only_unknown_version: false,
            load_error: false,
            seen_on_disk: None,
        };
        if store.reload_from_disk().is_err() {
            store.load_error = true;
        }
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

    pub fn reload_from_disk(&mut self) -> std::io::Result<()> {
        let Some(path) = self.path.clone() else {
            self.read_only_unknown_version = false;
            self.load_error = false;
            return Ok(());
        };
        let loaded = with_file_lock(&path, || load_file_from_disk(&path))?;
        self.records_by_key = loaded.records_by_key;
        self.read_only_unknown_version = loaded.read_only_unknown_version;
        self.load_error = false;
        Ok(())
    }

    fn mutate_with_lock<T>(
        &mut self,
        on_unknown_version: T,
        mutator: impl FnOnce(
            &mut BTreeMap<String, TurnBookmarkRecord>,
            &mut HashSet<String>,
        ) -> (bool, T),
    ) -> std::io::Result<T> {
        self.seen_on_disk = None;
        let Some(path) = self.path.clone() else {
            if self.read_only_unknown_version {
                return Ok(on_unknown_version);
            }
            let (_, outcome) = mutator(&mut self.records_by_key, &mut self.in_flight_keys);
            return Ok(outcome);
        };
        with_file_lock(&path, || {
            let on_disk = file_stamp(&path);
            let mut loaded = match load_file_from_disk(&path) {
                Ok(loaded) => loaded,
                Err(err) => {
                    self.load_error = true;
                    return Err(err);
                }
            };
            if loaded.read_only_unknown_version {
                self.records_by_key.clear();
                self.read_only_unknown_version = true;
                self.load_error = false;
                self.seen_on_disk = on_disk;
                return Ok(on_unknown_version);
            }
            let (dirty, outcome) = mutator(&mut loaded.records_by_key, &mut self.in_flight_keys);
            if dirty {
                persist_records(&path, &loaded.records_by_key)?;
            } else {
                self.seen_on_disk = on_disk;
            }
            self.records_by_key = loaded.records_by_key;
            self.read_only_unknown_version = false;
            self.load_error = false;
            Ok(outcome)
        })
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
        let result = self.mutate_with_lock(BookmarkToggleOutcome::Locked, |records, _| {
            if records.remove(&key).is_some() {
                (true, BookmarkToggleOutcome::Removed)
            } else {
                let saved_at_ms = now_epoch_ms();
                records.insert(
                    key.clone(),
                    TurnBookmarkRecord {
                        version: BOOKMARK_FORMAT_VERSION,
                        profile_id,
                        scope,
                        target,
                        saved_at_ms,
                    },
                );
                (true, BookmarkToggleOutcome::Saved { saved_at_ms })
            }
        });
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
        let on_disk = self.path.as_deref().and_then(file_stamp);
        if on_disk.is_some()
            && on_disk == self.seen_on_disk
            && !self.records_by_key.contains_key(&old_key)
        {
            return Ok(false);
        }
        let new_target = BookmarkTarget::Turn {
            turn_id: turn_id.to_string(),
        };
        let new_key = bookmark_key(&profile_id, scope, &new_target);
        let scope_owned = scope.clone();
        self.mutate_with_lock(false, |records, _| {
            let Some(old_record) = records.remove(&old_key) else {
                return (false, false);
            };
            records.insert(
                new_key,
                TurnBookmarkRecord {
                    version: BOOKMARK_FORMAT_VERSION,
                    profile_id,
                    scope: scope_owned,
                    target: new_target,
                    saved_at_ms: old_record.saved_at_ms,
                },
            );
            (true, true)
        })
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

    pub fn remove_bot_conversation(
        &mut self,
        bot_id: &str,
        conversation_id: &str,
    ) -> std::io::Result<usize> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(0);
        };
        self.remove_matching(|rec| {
            rec.profile_id == profile_id
                && matches!(
                    &rec.scope,
                    BookmarkScope::Bot {
                        bot_id: bid,
                        conversation_id: cid,
                    } if bid == bot_id && cid == conversation_id
                )
        })
    }

    pub fn remove_room(&mut self, room_id: &str) -> std::io::Result<usize> {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return Ok(0);
        };
        self.remove_matching(|rec| {
            rec.profile_id == profile_id
                && matches!(
                    &rec.scope,
                    BookmarkScope::Room { room_id: rid } if rid == room_id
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
        self.mutate_with_lock(0, |records, in_flight| {
            let keys: Vec<String> = records
                .iter()
                .filter(|(_, rec)| predicate(rec))
                .map(|(k, _)| k.clone())
                .collect();
            if keys.is_empty() {
                return (false, 0);
            }
            for key in &keys {
                in_flight.remove(key);
                records.remove(key);
            }
            (true, keys.len())
        })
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

    pub fn remove_bot_conversation(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .remove_bot_conversation(bot_id, conversation_id)
    }

    pub fn remove_room(&self, room_id: &str) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("turn bookmark store")
            .remove_room(room_id)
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
    fn profile_id_matches_deterministic_sha256_literal() {
        let first = opaque_profile_id_from_scope("http://127.0.0.1:4100#token:test-token");
        let second = opaque_profile_id_from_scope("  http://127.0.0.1:4100#token:test-token  ");
        assert_eq!(first, Some("p-8e2b08fb3b63d4a15f42cc7f".to_string()));
        assert_eq!(first, second);
        assert_eq!(opaque_profile_id_from_scope("   "), None);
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
        let scope_b1_c1 = BookmarkScope::Bot {
            bot_id: "b1".to_string(),
            conversation_id: "c1".to_string(),
        };
        let scope_b1_c2 = BookmarkScope::Bot {
            bot_id: "b1".to_string(),
            conversation_id: "c2".to_string(),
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
            store.toggle(scope_b1_c1.clone(), msg_1.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(scope_b1_c2.clone(), msg_1.clone()).unwrap(),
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
        assert_eq!(reloaded.remove_bot_conversation("b1", "c1").unwrap(), 1);
        assert!(reloaded.saved_at_ms(&scope_b1_c1, &msg_1).is_none());
        assert!(reloaded.saved_at_ms(&scope_b1_c2, &msg_1).is_some());
        assert_eq!(reloaded.remove_bot("b1").unwrap(), 1);
        assert!(reloaded.saved_at_ms(&scope_b1_c2, &msg_1).is_none());
    }

    #[test]
    fn concurrent_stores_merge_and_preserve_newer_schema() {
        let (_dir, path) = temp_bookmarks_path("merge");
        let mut store_a = TurnBookmarkStore::open(Some(path.clone()));
        let mut store_b = TurnBookmarkStore::open(Some(path.clone()));
        store_a.set_active_profile_id(Some("p-shared".to_string()));
        store_b.set_active_profile_id(Some("p-shared".to_string()));

        let scope_a = BookmarkScope::Session {
            session_id: "s-a".to_string(),
            thread_id: "t-a".to_string(),
        };
        let scope_b = BookmarkScope::Session {
            session_id: "s-b".to_string(),
            thread_id: "t-b".to_string(),
        };
        let target = BookmarkTarget::Turn {
            turn_id: "turn-1".to_string(),
        };

        assert!(matches!(
            store_a.toggle(scope_a.clone(), target.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store_b.toggle(scope_b.clone(), target.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));

        let mut verifier = TurnBookmarkStore::open(Some(path.clone()));
        verifier.set_active_profile_id(Some("p-shared".to_string()));
        assert!(verifier.saved_at_ms(&scope_a, &target).is_some());
        assert!(verifier.saved_at_ms(&scope_b, &target).is_some());

        let upgraded = r#"{"version": 99, "records": []}"#;
        std::fs::write(&path, upgraded).unwrap();
        assert_eq!(
            store_a.toggle(scope_a, target).unwrap(),
            BookmarkToggleOutcome::Locked
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), upgraded);
    }

    #[test]
    fn corrupt_file_fails_closed_without_overwriting() {
        let (_dir, path) = temp_bookmarks_path("corrupt");
        let corrupt = "{not valid json";
        std::fs::write(&path, corrupt).unwrap();
        let mut store = TurnBookmarkStore::open(Some(path.clone()));
        assert!(store.load_error);
        store.set_active_profile_id(Some("p-test".to_string()));
        let err = store.toggle(
            BookmarkScope::Session {
                session_id: "s1".to_string(),
                thread_id: "th1".to_string(),
            },
            BookmarkTarget::Turn {
                turn_id: "t1".to_string(),
            },
        );
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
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

    #[test]
    fn room_scope_isolates_persists_removes_and_locks_on_profile_clear() {
        let (_dir, path) = temp_bookmarks_path("room-scope");
        let mut store = TurnBookmarkStore::open(Some(path.clone()));
        let profile = opaque_profile_id_from_scope("http://127.0.0.1:4100").unwrap();
        store.set_active_profile_id(Some(profile.clone()));

        let room_a = BookmarkScope::Room {
            room_id: "room-a".to_string(),
        };
        let room_b = BookmarkScope::Room {
            room_id: "room-b".to_string(),
        };
        let session_same = BookmarkScope::Session {
            session_id: "room-a".to_string(),
            thread_id: "room-a".to_string(),
        };
        let bot_same = BookmarkScope::Bot {
            bot_id: "room-a".to_string(),
            conversation_id: "room-a".to_string(),
        };
        let msg = BookmarkTarget::Message {
            message_id: "m1".to_string(),
        };

        let key_room = bookmark_key(&profile, &room_a, &msg);
        let key_session = bookmark_key(&profile, &session_same, &msg);
        let key_bot = bookmark_key(&profile, &bot_same, &msg);
        assert_ne!(key_room, key_session);
        assert_ne!(key_room, key_bot);

        assert!(matches!(
            store.toggle(room_a.clone(), msg.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(room_b.clone(), msg.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(session_same.clone(), msg.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));
        assert!(matches!(
            store.toggle(bot_same.clone(), msg.clone()).unwrap(),
            BookmarkToggleOutcome::Saved { .. }
        ));

        let path_for_handle = path.clone();
        let path_for_verify = path.clone();
        let mut reloaded = TurnBookmarkStore::open(Some(path));
        reloaded.set_active_profile_id(Some(profile.clone()));
        assert!(reloaded.saved_at_ms(&room_a, &msg).is_some());
        assert!(reloaded.saved_at_ms(&room_b, &msg).is_some());
        assert!(reloaded.saved_at_ms(&session_same, &msg).is_some());
        assert!(reloaded.saved_at_ms(&bot_same, &msg).is_some());

        assert_eq!(reloaded.remove_room("room-a").unwrap(), 1);
        assert_eq!(reloaded.remove_room("room-a").unwrap(), 0);
        assert!(reloaded.saved_at_ms(&room_a, &msg).is_none());
        assert!(reloaded.saved_at_ms(&room_b, &msg).is_some());
        assert!(reloaded.saved_at_ms(&session_same, &msg).is_some());
        assert!(reloaded.saved_at_ms(&bot_same, &msg).is_some());

        let handle = TurnBookmarkHandle::open(Some(path_for_handle));
        handle.set_active_profile_id(Some(profile.clone()));
        assert_eq!(handle.remove_room("room-b").unwrap(), 1);
        assert_eq!(handle.remove_room("room-b").unwrap(), 0);
        assert!(handle.saved_at_ms(&room_b, &msg).is_none());
        assert!(handle.saved_at_ms(&session_same, &msg).is_some());
        assert!(handle.saved_at_ms(&bot_same, &msg).is_some());

        let mut reloaded_after_handle = TurnBookmarkStore::open(Some(path_for_verify));
        reloaded_after_handle.set_active_profile_id(Some(profile));
        assert!(reloaded_after_handle.saved_at_ms(&room_b, &msg).is_none());
        assert!(
            reloaded_after_handle
                .saved_at_ms(&session_same, &msg)
                .is_some()
        );
        assert!(reloaded_after_handle.saved_at_ms(&bot_same, &msg).is_some());

        assert!(reloaded_after_handle.set_active_profile_id(None));
        assert!(
            reloaded_after_handle
                .saved_at_ms(&session_same, &msg)
                .is_none()
        );
        assert_eq!(
            reloaded_after_handle.toggle(room_b, msg).unwrap(),
            BookmarkToggleOutcome::Locked
        );
    }

    fn session_scope() -> BookmarkScope {
        BookmarkScope::Session {
            session_id: "s1".to_string(),
            thread_id: "th1".to_string(),
        }
    }

    fn turn_target(turn_id: &str) -> BookmarkTarget {
        BookmarkTarget::Turn {
            turn_id: turn_id.to_string(),
        }
    }

    fn open_shared(path: &Path) -> TurnBookmarkStore {
        let mut store = TurnBookmarkStore::open(Some(path.to_path_buf()));
        store.set_active_profile_id(Some("p-shared".to_string()));
        store
    }

    #[test]
    fn upgrade_check_leaves_an_unchanged_file_and_its_lock_alone() {
        let (_dir, path) = temp_bookmarks_path("unchanged");
        let scope = session_scope();
        let mut store = open_shared(&path);
        for saved in [false, true] {
            if saved {
                store.toggle(scope.clone(), turn_target("t1")).unwrap();
            }
            assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
            std::fs::remove_file(lock_path_for(&path)).unwrap();
            assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
            assert!(!lock_path_for(&path).exists(), "saved={saved}");
        }
    }

    #[test]
    fn upgrade_check_picks_up_what_another_store_wrote() {
        let (_dir, path) = temp_bookmarks_path("other-store");
        let scope = session_scope();
        let message = BookmarkTarget::Message {
            message_id: "m5".to_string(),
        };
        let mut other = open_shared(&path);
        let mut store = open_shared(&path);
        let check = |store: &mut TurnBookmarkStore, turns: [bool; 2]| {
            assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
            for (turn_id, saved) in ["t1", "t2"].into_iter().zip(turns) {
                let shown = store.saved_at_ms(&scope, &turn_target(turn_id));
                assert_eq!(shown.is_some(), saved, "{turn_id}");
            }
        };
        check(&mut store, [false, false]);

        other.toggle(scope.clone(), turn_target("t1")).unwrap();
        check(&mut store, [true, false]);
        let one_record = std::fs::metadata(&path).unwrap();

        other.toggle(scope.clone(), turn_target("t1")).unwrap();
        other.toggle(scope.clone(), turn_target("t2")).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), one_record.len());
        check(&mut store, [false, true]);

        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        other.toggle(scope.clone(), turn_target("t1")).unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
        check(&mut store, [true, true]);

        other.toggle(scope.clone(), message.clone()).unwrap();
        let saved_at_ms = other.saved_at_ms(&scope, &message);
        assert!(saved_at_ms.is_some());
        check(&mut store, [true, true]);
        assert!(store.upgrade_message_to_turn(&scope, "m5", "t5").unwrap());
        assert!(!other.upgrade_message_to_turn(&scope, "m5", "t5").unwrap());
        for upgraded in [&store, &other, &open_shared(&path)] {
            assert_eq!(upgraded.saved_at_ms(&scope, &message), None);
            assert_eq!(
                upgraded.saved_at_ms(&scope, &turn_target("t5")),
                saved_at_ms
            );
        }

        let mut opened_before_removal = open_shared(&path);
        std::fs::remove_file(&path).unwrap();
        check(&mut store, [false, false]);
        check(&mut opened_before_removal, [false, false]);

        store.toggle(scope.clone(), turn_target("t1")).unwrap();
        std::fs::remove_file(&path).unwrap();
        check(&mut store, [false, false]);

        assert_eq!(file_stamp(&path), Some(FileStamp::Absent));
        std::fs::write(&path, "").unwrap();
        assert_eq!(file_stamp(&path.join("inside-a-file")), None);
    }

    #[test]
    fn upgrade_check_recovers_after_repair_and_stops_at_a_newer_version() {
        let (_dir, path) = temp_bookmarks_path("repair");
        let scope = session_scope();
        let target = turn_target("t1");
        open_shared(&path)
            .toggle(scope.clone(), target.clone())
            .unwrap();
        let good = std::fs::read(&path).unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let write_at_same_time = |content: &[u8]| {
            std::fs::write(&path, content).unwrap();
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(modified).unwrap();
        };

        let corrupt = vec![b'{'; good.len()];
        write_at_same_time(&corrupt);
        let mut store = open_shared(&path);
        assert!(store.upgrade_message_to_turn(&scope, "m0", "t0").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), corrupt);
        write_at_same_time(&good);
        assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
        assert!(!store.load_error);
        assert!(store.saved_at_ms(&scope, &target).is_some());

        std::fs::write(&path, "{").unwrap();
        assert!(store.upgrade_message_to_turn(&scope, "m0", "t0").is_err());
        write_at_same_time(&good);
        assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
        assert!(!store.load_error);

        let newer = r#"{"version": 99, "records": []}"#;
        std::fs::write(&path, newer).unwrap();
        for _ in 0..2 {
            assert!(!store.upgrade_message_to_turn(&scope, "m0", "t0").unwrap());
            assert!(store.read_only_unknown_version);
            assert!(store.saved_at_ms(&scope, &target).is_none());
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }
}
