#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::contract_parity_gate::{
    GENERATED_DIR, HAND_CONTRACTS_DIR, PENDING_PATH, check_repo, compare_object_pair, run_cli,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("workspace root")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("af-g2-{label}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir");
    for entry in fs::read_dir(src).expect("read_dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let from = entry.path();
        let to = dst.join(name);
        if from.is_dir() {
            copy_dir_recursive(&from, &to);
        } else {
            fs::copy(&from, &to).expect("copy file");
        }
    }
}

fn stage_live_copy(dst_root: &Path) {
    let ws = workspace_root();
    copy_dir_recursive(&ws.join(GENERATED_DIR), &dst_root.join(GENERATED_DIR));
    copy_dir_recursive(
        &ws.join(HAND_CONTRACTS_DIR),
        &dst_root.join(HAND_CONTRACTS_DIR),
    );
    fs::create_dir_all(dst_root.join("tools")).expect("mkdir tools");
    fs::copy(ws.join(PENDING_PATH), dst_root.join(PENDING_PATH)).expect("copy pending");
}

fn git_ok(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn live_workspace_contract_parity_gate_passes() {
    let root = workspace_root();
    let report = check_repo(&root, None);
    assert!(report.ok, "expected pass, errors: {:?}", report.errors);
    assert_eq!(report.checked_symbols, 41);
    assert_eq!(report.drift_count, 0);
    assert_eq!(report.pending_count, 0);
    assert!(report.unallowed_drifts.is_empty());
    assert!(report.stale_pending.is_empty());
}

#[test]
fn cli_json_and_bad_flags_handled() {
    let root = workspace_root();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_cli(
        &[
            "--repo-root".to_string(),
            root.display().to_string(),
            "--json".to_string(),
        ],
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["checkedSymbols"], 41);
    assert_eq!(parsed["pendingCount"], 0);

    let mut help_out = Vec::new();
    let mut help_err = Vec::new();
    assert_eq!(
        run_cli(&["--help".to_string()], &mut help_out, &mut help_err),
        0
    );

    let mut bad_out = Vec::new();
    let mut bad_err = Vec::new();
    assert_eq!(
        run_cli(&["--bogus".to_string()], &mut bad_out, &mut bad_err),
        2
    );
}

#[test]
fn disable_to_fail_generated_contract_drift_fails() {
    let tmp = TempDir::new("gen-drift");
    stage_live_copy(&tmp.path);
    let gen_host = tmp.path.join(GENERATED_DIR).join("host-mode.ts");
    fs::write(&gen_host, "export type HostMode = \"drifted\";\n").expect("mutate generated");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("generated TS contract drift (modified)")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_missing_enum_variant_field_const_and_extra_field_fail() {
    let tmp = TempDir::new("hand-drift");
    stage_live_copy(&tmp.path);

    let cap_file = tmp.path.join(HAND_CONTRACTS_DIR).join("capabilities.ts");
    let cap_orig = fs::read_to_string(&cap_file).expect("read cap");
    fs::write(&cap_file, cap_orig.replace("  \"af.gc_run\",\n", "")).expect("drop variant");
    let r_enum = check_repo(&tmp.path, None);
    assert!(!r_enum.ok);
    assert!(
        r_enum
            .unallowed_drifts
            .contains(&"capabilities.ts:CapabilityId:missing:af.gc_run".to_string()),
        "{:?}",
        r_enum
    );
    fs::write(&cap_file, &cap_orig).expect("restore cap");

    let host_file = tmp.path.join(HAND_CONTRACTS_DIR).join("host-mode.ts");
    let host_orig = fs::read_to_string(&host_file).expect("read host");
    fs::write(
        &host_file,
        host_orig.replace(
            "  instanceId: z.string().min(1),\n});\nexport type HostModeChangedPayload",
            "  extraField: z.string(),\n});\nexport type HostModeChangedPayload",
        ),
    )
    .expect("mutate payload");
    let r_obj = check_repo(&tmp.path, None);
    assert!(!r_obj.ok);
    assert!(
        r_obj
            .unallowed_drifts
            .contains(&"host-mode.ts:HostModeChangedPayload:missing_field:instanceId".to_string()),
        "{:?}",
        r_obj
    );
    assert!(
        r_obj
            .unallowed_drifts
            .contains(&"host-mode.ts:HostModeChangedPayload:extra_field:extraField".to_string()),
        "{:?}",
        r_obj
    );
    fs::write(&host_file, &host_orig).expect("restore host");

    let settings_file = tmp.path.join(HAND_CONTRACTS_DIR).join("settings.ts");
    let settings_orig = fs::read_to_string(&settings_file).expect("read settings");
    fs::write(
        &settings_file,
        settings_orig.replace(
            "export const READ_ALOUD_SUMMARY_MAX_CHARS = 220;",
            "export const READ_ALOUD_SUMMARY_MAX_CHARS = 999;",
        ),
    )
    .expect("mutate const");
    let r_const = check_repo(&tmp.path, None);
    assert!(!r_const.ok);
    assert!(
        r_const
            .unallowed_drifts
            .contains(&"settings.ts:READ_ALOUD_SUMMARY_MAX_CHARS:const_mismatch:999".to_string()),
        "{:?}",
        r_const
    );
    fs::write(&settings_file, &settings_orig).expect("restore settings");

    fs::write(
        &settings_file,
        settings_orig.replace(
            "export const UiLanguage = z.enum([\"en\", \"ko\"]);",
            "// export const UiLanguage = z.enum([\"en\", \"ko\"]);",
        ),
    )
    .expect("comment out export");
    let r_missing = check_repo(&tmp.path, None);
    assert!(!r_missing.ok);
    assert!(
        r_missing
            .errors
            .iter()
            .any(|e| e.contains("missing `export const UiLanguage`")),
        "{:?}",
        r_missing.errors
    );
}

#[test]
fn disable_to_fail_stale_pending_entry_fails() {
    let tmp = TempDir::new("stale-g2");
    stage_live_copy(&tmp.path);
    let pending_file = tmp.path.join(PENDING_PATH);
    fs::write(
        &pending_file,
        "G2-001\tcapabilities.ts:CapabilityId:missing:providers.agy_read_only\thand_written_zod_missing_af_protocol_capability_id\n",
    )
    .expect("seed stale pending entry");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(report.stale_pending.contains(&"G2-001".to_string()));
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("stale allowlist entry `G2-001`")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_shrink_only_and_base_ref_guard() {
    let tmp = TempDir::new("shrink-g2");
    stage_live_copy(&tmp.path);
    git_ok(&tmp.path, &["init", "-b", "main"]);
    git_ok(&tmp.path, &["config", "user.email", "test@example.com"]);
    git_ok(&tmp.path, &["config", "user.name", "Test"]);
    git_ok(&tmp.path, &["add", "app"]);
    git_ok(&tmp.path, &["commit", "-m", "pre-g2-bootstrap"]);

    let boot = check_repo(&tmp.path, Some("HEAD"));
    assert!(boot.ok, "errors: {:?}", boot.errors);
    assert_eq!(boot.base_pending_count, None);

    assert!(!check_repo(&tmp.path, Some("--upload-pack=evil")).ok);

    let cap_file = tmp.path.join(HAND_CONTRACTS_DIR).join("capabilities.ts");
    let cap_synced = fs::read_to_string(&cap_file).expect("read cap");
    fs::write(
        &cap_file,
        cap_synced.replace("  \"providers.agy_read_only\",\n", ""),
    )
    .expect("introduce G2-001 drift");
    let host_file = tmp.path.join(HAND_CONTRACTS_DIR).join("host-mode.ts");
    let host_synced = fs::read_to_string(&host_file).expect("read host-mode");
    fs::write(
        &host_file,
        host_synced.replace("  reason: z.string().optional(),\n", ""),
    )
    .expect("introduce G2-002 drift");
    let pending_file = tmp.path.join(PENDING_PATH);
    let baseline_pending = concat!(
        "G2-001\tcapabilities.ts:CapabilityId:missing:providers.agy_read_only\tdemo\n",
        "G2-002\thost-mode.ts:HostStatusResponse:missing_field:reason\tdemo\n",
    );
    fs::write(&pending_file, baseline_pending).expect("write baseline pending");

    git_ok(&tmp.path, &["add", "."]);
    git_ok(&tmp.path, &["commit", "-m", "g2-base"]);

    let settings_file = tmp.path.join(HAND_CONTRACTS_DIR).join("settings.ts");
    let settings_orig = fs::read_to_string(&settings_file).expect("read settings");
    fs::write(
        &settings_file,
        settings_orig.replace("\"ko\"", "\"ko\", \"ja\""),
    )
    .expect("add extra lang");
    fs::write(
        &pending_file,
        format!("{baseline_pending}G2-003\tsettings.ts:UiLanguage:extra:ja\tdemo\n"),
    )
    .expect("grow pending");

    let grow = check_repo(&tmp.path, Some("HEAD"));
    assert!(!grow.ok);
    assert!(
        grow.errors
            .iter()
            .any(|e| e.contains("shrink-only violation against `HEAD`: new pending ID `G2-003`")),
        "{:?}",
        grow.errors
    );

    fs::write(&settings_file, &settings_orig).expect("restore settings");
    fs::write(&cap_file, &cap_synced).expect("fix G2-001");
    fs::write(
        &pending_file,
        "G2-002\thost-mode.ts:HostStatusResponse:missing_field:reason\tdemo\n",
    )
    .expect("shrink pending");

    let shrunk = check_repo(&tmp.path, Some("HEAD"));
    assert!(shrunk.ok, "errors: {:?}", shrunk.errors);
    assert_eq!(shrunk.pending_count, 1);
    assert_eq!(shrunk.base_pending_count, Some(2));
}

#[test]
fn r1_field_shape_and_literal_drift_rejected() {
    let tmp = TempDir::new("r1-shape");
    stage_live_copy(&tmp.path);
    let host_mode = tmp.path.join(HAND_CONTRACTS_DIR).join("host-mode.ts");
    let orig = fs::read_to_string(&host_mode).expect("read host-mode");
    let mutated = orig
        .replace(
            "  headlessHost: z.boolean(),",
            "  headlessHost: z.boolean().nullable().optional(),",
        )
        .replace("  ok: z.literal(true),", "  ok: z.boolean(),");
    assert_ne!(mutated, orig);
    fs::write(&host_mode, mutated).expect("write mutated");

    let r = check_repo(&tmp.path, None);
    assert!(!r.ok);
    assert!(
        r.unallowed_drifts
            .contains(&"host-mode.ts:HostStatusResponse:field_mismatch:headlessHost".to_string()),
        "{:?}",
        r.unallowed_drifts
    );
    assert!(
        r.unallowed_drifts
            .contains(&"host-mode.ts:HostResumeResponse:field_mismatch:ok".to_string()),
        "{:?}",
        r.unallowed_drifts
    );
}

#[test]
fn r1_capability_union_and_nested_error_body_checked() {
    let tmp = TempDir::new("r1-cap-union");
    stage_live_copy(&tmp.path);
    let cap = tmp.path.join(HAND_CONTRACTS_DIR).join("capabilities.ts");
    let orig = fs::read_to_string(&cap).expect("read capabilities");
    let mutated = orig
        .replace(
            "reason: CapabilityUnavailableReason }),",
            "reason: CapabilityUnavailableReason.optional() }),",
        )
        .replace(
            "    reason: CapabilityUnavailableReason,",
            "    reason: z.string(),",
        );
    assert_ne!(mutated, orig);
    fs::write(&cap, mutated).expect("write mutated");

    let r = check_repo(&tmp.path, None);
    assert!(!r.ok);
    assert!(
        r.unallowed_drifts.contains(
            &"capabilities.ts:CapabilityState.unavailable:field_mismatch:reason".to_string()
        ),
        "{:?}",
        r.unallowed_drifts
    );
    assert!(
        r.unallowed_drifts.contains(
            &"capabilities.ts:CapabilityUnavailableErrorBody:field_mismatch:reason".to_string()
        ),
        "{:?}",
        r.unallowed_drifts
    );
}

#[test]
fn r1_checks_and_input_consts_plus_chain_arrow_and_pending_collision_rejected() {
    let tmp = TempDir::new("r1-misc");
    stage_live_copy(&tmp.path);
    let checks = tmp.path.join(HAND_CONTRACTS_DIR).join("checks.ts");
    let checks_orig = fs::read_to_string(&checks).expect("read checks");
    fs::write(
        &checks,
        checks_orig.replace("MAX_REVIEW_ROUNDS - 1", "MAX_REVIEW_ROUNDS + 1"),
    )
    .expect("mutate checks");
    let r_checks = check_repo(&tmp.path, None);
    assert!(!r_checks.ok);
    assert!(
        r_checks
            .unallowed_drifts
            .contains(&"checks.ts:MAX_FACTORY_FIX_ATTEMPTS:const_mismatch:4".to_string()),
        "{:?}",
        r_checks.unallowed_drifts
    );
    fs::write(&checks, checks_orig).expect("restore checks");

    let input = tmp.path.join(HAND_CONTRACTS_DIR).join("input.ts");
    let input_orig = fs::read_to_string(&input).expect("read input");
    fs::write(
        &input,
        format!(
            "export const HelperFn: (x: number) => void = () => {{}};\n{}",
            input_orig.replace("= 4;", "= 12;")
        ),
    )
    .expect("mutate input");
    let r_input = check_repo(&tmp.path, None);
    assert!(!r_input.ok);
    assert!(
        r_input
            .unallowed_drifts
            .contains(&"input.ts:MAX_ATTACHMENTS_PER_MESSAGE:const_mismatch:12".to_string()),
        "{:?}",
        r_input.unallowed_drifts
    );
    fs::write(&input, input_orig).expect("restore input");

    let host_mode = tmp.path.join(HAND_CONTRACTS_DIR).join("host-mode.ts");
    let hm_orig = fs::read_to_string(&host_mode).expect("read host-mode");
    let mutated_extend = hm_orig.replace(
        "  restarting: z.literal(true),\n});",
        "  restarting: z.literal(true),\n}).extend({ extra: z.string() });",
    );
    assert_ne!(mutated_extend, hm_orig);
    fs::write(&host_mode, mutated_extend).expect("mutate extend");
    let r_extend = check_repo(&tmp.path, None);
    assert!(!r_extend.ok);
    assert!(
        r_extend
            .errors
            .iter()
            .any(|e| e.contains("trailing expression")),
        "{:?}",
        r_extend.errors
    );
    fs::write(&host_mode, hm_orig).expect("restore host-mode");

    let pending = tmp.path.join(PENDING_PATH);
    fs::write(
        &pending,
        concat!(
            "G2-001\thost-mode.ts:HostMode:extra:a\tfirst\n",
            "G2-0001\thost-mode.ts:HostMode:extra:x\tdup\n",
        ),
    )
    .expect("write collision");
    let r_coll = check_repo(&tmp.path, None);
    assert!(!r_coll.ok);
    assert!(
        r_coll
            .errors
            .iter()
            .any(|e| e.contains("duplicate pending ID `G2-0001`")),
        "{:?}",
        r_coll.errors
    );
}

#[test]
fn r3_nested_collection_nullability_and_optionality_rejected() {
    let tmp = TempDir::new("r3-nested-shape");
    stage_live_copy(&tmp.path);
    let cap = tmp.path.join(HAND_CONTRACTS_DIR).join("capabilities.ts");
    let orig = fs::read_to_string(&cap).expect("read capabilities");

    let nullable_val = orig.replace(
        "items: z.record(z.string(), CapabilityState.catch(UNKNOWN_CAPABILITY)),",
        "items: z.record(z.string(), CapabilityState.catch(UNKNOWN_CAPABILITY).nullable()),",
    );
    assert_ne!(nullable_val, orig);
    fs::write(&cap, nullable_val).expect("write nullable record value");
    let r_null = check_repo(&tmp.path, None);
    assert!(
        !r_null.ok
            && r_null
                .unallowed_drifts
                .contains(&"capabilities.ts:Capabilities:field_mismatch:items".to_string()),
        "expected Capabilities.items field_mismatch for .nullable() value; drifts={:?}, errors={:?}",
        r_null.unallowed_drifts,
        r_null.errors
    );

    let optional_val = orig.replace(
        "items: z.record(z.string(), CapabilityState.catch(UNKNOWN_CAPABILITY)),",
        "items: z.record(z.string(), CapabilityState.catch(UNKNOWN_CAPABILITY).optional()),",
    );
    fs::write(&cap, optional_val).expect("write optional record value");
    let r_opt = check_repo(&tmp.path, None);
    assert!(
        !r_opt.ok
            && r_opt
                .unallowed_drifts
                .contains(&"capabilities.ts:Capabilities:field_mismatch:items".to_string()),
        "expected Capabilities.items field_mismatch for .optional() value; drifts={:?}, errors={:?}",
        r_opt.unallowed_drifts,
        r_opt.errors
    );
    fs::write(&cap, &orig).expect("restore capabilities");

    let arr_drifts_null = compare_object_pair(
        "export type Demo = { tags: string[] };",
        "export const Demo = z.object({ tags: z.array(z.string().nullable()) });",
        "demo.ts",
        "Demo",
    )
    .expect("compare array nullable");
    assert_eq!(arr_drifts_null, vec!["demo.ts:Demo:field_mismatch:tags"]);

    let arr_drifts_opt = compare_object_pair(
        "export type Demo = { tags: string[] };",
        "export const Demo = z.object({ tags: z.array(z.string().optional()) });",
        "demo.ts",
        "Demo",
    )
    .expect("compare array optional");
    assert_eq!(arr_drifts_opt, vec!["demo.ts:Demo:field_mismatch:tags"]);

    let arr_match = compare_object_pair(
        "export type Demo = { tags: (string | null)[] };",
        "export const Demo = z.object({ tags: z.array(z.string().nullable()) });",
        "demo.ts",
        "Demo",
    )
    .expect("compare matching nullable array");
    assert!(arr_match.is_empty(), "{arr_match:?}");

    let rec_match = compare_object_pair(
        "export type Demo = { items: { [key in string]: CapabilityState | null } };",
        "export const Demo = z.object({ items: z.record(z.string(), CapabilityState.nullable()) });",
        "demo.ts",
        "Demo",
    )
    .expect("compare matching nullable record");
    assert!(rec_match.is_empty(), "{rec_match:?}");
}

#[test]
fn feature_discovery_parity_rejects_field_type_enum_nullable_and_const_drift() {
    let tmp = TempDir::new("feature-discovery-drift");
    stage_live_copy(&tmp.path);
    let fd_file = tmp
        .path
        .join(HAND_CONTRACTS_DIR)
        .join("feature-discovery.ts");
    let orig = fs::read_to_string(&fd_file).expect("read feature-discovery");

    let mutated = orig
        .replace("  conversationId: z.string().min(1),\n", "")
        .replace("  online: z.boolean(),", "  online: z.string(),")
        .replace(
            "  presenceExpiresInMs: z.number().int().nonnegative(),",
            "  presenceExpiresInMs: z.string(),",
        )
        .replace(
            "z.enum([\"calendar_busy\", \"contact_selected\"])",
            "z.enum([\"calendar_busy\"])",
        )
        .replace(
            "  reason: FeatureSettingReasonSchema.nullable(),",
            "  reason: FeatureSettingReasonSchema,",
        )
        .replace(
            "export const FEATURE_STATUS_SCHEMA = 1;",
            "export const FEATURE_STATUS_SCHEMA = 2;",
        );
    assert_ne!(mutated, orig);
    fs::write(&fd_file, mutated).expect("write mutated feature-discovery");

    let r = check_repo(&tmp.path, None);
    assert!(!r.ok);
    for expected in [
        "feature-discovery.ts:DeviceDiscoveryRequest:missing_field:conversationId",
        "feature-discovery.ts:DeviceDiscoveryResponse:field_mismatch:online",
        "feature-discovery.ts:DeviceDiscoveryResponse:field_mismatch:presenceExpiresInMs",
        "feature-discovery.ts:DeviceQueryKind:missing:contact_selected",
        "feature-discovery.ts:FeatureSettingStatus:field_mismatch:reason",
        "feature-discovery.ts:FEATURE_STATUS_SCHEMA:const_mismatch:2",
    ] {
        assert!(
            r.unallowed_drifts.contains(&expected.to_string()),
            "missing expected drift `{expected}`; got {:?}",
            r.unallowed_drifts
        );
    }

    fs::write(&fd_file, &orig).expect("restore feature-discovery");
    let gen_fd = tmp.path.join(GENERATED_DIR).join("feature-discovery.ts");
    let gen_orig = fs::read_to_string(&gen_fd).expect("read generated feature-discovery");
    fs::write(
        &gen_fd,
        gen_orig.replace(
            "export type FeatureSettingStatus =",
            "export type RenamedFeatureSettingStatus =",
        ),
    )
    .expect("mutate generated type name");
    let r_gen = check_repo(&tmp.path, None);
    assert!(!r_gen.ok);
    assert!(
        r_gen
            .errors
            .iter()
            .any(|e| e.contains("generated TS contract drift (modified): app/apps/web/src/generated/contracts/feature-discovery.ts")),
        "{:?}",
        r_gen.errors
    );
}
