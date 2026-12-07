use std::process::Command;

use af_desk_tools::size_speed_gate::hotpath_bench::{
    HOTPATH_KEYS, HotpathTimings, TempHotpathFixture, check_js_hotpaths_gate_with,
    js_hotpath_harness_source, measure_js_hotpaths_via_process, parse_js_hotpath_output,
    probe_leader_mcp_version, run_rust_hotpaths_with_fixture, sanitized_js_bench_env,
    validate_rust_hotpaths_faster_than_js,
};
use af_desk_tools::size_speed_gate::{GateArgs, parse_gate_args};
use af_leader_mcp::config::LeaderBridgeConfig;
use af_leader_mcp::tools::LeaderBridgeState;
use serde_json::{Value, json};

#[test]
fn cli_help_and_invalid_hotpath_iterations_fail_closed() {
    let bin = env!("CARGO_BIN_EXE_af-desk-tools");

    let help = Command::new(bin)
        .args(["size-speed-gate", "--help"])
        .output()
        .expect("run --help");
    assert!(help.status.success(), "help exited {}", help.status);
    let help_out = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_out.contains("--hotpath-iterations"),
        "help missing --hotpath-iterations: {help_out}"
    );

    for bad in ["0", "not-a-number"] {
        let res = Command::new(bin)
            .args(["size-speed-gate", "--hotpath-iterations", bad])
            .output()
            .expect("run invalid --hotpath-iterations");
        assert_eq!(res.status.code(), Some(2), "expected exit 2 for {bad}");
    }

    let parsed = parse_gate_args(&[
        "--hotpath-iterations".to_string(),
        "42".to_string(),
        "--strict".to_string(),
    ])
    .expect("valid args");
    assert_eq!(parsed.hotpath_iterations, Some(42));
    assert!(parsed.strict);
}

#[test]
fn live_rust_4paths_produce_canonical_outputs_and_reject_tampering() {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let fixture = TempHotpathFixture::create("0.1.0".to_string()).expect("fixture");
    assert!(fixture.js_script_path.is_file());
    assert!(fixture.lock_path.is_file());
    assert!(fixture.skill_dir.join("SKILL.md").is_file());
    assert!(fixture.skill_dir.join("manifest.yaml").is_file());

    let res = run_rust_hotpaths_with_fixture(&fixture, &state, 20).expect("run 4 paths");
    for key in HOTPATH_KEYS {
        let ms = res.timings.get(key).expect("timing");
        assert!(ms.is_finite() && ms > 0.0, "{key} invalid ms: {ms}");
    }

    let env_val: Value =
        serde_json::from_str(&res.expected_outputs.sanitize_env).expect("sanitize_env json");
    assert_eq!(env_val["LC_ALL"], json!("C"));
    assert_eq!(env_val["AFDESK_TEST"], json!("1"));
    assert!(env_val.get("ANTHROPIC_API_KEY").is_none());
    assert!(env_val.get("OPENAI_BASE_URL").is_none());
    assert!(env_val.get("AWS_SECRET_ACCESS_KEY").is_none());

    assert!(
        res.expected_outputs.frame_rpc.ends_with("|lines=100"),
        "unexpected frame_rpc summary: {}",
        res.expected_outputs.frame_rpc
    );

    let lock_val: Value =
        serde_json::from_str(&res.expected_outputs.verify_lock).expect("verify_lock json");
    assert_eq!(lock_val["schema"], json!(1));
    assert_eq!(lock_val["releases"][0]["id"], json!("bench-skill"));
    assert_eq!(lock_val["releases"][0]["file_count"], json!(3));

    let skill_val: Value = serde_json::from_str(&res.expected_outputs.verify_skill_manifest)
        .expect("verify_skill_manifest json");
    assert_eq!(skill_val["name"], json!("bench-skill"));
    assert_eq!(skill_val["version"], json!("1.0.0"));
    assert_eq!(skill_val["inject"], json!(["references/guide.md"]));

    let valid_js = serde_json::to_vec(&json!({
        "timings": {
            "sanitize_env": res.timings.sanitize_env_ms + 1.0,
            "frame_rpc": res.timings.frame_rpc_ms + 1.0,
            "verify_lock": res.timings.verify_lock_ms + 1.0,
            "verify_skill_manifest": res.timings.verify_skill_manifest_ms + 1.0,
        },
        "outputs": {
            "sanitize_env": res.expected_outputs.sanitize_env,
            "frame_rpc": res.expected_outputs.frame_rpc,
            "verify_lock": res.expected_outputs.verify_lock,
            "verify_skill_manifest": res.expected_outputs.verify_skill_manifest,
        }
    }))
    .expect("json");
    let parsed = parse_js_hotpath_output(&valid_js, &res.expected_outputs, "bun").expect("parity");
    let parts =
        validate_rust_hotpaths_faster_than_js("bun", &res.timings, &parsed).expect("strict faster");
    assert_eq!(parts.len(), 4);

    for key in HOTPATH_KEYS {
        let mut tampered_outputs = json!({
            "sanitize_env": res.expected_outputs.sanitize_env,
            "frame_rpc": res.expected_outputs.frame_rpc,
            "verify_lock": res.expected_outputs.verify_lock,
            "verify_skill_manifest": res.expected_outputs.verify_skill_manifest,
        });
        tampered_outputs[key] = json!("corrupted");
        let bad_bytes = serde_json::to_vec(&json!({
            "timings": {
                "sanitize_env": 10.0,
                "frame_rpc": 10.0,
                "verify_lock": 10.0,
                "verify_skill_manifest": 10.0,
            },
            "outputs": tampered_outputs,
        }))
        .expect("json");
        let err = parse_js_hotpath_output(&bad_bytes, &res.expected_outputs, "node")
            .expect_err("must reject mismatch");
        assert!(err.contains("parity mismatch"), "{err}");
        assert!(err.contains(key), "{err}");
    }
}

