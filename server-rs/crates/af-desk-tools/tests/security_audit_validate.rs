use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_tools::security_audit_validate::common::{
    encode_canonical_ref, escape_unsafe_diagnostic_characters, is_safe_agent_id,
    is_safe_relative_path, safe_quote,
};
use af_desk_tools::security_audit_validate::coverage_ledger::{
    canonical_coverage_id, preflight_json_text, validate_document,
};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_af-security-audit-validate");
static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sec_audit_{tag}_{n}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn cjs_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../skills/desk/security-audit/1.0.0/scripts/validate-coverage-ledger.cjs")
}

fn run_rust(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run rust")
}

fn assert_file_parity(tag: &str, file: &Path, ok: bool, out: &str, expect_errs: &str) {
    let rust = run_rust(&["coverage-ledger", &file.display().to_string()]);
    let r_out = String::from_utf8_lossy(&rust.stdout);
    let r_err = String::from_utf8_lossy(&rust.stderr);
    let want = Some(if ok { 0 } else { 1 });
    assert_eq!(rust.status.code(), want, "{tag}: out={r_out} err={r_err}");
    if ok {
        assert!(r_err.is_empty(), "{tag}: unexpected stderr:\n{r_err}");
    } else {
        assert!(r_out.is_empty(), "{tag}: unexpected stdout:\n{r_out}");
    }
    if !out.is_empty() {
        assert_eq!(r_out.trim(), out, "{tag}: stdout mismatch");
    }
    for raw in expect_errs.split('|').filter(|s| !s.is_empty()) {
        match raw.strip_prefix('!') {
            Some(no) => assert!(!r_err.contains(no), "{tag}: forbid `{no}`:\n{r_err}"),
            None => assert!(r_err.contains(raw), "{tag}: missing `{raw}`:\n{r_err}"),
        }
    }
    let script = cjs_script();
    if script.is_file()
        && let Ok(node) = Command::new("node").arg(&script).arg(file).output()
    {
        assert_eq!(rust.status.code(), node.status.code(), "{tag}: code");
        assert_eq!(r_out, String::from_utf8_lossy(&node.stdout), "{tag}: out");
        assert_eq!(r_err, String::from_utf8_lossy(&node.stderr), "{tag}: err");
    }
}

fn check_raw(tag: &str, bytes: &[u8], ok: bool, out: &str, expect_errs: &str) {
    let dir = temp_dir(tag);
    let file = dir.join("ledger.json");
    fs::write(&file, bytes).expect("write");
    assert_file_parity(tag, &file, ok, out, expect_errs);
    let _ = fs::remove_dir_all(&dir);
}

fn merge(mut base: Value, patch: Value) -> Value {
    for (k, v) in patch.as_object().expect("patch obj") {
        base[k] = v.clone();
    }
    base
}

fn unit_lc(key: &str, status: &str, lc: Option<&str>) -> Value {
    let mut refs = json!({
        "surface": format!("src/{key}.rs#handler"), "boundary": format!("src/{key}.rs#authz"),
        "subsystem": "crates/api", "attack_class": "ATTACK-CLASSES.md#Access control"
    });
    if let Some(l) = lc {
        refs["lifecycle"] = json!(l);
    }
    let cid = canonical_coverage_id(&refs).expect("id");
    let mut out = json!({
        "coverage_id": cid, "canonical_refs": refs,
        "surface": format!("Surface {key}"), "boundary": format!("Boundary {key}"),
        "subsystem": "API crate", "attack_class": "Access control",
        "starting_paths": [format!("src/{key}.rs")],
        "ordinary_attack_class_block": "ATTACK-CLASSES.md#Access control",
        "selected_companion_blocks": ["WEB-PROTOCOL-AND-AUTH.md#Core discipline"],
        "excluded_blocks": [{"block": "CLIENT-SIDE.md#Core discipline", "reason": "No browser"}],
        "prior_status": "new", "attempts": [], "wave": 1, "status": status, "agent_id": null,
        "reviewed_paths": [], "local_checks": [], "result_fingerprints": [], "unresolved": []
    });
    if let Some(l) = lc {
        out["lifecycle"] = json!(l);
    }
    out
}

fn u(key: &str, status: &str) -> Value {
    unit_lc(key, status, None)
}

fn chk(agent: &str, path: &str, method: &str, art: Value) -> Value {
    json!({
        "agent_id": agent, "reviewed_paths": [path], "invariant": "Authz checked",
        "method": method, "result": "Verified", "artifact": art
    })
}

