//! The staging common part (design §5·§6; R14 §2.2·§5 K-S10, R15 §4.1):
//! appends are a CAS on the previewed declaration digest.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use af_decl::staging::{self, AppendError, Kind, Staging};
use serde_json::{Map, Value, json};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("af-decl-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A stand-in for team ∪ local ∪ staging: the team and local parts are fixed
/// here, so the digest moves exactly when the staging moves.
fn digest(staging: &Staging) -> Result<String, af_decl::DeclError> {
    Ok(af_decl::stacks::declaration_digest(
        None,
        None,
        &staging.entries,
    ))
}

fn entry(id: &str) -> Map<String, Value> {
    let value = json!({
        "op": "set", "id": id, "scope": "local", "by": "human", "ts": "2026-10-27T00:00:00Z",
        "stack": {"id": id, "profile": "generic", "root": id, "provision_root": id,
                  "depends_on": [], "gates_always": false},
    });
    match value {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

fn preview(common: &std::path::Path) -> String {
    digest(&staging::read(common, Kind::Stacks).unwrap()).unwrap()
}

#[test]
fn test_staging_append_is_cas_on_the_previewed_declaration_digest() {
    // 원장 해당 없음 — 설계 §6 `skill attach`/`stack confirm`(staging 층, `expected_declaration_digest` CAS; R14 K-S10 공통부).
    let common = scratch("cas");
    let file = staging::path(&common, Kind::Stacks);
    assert!(!staging::read(&common, Kind::Stacks).unwrap().present);

    let d0 = preview(&common);
    assert_eq!(
        staging::append(&common, Kind::Stacks, entry("a"), &d0, digest).unwrap(),
        1
    );
    let after_first = fs::read(&file).unwrap();

    // A second writer that previewed the same declaration loses and writes nothing.
    match staging::append(&common, Kind::Stacks, entry("b"), &d0, digest) {
        Err(AppendError::Conflict { current }) => assert_eq!(current, preview(&common)),
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(fs::read(&file).unwrap(), after_first);

    let d1 = preview(&common);
    assert_eq!(
        staging::append(&common, Kind::Stacks, entry("b"), &d1, digest).unwrap(),
        2
    );
    let read = staging::read(&common, Kind::Stacks).unwrap();
    assert_eq!(read.entries.len(), 2);
    assert_eq!(read.entries[1]["expected_declaration_digest"], json!(d1));
    assert_eq!(read.entries[1]["seq"], json!(2));

    // Racing writers on one preview: exactly one entry lands.
    let d2 = preview(&common);
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let (common, d2, barrier) = (common.clone(), d2.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                staging::append(&common, Kind::Stacks, entry(&format!("r{i}")), &d2, digest)
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter(|r| r.is_err())
            .all(|r| matches!(r, Err(AppendError::Conflict { .. })))
    );
    assert_eq!(
        staging::read(&common, Kind::Stacks).unwrap().entries.len(),
        3
    );
    fs::remove_dir_all(common).unwrap();
}

#[test]
fn damaged_staging_or_invalid_entry_is_never_rewritten() {
    // 원장 해당 없음 — AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다": 손상 staging에 append하면 빈 파일로 덮어쓰지 않는다.
    let common = scratch("damaged");
    let file = staging::path(&common, Kind::Stacks);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"{\"schema\": 1, \"entries\": [").unwrap();
    let any = "0".repeat(64);
    let result = staging::append(&common, Kind::Stacks, entry("a"), &any, |_| Ok(any.clone()));
    assert!(matches!(result, Err(AppendError::Invalid(_))));
    assert_eq!(fs::read(&file).unwrap(), b"{\"schema\": 1, \"entries\": [");

    fs::remove_file(&file).unwrap();
    let mut bad = entry("a");
    bad.insert("op".into(), json!("apply"));
    let result = staging::append(&common, Kind::Stacks, bad, &any, |_| Ok(any.clone()));
    assert!(matches!(result, Err(AppendError::Invalid(_))));
    assert!(!file.exists());
    fs::remove_dir_all(common).unwrap();
}

#[test]
fn append_refuses_a_fifo_or_symlinked_runtime_root_like_read_does() {
    // 원장 해당 없음 — 설계 §5(INV-8)·§32.7: 읽기와 쓰기가 같은 열기 규칙 — FIFO staging은 막히지 않고 오류, symlink `agent-flow`는 양쪽 다 오류.
    let any = "0".repeat(64);
    let common = scratch("fifo");
    let file = staging::path(&common, Kind::Stacks);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    // mkfifo(1) exists on Linux and macOS (§32.x feat/1b-darwin-port).
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    assert!(staging::read(&common, Kind::Stacks).is_err());
    let result = staging::append(&common, Kind::Stacks, entry("a"), &any, |_| Ok(any.clone()));
    assert!(matches!(result, Err(AppendError::Invalid(_))), "{result:?}");
    fs::remove_dir_all(&common).unwrap();

    let common = scratch("linked-root");
    let elsewhere = scratch("linked-root-target");
    std::os::unix::fs::symlink(&elsewhere, common.join("agent-flow")).unwrap();
    assert!(staging::read(&common, Kind::Stacks).is_err());
    let result = staging::append(&common, Kind::Stacks, entry("a"), &any, |_| Ok(any.clone()));
    assert!(result.is_err());
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    fs::remove_dir_all(&common).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
}

#[test]
fn test_append_all_is_one_cas_for_the_whole_change() {
    // 원장 해당 없음 — 설계 §6 `stack confirm`(PR 17): 한 미리보기의 여러 op는 한 CAS — 전부 또는 0, 같은 미리보기 digest를 담는다.
    let common = scratch("append-all");
    let file = staging::path(&common, Kind::Stacks);
    let d0 = preview(&common);
    assert_eq!(
        staging::append_all(&common, Kind::Stacks, Vec::new(), &d0, digest).unwrap(),
        Vec::<u64>::new()
    );
    assert!(!file.exists());
    assert_eq!(
        staging::append_all(
            &common,
            Kind::Stacks,
            vec![entry("a"), entry("b")],
            &d0,
            digest
        )
        .unwrap(),
        vec![1, 2]
    );
    let read = staging::read(&common, Kind::Stacks).unwrap();
    assert!(
        read.entries
            .iter()
            .all(|e| e["expected_declaration_digest"] == json!(d0))
    );
    let before = fs::read(&file).unwrap();
    // Stale preview: nothing of the batch lands.
    assert!(matches!(
        staging::append_all(
            &common,
            Kind::Stacks,
            vec![entry("c"), entry("d")],
            &d0,
            digest
        ),
        Err(AppendError::Conflict { .. })
    ));
    // One invalid entry: nothing of the batch lands.
    let mut bad = entry("e");
    bad.insert("op".into(), json!("apply"));
    let d1 = preview(&common);
    assert!(matches!(
        staging::append_all(&common, Kind::Stacks, vec![entry("c"), bad], &d1, digest),
        Err(AppendError::Invalid(_))
    ));
    assert_eq!(fs::read(&file).unwrap(), before);
    fs::remove_dir_all(&common).unwrap();
}