#[test]
fn strict_gate_rejects_missing_runtimes_slow_paths_and_non_finite_timings() {
    let rust = HotpathTimings {
        sanitize_env_ms: 1.0,
        frame_rpc_ms: 2.0,
        verify_lock_ms: 3.0,
        verify_skill_manifest_ms: 4.0,
    };
    let fast_js = HotpathTimings {
        sanitize_env_ms: 5.0,
        frame_rpc_ms: 6.0,
        verify_lock_ms: 7.0,
        verify_skill_manifest_ms: 8.0,
    };

    let strict = GateArgs {
        strict: true,
        ..GateArgs::default()
    };
    let mut out = Vec::new();
    let err_missing_bun = check_js_hotpaths_gate_with(&strict, 50, &rust, &mut out, |prog| {
        if prog == "bun" {
            Ok(None)
        } else {
            Ok(Some(fast_js))
        }
    })
    .expect_err("missing bun");
    assert!(
        err_missing_bun.contains("bun unavailable"),
        "{err_missing_bun}"
    );

    out.clear();
    let err_missing_node = check_js_hotpaths_gate_with(&strict, 50, &rust, &mut out, |prog| {
        if prog == "node" {
            Ok(None)
        } else {
            Ok(Some(fast_js))
        }
    })
    .expect_err("missing node");
    assert!(
        err_missing_node.contains("node unavailable"),
        "{err_missing_node}"
    );

    for key in HOTPATH_KEYS {
        let mut slow_js = fast_js;
        match key {
            "sanitize_env" => slow_js.sanitize_env_ms = 0.9,
            "frame_rpc" => slow_js.frame_rpc_ms = 2.0,
            "verify_lock" => slow_js.verify_lock_ms = 2.9,
            _ => slow_js.verify_skill_manifest_ms = 3.5,
        }
        out.clear();
        let err_slow =
            check_js_hotpaths_gate_with(&strict, 50, &rust, &mut out, |_| Ok(Some(slow_js)))
                .expect_err("slow path");
        assert!(err_slow.contains("not strictly faster"), "{err_slow}");
        assert!(err_slow.contains(key), "{err_slow}");
    }

    let mut nan_js = fast_js;
    nan_js.verify_lock_ms = f64::NAN;
    out.clear();
    let err_nan = check_js_hotpaths_gate_with(&strict, 50, &rust, &mut out, |_| Ok(Some(nan_js)))
        .expect_err("nan timing");
    assert!(err_nan.contains("invalid bun timing"), "{err_nan}");
}