#[test]
fn cli_help_and_usage_exit_codes() {
    let cases: [(&[&str], i32); 8] = [
        (&["-h"], 0),
        (&["--help"], 0),
        (&["coverage-ledger", "-h"], 0),
        (&["coverage-ledger", "--help"], 0),
        (&[], 1),
        (&["unknown"], 1),
        (&["coverage-ledger"], 1),
        (&["coverage-ledger", "a", "b"], 1),
    ];
    for (args, code) in cases {
        let out = run_rust(args);
        assert_eq!(out.status.code(), Some(code), "args={args:?}");
        let (a, b) = if code == 0 {
            (&out.stdout, &out.stderr)
        } else {
            (&out.stderr, &out.stdout)
        };
        assert!(b.is_empty(), "args={args:?}");
        assert!(String::from_utf8_lossy(a).contains("Usage:"));
    }
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let arg = OsStr::from_bytes(b"\xff");
        let out = Command::new(BIN).arg(arg).output().expect("non-utf8");
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
}

#[test]
fn valid_empty_and_all_eight_statuses_match_node_parity() {
    check_raw("empty", b"[]", true, "PASS: 0 coverage units valid", "");
    let a4 = json!("agents/hunter-4/artifacts/out.log");
    let a3 = json!("agents/hunter-3/artifacts/try1.log");
    let p5 = json!({"agent_id": "hunter-2", "reviewed_paths": ["src/f_blk.rs"], "local_checks": [chk("hunter-2", "src/f_blk.rs", "source", Value::Null)], "unresolved": ["Needs staging"]});
    let p6 = json!({"wave": 2, "agent_id": "hunter-4", "reviewed_paths": ["src/g_caf\u{00e9}.rs"], "local_checks": [chk("hunter-4", "src/g_caf\u{00e9}.rs", "local", a4)], "attempts": [{"wave": 1, "status": "blocked", "agent_id": "hunter-3", "reviewed_paths": ["src/g_caf\u{00e9}.rs"], "local_checks": [chk("hunter-3", "src/g_caf\u{00e9}.rs", "local", a3)], "result_fingerprints": [], "unresolved": ["No fixture"], "reassignment_reason": "Reopened"}]});
    let p7 = json!({"agent_id": "hunter-5", "reviewed_paths": ["src/h_cand.rs"], "local_checks": [chk("hunter-5", "src/h_cand.rs", "source", Value::Null)], "result_fingerprints": ["fp:authz/bypass-1"]});
    let p_nel = json!({"surface": "\u{0085}hello"});
    let all = json!([
        merge(u("a_planned", "planned"), p_nel),
        merge(u("b_na", "not_applicable"), json!({"unresolved": ["No"]})),
        merge(u("c_oos", "out_of_scope"), json!({"unresolved": ["3rd"]})),
        merge(u("d_def", "deferred"), json!({"unresolved": ["Budget"]})),
        merge(u("e_wip", "in_progress"), json!({"agent_id": "hunter-1"})),
        merge(u("f_blk", "blocked"), p5),
        merge(unit_lc("g_caf\u{00e9}", "covered", Some("rotation")), p6),
        merge(u("h_cand", "candidate"), p7),
    ]);
    let bytes = serde_json::to_vec(&all).expect("json");
    check_raw("all_8", &bytes, true, "PASS: 8 coverage units valid", "");
}

