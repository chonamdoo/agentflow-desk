use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_tools::security_audit_validate::findings::{
    collect_data_limit_errors, collect_schema_errors, load_embedded_schema, validate_document,
};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_af-security-audit-validate");
static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sec_findings_{tag}_{n}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn cjs_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../skills/desk/security-audit/1.0.0/scripts/validate-findings.cjs")
}

fn run_rust(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run rust")
}

fn assert_file_parity(tag: &str, file: &Path, ok: bool, out: &str, expect_errs: &str) {
    let rust = run_rust(&["findings", &file.display().to_string()]);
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
    let file = dir.join("findings.json");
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

fn step(kind: &str, file: &str, line: i64) -> Value {
    json!({"kind": kind, "file": file, "line": line, "scope": "fn_handle", "description": "Step"})
}

fn confirmed(fp: &str) -> Value {
    json!({
        "verdict": "confirmed", "fingerprint": fp,
        "title": "SQL injection in query builder", "description": "User input reaches SQL.",
        "root_cause": "Missing query bind.", "intended_behavior": "Bind parameters safely.",
        "trace": [step("entrypoint", "src/api.rs", 10), step("propagation", "src/q.rs", 25), step("sink", "src/db.rs", 42)],
        "evidence": [{"file": "src/db.rs", "line": 42, "description": "Direct format! SQL"}],
        "conditions": [{"kind": "authentication_level", "description": "Authenticated user"}],
        "execution": {"attacker_perspective": "API user", "payloads": ["' OR 1=1 --"], "instructions": ["Send filter"], "observed_result": "Cross-tenant rows"},
        "remediation": {"strategy": "Use bound parameters.", "code_changes": [{"file_name": "src/db.rs", "fixed_code": "query.bind(p)"}]},
        "severity": {"likelihood": {"score": "high", "reason": "Reachable"}, "impact": {"score": "high", "reason": "Read"}, "overall_severity": "high"},
        "confidence": {"score": "high", "reason": "Reproduced locally"}
    })
}

fn needs_validation(fp: &str) -> Value {
    json!({
        "verdict": "needs_validation", "fingerprint": fp,
        "title": "Potential SSRF in webhook worker", "description": "Unvalidated URL.",
        "claimed_root_cause": "Missing allowlist.", "trace": [step("sink", "src/wh.rs", 88)],
        "evidence": [{"file": "src/wh.rs", "line": 88, "description": "Unchecked URL"}],
        "blockers": ["No outbound test sink"], "validation_plan": {"local": "Run mock server"}
    })
}

fn rejected(fp: &str) -> Value {
    json!({
        "verdict": "rejected", "fingerprint": fp,
        "title": "Suspected path traversal", "description": "Checked asset loader.",
        "claimed_root_cause": "Thought canonicalize skipped.",
        "trace": [step("entrypoint", "src/assets.rs", 14)],
        "evidence": [{"file": "src/assets.rs", "line": 18, "description": "Prefix check holds"}],
        "reason": "Canonical prefix verification blocks traversal"
    })
}

#[test]
fn cli_findings_help_usage_and_custom_schema() {
    let cases: [(&[&str], i32); 10] = [
        (&["-h"], 0),
        (&["--help"], 0),
        (&["findings", "-h"], 0),
        (&["findings", "--help"], 0),
        (&["findings"], 1),
        (&["findings", "--schema"], 1),
        (&["findings", "--schema", "s.json"], 1),
        (&["findings", "a", "b"], 1),
        (&["findings", "--bogus", "a"], 1),
        (&["findings", "--schema", "a", "--schema", "b", "c"], 1),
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

    let dir = temp_dir("schema");
    let custom = json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "code": {"type": "string", "pattern": "^[a-z]+\\.[0-9]+$", "minLength": 4},
                "tag-x": {"enum": [-0.0, [1, 2], {"b": 2, "a": 1}]},
                "emoji": {"type": "string", "minLength": 2, "visibleContent": true}
            },
            "required": ["code", "tag-x", "emoji"],
            "additionalProperties": false
        }
    });
    let (sp, ok_f, bad_f) = (
        dir.join("s.json"),
        dir.join("ok.json"),
        dir.join("bad.json"),
    );
    fs::write(&sp, serde_json::to_vec(&custom).unwrap()).unwrap();
    let ok_doc = json!([
        {"code": "ab.1", "tag-x": 0, "emoji": "\u{1f600}!"},
        {"code": "xy.9", "tag-x": {"a": 1, "b": 2}, "emoji": "ok"}
    ]);
    let bad_doc = json!([{"code": "ab.1\n", "tag-x": [1, 3], "emoji": "\u{1f600}", "extra": 1}]);
    fs::write(&ok_f, serde_json::to_vec(&ok_doc).unwrap()).unwrap();
    fs::write(&bad_f, serde_json::to_vec(&bad_doc).unwrap()).unwrap();

    let s_arg = sp.display().to_string();
    let r_ok = run_rust(&["findings", "--schema", &s_arg, &ok_f.display().to_string()]);
    assert_eq!(r_ok.status.code(), Some(0));
    assert!(r_ok.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&r_ok.stdout).trim(),
        "PASS: 2 findings valid"
    );

    let r_bad = run_rust(&["findings", "--schema", &s_arg, &bad_f.display().to_string()]);
    assert_eq!(r_bad.status.code(), Some(1));
    assert!(r_bad.stdout.is_empty());
    let err = String::from_utf8_lossy(&r_bad.stderr);
    for needle in [
        "$[0].code: must match pattern",
        "$[0][\"tag-x\"]: invalid value",
        "$[0].emoji: must have at least 2 character(s)",
        "$[0]: unexpected field \"extra\"",
    ] {
        assert!(err.contains(needle), "missing `{needle}`:\n{err}");
    }

    let bad_schemas = [
        json!({"unknownKw": true}),
        json!({"type": "string", "pattern": "[z-a]"}),
        json!({"type": "string", "pattern": "*bad"}),
        json!({"type": "string", "pattern": "a**"}),
        json!({"type": "string", "pattern": "((a{100}){100})"}),
        json!({"type": "integer", "visibleContent": true}),
        json!({"type": "string", "enum": [0, -0.0]}),
        json!({"type": "object", "required": ["a", "a"]}),
        json!({"type": "string", "minLength": -1}),
        json!({"type": "number", "minimum": "1"}),
        json!({"oneOf": []}),
    ];
    for s in &bad_schemas {
        assert!(!collect_schema_errors(s).is_empty(), "should reject {s}");
    }
    let bad_sp = dir.join("bad.s.json");
    fs::write(&bad_sp, serde_json::to_vec(&bad_schemas[0]).unwrap()).unwrap();
    let r_sbad = run_rust(&[
        "findings",
        "--schema",
        &bad_sp.display().to_string(),
        &ok_f.display().to_string(),
    ]);
    assert_eq!(r_sbad.status.code(), Some(1));
    assert!(r_sbad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&r_sbad.stderr).contains("Failed to load report-schema.json:"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn valid_empty_and_all_three_verdicts_match_node_parity() {
    check_raw("empty", b"[]", true, "PASS: 0 findings valid", "");
    let c = merge(
        confirmed("fp:a/confirmed-1"),
        json!({"title": "\u{0085}SQLi"}),
    );
    let all = json!([
        c,
        needs_validation("fp:b/needs-val-1"),
        rejected("fp:c/rejected-1")
    ]);
    let bytes = serde_json::to_vec(&all).expect("json");
    check_raw("all_3", &bytes, true, "PASS: 3 findings valid", "");
    assert!(collect_schema_errors(&load_embedded_schema().unwrap()).is_empty());
}

#[test]
fn invalid_findings_schema_and_semantics_match_node_parity() {
    let mut bad_conf = confirmed("-bad");
    bad_conf["title"] = json!("   \u{200b}");
    bad_conf["reason"] = json!("Not allowed on confirmed");
    bad_conf["severity"]["impact"]["score"] = json!("low");
    bad_conf["severity"]["overall_severity"] = json!("critical");
    bad_conf["trace"] = json!([
        step("propagation", "../escape.rs", 0),
        step("sink", "src/mid.rs", 2),
        step("entrypoint", "src/end.rs", 3)
    ]);
    bad_conf["evidence"] = json!([{"file": "src/NUL.txt", "line": 1, "description": "Bad path"}]);
    bad_conf["execution"]["payloads"] = json!(["dup", "dup"]);
    bad_conf["remediation"]["code_changes"] =
        json!([{"file_name": "src/com\u{00b9}", "fixed_code": "ok"}]);

    let mut bad_one = confirmed("fp:one");
    bad_one["trace"] = json!([step("propagation", "src/a.rs", 1)]);
    bad_one["execution"]["observed_result"] = json!("   ");
    bad_one["remediation"]["strategy"] = json!("\t");

    let mut bad_nv = needs_validation("fp:nv");
    bad_nv["severity"] = json!({});
    bad_nv["validation_plan"] = json!({});

    let mut bad_rej = rejected("fp:rej");
    bad_rej["root_cause"] = json!("Forbidden on rejected");

    let (f_a, f_b) = (rejected("fp:a"), rejected("fp:b"));
    let (f_bmp, f_sup) = (rejected("\u{e000}"), rejected("\u{1f600}"));

    let e_conf = concat!(
        "must match pattern \"^[A-Za-z0-9][A-Za-z0-9._:/@+-]*$\"|",
        "$[0].title: must contain a visible character|",
        "$[0]: unexpected field \"reason\"|",
        "$[0]: confirmed finding must not contain \"reason\"|",
        "$[0].severity.overall_severity: cannot exceed demonstrated impact \"low\"|",
        "$[0].trace[0].kind: must be \"entrypoint\", got \"propagation\"|",
        "$[0].trace[1].kind: must be \"propagation\", got \"sink\"|",
        "$[0].trace[2].kind: must be \"sink\", got \"entrypoint\"|",
        "$[0].trace[0].line: must be at least 1, got 0|",
        "$[0].trace[0].line: must be a positive integer|",
        "$[0].trace[0].file: must be a safe repository-relative source path|",
        "$[0].evidence[0].file: must be a safe repository-relative source path|",
        "$[0].remediation.code_changes[0].file_name: must be a safe repository-relative source path|",
        "$[0].execution.payloads: items must be unique; duplicate at index 1"
    );
    let e_one = "$[0].trace[0].kind: a one-line trace must be \"entrypoint\" or \"sink\"|$[0]: confirmed finding requires a visible execution observed_result|$[0]: confirmed finding requires visible remediation";
    let e_nv = "$[0]: needs_validation finding must not contain \"severity\"|$[0].validation_plan: requires at least one visible local or deployment plan";
    let e_rej = "$[0]: rejected finding must not contain \"root_cause\"";
    let e_u16 = "$[1].fingerprint: findings must be sorted lexicographically";
    let e_u16_ok = "!findings must be sorted lexicographically";

    let cases = [
        ("not_array", json!({}), "$: expected array, got object"),
        (
            "bad_verdict",
            json!([{"verdict": "bogus"}]),
            "must match exactly one schema in oneOf; matched 0",
        ),
        ("bad_conf", json!([bad_conf]), e_conf),
        ("bad_one", json!([bad_one]), e_one),
        ("bad_nv", json!([bad_nv]), e_nv),
        ("bad_rej", json!([bad_rej]), e_rej),
        (
            "dup_fp",
            json!([f_a.clone(), f_a.clone()]),
            "$[1].fingerprint: duplicate of $[0].fingerprint",
        ),
        ("unsorted", json!([f_b, f_a]), e_u16),
        ("utf16_bad", json!([f_bmp.clone(), f_sup.clone()]), e_u16),
        ("utf16_ok", json!([f_sup, f_bmp]), e_u16_ok),
    ];
    for (tag, val, expect) in cases {
        let bytes = serde_json::to_vec(&val).expect("json");
        check_raw(tag, &bytes, false, "", expect);
    }
}

#[test]
fn findings_resource_bounds_safe_io_and_error_cap() {
    let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
    let a1001 = format!("[{}]", vec!["0"; 1_001].join(","));
    let e120 = format!("[{}]", vec!["1"; 120].join(","));
    let big = vec![b' '; 5 * 1024 * 1024 + 1];
    let p_big = "Failed to read findings JSON: input exceeds 5242880 byte limit";
    let p_utf = "Failed to read findings JSON: input is not valid UTF-8";
    let p_syn = "Failed to parse findings JSON: invalid JSON syntax";
    let p_d = "Failed to parse findings JSON: input exceeds 64 level nesting depth limit";
    let p_a = "Failed to parse findings JSON: input exceeds 1000 item array limit";
    let p_cap = "FAIL: 100 validation error(s); output capped at 100";
    let cases: [(&str, &[u8], &str); 7] = [
        ("oversize", &big, p_big),
        ("bad_utf8", &[0xff, 0xfe], p_utf),
        ("bom", b"\xef\xbb\xbf[]", p_syn),
        ("syntax", b"[tru]", p_syn),
        ("deep_65", deep.as_bytes(), p_d),
        ("arr_1001", a1001.as_bytes(), p_a),
        ("cap", e120.as_bytes(), p_cap),
    ];
    for (tag, bytes, expect) in cases {
        check_raw(tag, bytes, false, "", expect);
    }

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
            .args(["findings", &fifo.display().to_string()])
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
        let r_sl = run_rust(&[
            "findings",
            "--schema",
            &link.display().to_string(),
            &real.display().to_string(),
        ]);
        assert_eq!(r_sl.status.code(), Some(1));
        assert!(r_sl.stdout.is_empty());
        assert!(String::from_utf8_lossy(&r_sl.stderr).contains("input must not be a symlink"));
        let _ = fs::remove_dir_all(&dir);
    }

    let huge_arr = json!(vec![0; 1_001]);
    assert!(collect_data_limit_errors(&huge_arr, "$")[0].contains("exceeds 1000 item array limit"));
    let uniq_schema = json!({"type": "array", "uniqueItems": true});
    let uniq_errs = validate_document(&json!(["a".repeat(1_048_577)]), &uniq_schema);
    assert!(uniq_errs[0].contains("canonical key exceeds 1048576 byte limit"));
    let six: Vec<Value> = (0..6)
        .map(|i| json!(format!("{i}{}", "x".repeat(900_000))))
        .collect();
    let set_errs = validate_document(&Value::Array(six), &uniq_schema);
    assert!(set_errs[0].contains("canonical uniqueness set exceeds 5242880 byte limit"));
}