fn extract_js_function_body<'a>(src: &'a str, signature_prefix: &str) -> &'a str {
    let start = src
        .find(signature_prefix)
        .unwrap_or_else(|| panic!("missing JS function {signature_prefix}"));
    let open_brace = start
        + src[start..]
            .find('{')
            .unwrap_or_else(|| panic!("missing brace for {signature_prefix}"));
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut idx = open_brace;
    while idx < bytes.len() {
        match bytes[idx] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open_brace + 1..idx];
                }
            }
            _ => {}
        }
        idx += 1;
    }
    panic!("unclosed brace for {signature_prefix}");
}

#[test]
fn js_and_rust_hotpath_timers_exclude_parity_summary_work() {
    let src = js_hotpath_harness_source();

    let env_body = extract_js_function_body(src, "function sanitizeEnvOnce()");
    assert!(
        !env_body.contains(".sort(") && !env_body.contains("JSON.stringify("),
        "sanitizeEnvOnce must not serialize/sort inside timed work"
    );

    let rpc_body = extract_js_function_body(src, "function frameRpcStream(rawBytes)");
    assert!(
        rpc_body.contains("toString(\"utf8\")")
            && rpc_body.contains("Buffer.from(out, \"utf8\")")
            && !rpc_body.contains("sha256Hex(")
            && !rpc_body.contains("sortJson("),
        "frameRpcStream must decode/encode UTF-8 bytes and exclude hashing/sortJson from timed work"
    );

    let lock_body = extract_js_function_body(src, "function verifyLockOnce(root, file)");
    assert!(
        !lock_body.contains("JSON.stringify("),
        "verifyLockOnce must not JSON.stringify inside timed work"
    );

    let skill_body = extract_js_function_body(
        src,
        "function verifySkillManifestOnce(files, expectedSkillName)",
    );
    assert!(
        !skill_body.contains("JSON.stringify("),
        "verifySkillManifestOnce must not JSON.stringify inside timed work"
    );

    for wrapper in [
        "function bench(fn, summarize)",
        "function benchFrameRpc(streamBytes, summarize)",
    ] {
        let body = extract_js_function_body(src, wrapper);
        let loop_pos = body
            .find("for (let s = 0; s < numSamples; s++)")
            .unwrap_or_else(|| panic!("missing sampling loop in {wrapper}"));
        let t_pos = body
            .find("performance.now() - t0")
            .unwrap_or_else(|| panic!("missing timer diff in {wrapper}"));
        let s_pos = body
            .find("summarize(")
            .unwrap_or_else(|| panic!("missing summarize call in {wrapper}"));
        assert!(
            loop_pos < t_pos && t_pos < s_pos,
            "{wrapper} must collect numSamples before calling summarize"
        );
    }

    assert!(
        !src.contains("node:fs/promises") && !src.contains("await "),
        "JS hotpath harness must use synchronous node:fs matching Rust std::fs"
    );

    let res = run_rust_hotpaths_with_fixture(
        &TempHotpathFixture::create("0.1.0".to_string()).expect("fixture"),
        &LeaderBridgeState::new(LeaderBridgeConfig::from_env()),
        10,
    )
    .expect("rust hotpaths");
    let samples_payload = serde_json::to_string(&json!({
        "samples": {
            "sanitize_env": [1.2, 1.0, 1.4],
            "frame_rpc": [2.2, 2.0, 2.5],
            "verify_lock": [5.0, 4.0, 6.0],
            "verify_skill_manifest": [3.5, 3.0, 4.0],
        },
        "outputs": {
            "sanitize_env": res.expected_outputs.sanitize_env,
            "frame_rpc": res.expected_outputs.frame_rpc,
            "verify_lock": res.expected_outputs.verify_lock,
            "verify_skill_manifest": res.expected_outputs.verify_skill_manifest,
        }
    }))
    .expect("samples json");
    let parsed_samples =
        parse_js_hotpath_output(samples_payload.as_bytes(), &res.expected_outputs, "bun")
            .expect("parse samples array");
    assert_eq!(parsed_samples.sanitize_env_ms, 1.2);
    assert_eq!(parsed_samples.frame_rpc_ms, 2.2);
    assert_eq!(parsed_samples.verify_lock_ms, 5.0);
    assert_eq!(parsed_samples.verify_skill_manifest_ms, 3.5);

    let bad_samples_payload = serde_json::to_string(&json!({
        "samples": {
            "sanitize_env": [1.2, 0.0, 1.4],
            "frame_rpc": [2.2, 2.0, 2.5],
            "verify_lock": [5.0, 4.0, 6.0],
            "verify_skill_manifest": [3.5, 3.0, 4.0],
        },
        "outputs": {
            "sanitize_env": res.expected_outputs.sanitize_env,
            "frame_rpc": res.expected_outputs.frame_rpc,
            "verify_lock": res.expected_outputs.verify_lock,
            "verify_skill_manifest": res.expected_outputs.verify_skill_manifest,
        }
    }))
    .expect("bad samples json");
    let err_zero_sample = parse_js_hotpath_output(
        bad_samples_payload.as_bytes(),
        &res.expected_outputs,
        "node",
    )
    .expect_err("zero sample rejected");
    assert!(
        err_zero_sample.contains("node invalid timing") && err_zero_sample.contains("sanitize_env"),
        "{err_zero_sample}"
    );
}