#[test]
fn invalid_ledger_rules_and_parity() {
    let mut missing = u("a", "planned");
    missing.as_object_mut().unwrap().remove("status");
    let mut refs_bad = u("a", "planned");
    refs_bad["canonical_refs"]["surface"] = json!("cafe\u{0301}");
    refs_bad["canonical_refs"]["extra"] = json!("x");
    refs_bad["lifecycle"] = json!("init");
    let ua = u("a", "planned");
    let ub = u("b", "planned");
    let p_sem = json!({"surface": ua["surface"], "boundary": ua["boundary"]});
    let sem = merge(ub.clone(), p_sem);
    let p_bad = json!({
        "prior_status": "bad", "wave": 0, "agent_id": "CON",
        "starting_paths": ["../escape", "src/NUL.txt", "src/com\u{00b9}"],
        "excluded_blocks": [{"block": "WEB-PROTOCOL-AND-AUTH.md#Core discipline", "reason": "Overlap"}]
    });
    let bad = merge(u("a", "bogus\u{202e}"), p_bad);
    let u_pl = merge(ua.clone(), json!({"agent_id": "hunter-1"}));
    let u_def = merge(u("b", "deferred"), json!({"agent_id": "hunter-1"}));
    let u_cov = merge(u("c", "covered"), json!({"result_fingerprints": ["fp:x"]}));
    let ax = json!("agents/hunter-1/artifacts/x.txt");
    let ao = json!("agents/other/artifacts/x.txt");
    let p_chk = json!({
        "agent_id": "hunter-1", "reviewed_paths": ["src/orphan.rs"], "result_fingerprints": ["-bad"],
        "local_checks": [chk("hunter-1", "src/a.rs", "source", ax), chk("hunter-1", "src/a.rs", "local", ao)]
    });
    let checks = merge(u("a", "candidate"), p_chk);
    let al = json!("agents/hunter-1/artifacts/a.log");
    let p_att = json!({
        "wave": 2, "agent_id": "hunter-1", "reviewed_paths": ["src/a.rs"],
        "local_checks": [chk("hunter-1", "src/a.rs", "local", al.clone())],
        "attempts": [
            {"wave": 2, "status": "planned", "agent_id": "hunter-1", "reviewed_paths": ["src/a.rs"], "local_checks": [chk("hunter-1", "src/a.rs", "local", al.clone())], "result_fingerprints": [], "unresolved": [], "reassignment_reason": "R1"},
            {"wave": 1, "status": "blocked", "agent_id": "hunter-1", "reviewed_paths": ["src/a.rs"], "local_checks": [chk("hunter-1", "src/a.rs", "local", al)], "result_fingerprints": [], "unresolved": ["B"], "reassignment_reason": "R2"}
        ]
    });
    let att = merge(u("a", "covered"), p_att);
    let e_refs = "invalid canonical reference|contains unexpected fields|must appear together";
    let e_bad = "status: invalid value \"bogus\\u202e\"|prior_status: invalid value|wave: expected a positive integer|agent_id: expected null or a safe agent ID|invalid repository-relative path|block is also selected";
    let e_inv = "planned unit must be unassigned|must be unassigned|requires entries|must keep this array empty";
    let e_chk = "source-only check must use null|requires an artifact owned by agent \"hunter-1\"|has no check owner|absent from aggregate reviewed_paths|invalid fingerprint";
    let e_att = "must precede current wave 2|strictly increasing|expected \"covered\", \"candidate\", or \"blocked\"|fresh for each attempt|fresh after reassignment|earlier attempt|archived attempt";
    let wrong_id = merge(ua.clone(), json!({"coverage_id": "wrong-id"}));
    let coll = merge(ua.clone(), json!({"surface": "Other"}));
    let p_obj = json!({
        "selected_companion_blocks": [{}, [1], -0.0],
        "excluded_blocks": [{"block": {}, "reason": "O"}, {"block": [1], "reason": "A"}, {"block": 0, "reason": "Z"}]
    });
    let excl_obj = merge(ua.clone(), p_obj);
    let u_bmp = merge(ua.clone(), json!({"coverage_id": "\u{e000}"}));
    let u_sup = merge(ub.clone(), json!({"coverage_id": "\u{1f600}"}));
    let (v_unsort, v_dup) = (json!([ub, ua.clone()]), json!([ua.clone(), ua.clone()]));
    let (v_coll, v_sem) = (json!([ua.clone(), coll]), json!([ua, sem]));
    let e_obj = "excluded_blocks[2].block: block is also selected|!excluded_blocks[0].block: block is also selected|!excluded_blocks[1].block: block is also selected";
    let e_u16 = "$[1].coverage_id: units must be sorted lexicographically";
    let e_u16_ok = "!units must be sorted lexicographically";
    let e_miss = "missing required field \"status\"";
    let cases = [
        ("not_array", json!({}), "$: expected a top-level array"),
        ("missing_st", json!([missing]), e_miss),
        ("wrong_id", json!([wrong_id]), "expected canonical ID"),
        ("refs_bad", json!([refs_bad]), e_refs),
        ("unsorted", v_unsort, "sorted lexicographically"),
        ("utf16_bad", json!([u_bmp.clone(), u_sup.clone()]), e_u16),
        ("utf16_ok", json!([u_sup, u_bmp]), e_u16_ok),
        ("dup_id", v_dup, "duplicate coverage ID at $[0]"),
        ("collision", v_coll, "canonical identity collision"),
        ("sem_dup", v_sem, "semantic tuple already uses coverage ID"),
        ("excl_obj", json!([excl_obj]), e_obj),
        ("bad_fields", json!([bad]), e_bad),
        ("state_inv", json!([u_pl, u_def, u_cov]), e_inv),
        ("checks_own", json!([checks]), e_chk),
        ("attempts", json!([att]), e_att),
    ];
    for (tag, val, expect) in cases {
        let bytes = serde_json::to_vec(&val).expect("json");
        check_raw(tag, &bytes, false, "", expect);
    }
}