#[test]
fn live_rust_bun_and_node_outputs_match_byte_for_byte() {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let mcp_version = probe_leader_mcp_version(&state).expect("probe af-leader-mcp version");
    let fixture = TempHotpathFixture::create(mcp_version).expect("create hotpath fixture");
    let rust_res = run_rust_hotpaths_with_fixture(&fixture, &state, 20).expect("run rust hotpaths");
    let js_env = sanitized_js_bench_env();

    let mut compared = 0usize;
    for prog in ["bun", "node"] {
        match measure_js_hotpaths_via_process(
            prog,
            &fixture,
            &rust_res.expected_outputs,
            20,
            &js_env,
        )
        .unwrap_or_else(|e| panic!("{prog} byte-equivalence parity failed: {e}"))
        {
            Some(js_timings) => {
                compared += 1;
                eprintln!(
                    "parity=4/4 runtime={prog} sanitize_env=({:.4}ms,{:.4}ms) frame_rpc=({:.4}ms,{:.4}ms) verify_lock=({:.4}ms,{:.4}ms) verify_skill_manifest=({:.4}ms,{:.4}ms)",
                    rust_res.timings.sanitize_env_ms,
                    js_timings.sanitize_env_ms,
                    rust_res.timings.frame_rpc_ms,
                    js_timings.frame_rpc_ms,
                    rust_res.timings.verify_lock_ms,
                    js_timings.verify_lock_ms,
                    rust_res.timings.verify_skill_manifest_ms,
                    js_timings.verify_skill_manifest_ms,
                );
            }
            None => {
                eprintln!("runtime={prog} unavailable");
            }
        }
    }
    assert!(
        compared >= 1,
        "at least one JS runtime (bun or node) must execute byte-equivalence check"
    );
    eprintln!(
        "compared={compared} parity=4/4 outputs: sanitize_env={}B frame_rpc={} verify_lock={}B verify_skill_manifest={}B",
        rust_res.expected_outputs.sanitize_env.len(),
        rust_res.expected_outputs.frame_rpc,
        rust_res.expected_outputs.verify_lock.len(),
        rust_res.expected_outputs.verify_skill_manifest.len(),
    );
}