#[test]
fn resource_bounds_safe_io_and_error_cap() {
    let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
    let u10001 = format!("[{}]", vec!["0"; 10_001].join(","));
    let n1001 = format!("[[{}]]", vec!["0"; 1_001].join(","));
    let f1001: Vec<_> = (0..1_001).map(|i| format!("\"k{i}\":0")).collect();
    let fields = format!("[{{{}}}]", f1001.join(","));
    let e120 = format!("[{}]", vec!["1"; 120].join(","));
    let big = vec![b' '; 5 * 1024 * 1024 + 1];
    let p_d = "parse coverage ledger: input exceeds nesting depth limit 64";
    let p_u = "parse coverage ledger: input exceeds 10000 top-level unit limit";
    let p_n = "parse coverage ledger: input exceeds 1000 item array limit";
    let p_f = "parse coverage ledger: input exceeds 1000 field object limit";
    let cases: [(&str, &[u8], &str); 10] = [
        ("oversize", &big, "input exceeds 5242880 byte limit"),
        ("bad_utf8", &[0xff, 0xfe], "input is not valid UTF-8"),
        ("bom", b"\xef\xbb\xbf[]", "Failed to parse coverage ledger:"),
        ("trunc", b"[1,", "input has truncated JSON structure"),
        ("syntax", b"[tru]", "invalid JSON syntax"),
        ("deep_65", deep.as_bytes(), p_d),
        ("units", u10001.as_bytes(), p_u),
        ("nested", n1001.as_bytes(), p_n),
        ("fields", fields.as_bytes(), p_f),
        ("cap", e120.as_bytes(), "output capped at 100"),
    ];
    for (tag, bytes, expect) in cases {
        check_raw(tag, bytes, false, "", expect);
    }
    let chunk = format!("[{}]", vec!["0"; 1_000].join(","));
    let over_500k = format!("[{}]", vec![chunk.as_str(); 501].join(","));
    let err_500k = preflight_json_text(&over_500k).unwrap_err();
    assert!(err_500k.contains("500000 total value limit"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = temp_dir("io");
        let (real, link) = (dir.join("real.json"), dir.join("link.json"));
        let fifo = dir.join("pipe");
        fs::write(&real, b"[]").expect("write");
        symlink(&real, &link).expect("symlink");
        let mk = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
        assert!(mk.success());
        assert_file_parity("symlink", &link, false, "", "input must not be a symlink");
        assert_file_parity("dir", &dir, false, "", "input must be a regular file");
        let mut child = Command::new(BIN)
            .args(["coverage-ledger", &fifo.display().to_string()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fifo");
        let deadline = Instant::now() + Duration::from_secs(2);
        while child.try_wait().expect("poll").is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("FIFO open hung without O_NONBLOCK");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let out = child.wait_with_output().expect("fifo output");
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("input must be a regular file"));
        let _ = fs::remove_dir_all(&dir);
    }

    assert!(validate_document(&json!(vec![0; 10_001]))[0].contains("exceeds 10000 coverage units"));
    let enc = encode_canonical_ref("src/a b#1");
    assert_eq!(enc, Ok("src%2Fa%20b%231".into()));
    let esc = escape_unsafe_diagnostic_characters("a\u{202e}\u{007f}");
    assert_eq!(esc, "a\\u202e\\u007f");
    let nums = "-0.0=0 1e21=1e+21 1e-7=1e-7 1.1e20=110000000000000000000 9007199254740993=9007199254740992";
    for (s, want) in nums.split(' ').filter_map(|p| p.split_once('=')) {
        assert_eq!(safe_quote(&serde_json::from_str(s).unwrap()), want);
    }
    assert!(!is_safe_agent_id(Some(&json!("com1"))));
    assert!(is_safe_agent_id(Some(&json!("agent_1-ok"))));
    assert!(!is_safe_relative_path(Some(&json!("a/cloc\u{212a}$.txt"))));
    assert!(is_safe_relative_path(Some(&json!("src/ok.rs"))));
}
