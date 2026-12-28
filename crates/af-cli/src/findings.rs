//! The controller findings probe of a `findings` node (proposal
//! `docs/design/proposals/figure-out-graph.md` §3.1).
//!
//! `continue` calls [`probe`] when the active invocation is a `findings`
//! node without a bound `evidence.findings`. Every input is a controller
//! observation: the latest `evidence.tree` (its sha, `clean`, the changed
//! paths of base..HEAD and their truncation flag) and the report blob
//! `.agent-flow/findings.md` at that sha (`git ls-tree`/`cat-file` with the
//! pinned git). The checks, in order, are fail-closed:
//!
//! 1. the tree is clean and names its own target, else `not_clean`;
//! 2. the changed paths lie within the run's spec artifact and the report —
//!    a truncated list is never judged in scope: `code_changed`;
//! 3. the report is a regular blob at that sha, else `missing`;
//! 4. it is 1 B ‥ [`FINDINGS_MAX`] (`too_large`), UTF-8 (`not_utf8`) and
//!    not secret-shaped (`secret_shaped`).
//!
//! Exactly one `evidence.findings` is appended per probe, with ids, digests
//! and counts only — never the report text or an outside path. A bound
//! report's bytes are kept outside the ledger as `findings/<sha256>.md`.

use std::path::Path;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{EvidenceTree, FindingsUnbound, Payload};
use serde_json::json;

use crate::gitctl::Ctl;
use crate::interp::Ledger;

type Fail = (String, u8);

/// The report path (§3.1): one fixed file the worker commits.
pub const FINDINGS_PATH: &str = ".agent-flow/findings.md";
/// The largest report a run binds (kit constant, §3.1 "제안 64 KiB").
pub const FINDINGS_MAX: u64 = 64 * 1024;

/// The report blob at a sha, as far as the checks read it.
#[derive(Default)]
struct Blob {
    oid: Option<String>,
    bytes: u64,
    sha256: Option<String>,
    body: Option<Vec<u8>>,
}

/// The paths a figure-out commit may change: the run's spec artifact (every
/// baselined path, §9 R11 D-R14) and the report.
fn allowed(records: &[Record]) -> Vec<String> {
    let mut out: Vec<String> = records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::SpecBaselined(s) => Some(s.artifact_path.clone()),
            _ => None,
        })
        .collect();
    out.push(FINDINGS_PATH.to_owned());
    out
}

fn git(ctl: &Ctl, ws: &Path, args: &[&str]) -> Result<Vec<u8>, Fail> {
    ctl.observe(ws, args)
        .map_err(|e| (format!("findings probe: git {}: {e}", args[0]), 1))
}

/// Read the report blob at `sha` and add the codes its checks give.
fn report(
    ctl: &Ctl,
    ws: &Path,
    sha: &str,
    unbound: &mut Vec<FindingsUnbound>,
) -> Result<Blob, Fail> {
    let listing = git(
        ctl,
        ws,
        &["ls-tree", "-z", "--full-tree", sha, "--", FINDINGS_PATH],
    )?;
    // `<mode> SP <type> SP <oid> TAB <path>`: a regular file only (a link
    // or a directory at the path is no report).
    let entry = listing
        .split(|b| *b == 0)
        .filter(|e| !e.is_empty())
        .find_map(|e| {
            let text = std::str::from_utf8(e).ok()?;
            let (meta, path) = text.split_once('\t')?;
            let mut parts = meta.split(' ');
            let (mode, kind, oid) = (parts.next()?, parts.next()?, parts.next()?);
            (path == FINDINGS_PATH && kind == "blob" && matches!(mode, "100644" | "100755"))
                .then(|| oid.to_owned())
        });
    let Some(oid) = entry else {
        unbound.push(FindingsUnbound::Missing);
        return Ok(Blob::default());
    };
    let size = git(ctl, ws, &["cat-file", "-s", &oid])?;
    let bytes: u64 = String::from_utf8_lossy(&size)
        .trim()
        .parse()
        .map_err(|_| ("findings probe: git cat-file -s: no size".to_owned(), 1))?;
    let mut blob = Blob {
        oid: Some(oid.clone()),
        bytes,
        ..Blob::default()
    };
    if bytes == 0 || bytes > FINDINGS_MAX {
        unbound.push(FindingsUnbound::TooLarge);
        return Ok(blob);
    }
    let body = git(ctl, ws, &["cat-file", "blob", &oid])?;
    if body.len() as u64 != bytes {
        return Err((
            "findings probe: git cat-file blob: size changed".to_owned(),
            1,
        ));
    }
    blob.sha256 = Some(sha256_hex(&body));
    match std::str::from_utf8(&body) {
        Err(_) => unbound.push(FindingsUnbound::NotUtf8),
        Ok(text) if af_core::secret::secret_shaped(text).is_some() => {
            unbound.push(FindingsUnbound::SecretShaped);
        }
        Ok(_) => blob.body = Some(body),
    }
    Ok(blob)
}

/// Whether `text` contains an unresolved placeholder marker (`TODO`, `TBD`,
/// `FIXME`, `XXX`, `<fill-in>`, `[TBD]`) for `doc-stage1@1` verification.
pub fn has_unresolved_placeholder(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<fill-in>") || lower.contains("[tbd]") {
        return true;
    }
    for token in ["TODO", "TBD", "FIXME", "XXX"] {
        let mut rest = text;
        while let Some(pos) = rest.find(token) {
            let before_ok = pos == 0
                || !rest[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let after_idx = pos + token.len();
            let after_ok = after_idx == rest.len()
                || !rest[after_idx..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            if before_ok && after_ok {
                return true;
            }
            rest = &rest[after_idx..];
        }
    }
    false
}

fn baselined_spec_ids(records: &[Record]) -> Vec<String> {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::SpecBaselined(s) => Some(s.items.iter().map(|i| i.spec_id.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

fn is_spec_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn contains_spec_id(text: &str, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(offset) = text[start..].find(id) {
        let pos = start + offset;
        let after = pos + id.len();
        let before_ok = !text[..pos].chars().next_back().is_some_and(is_spec_id_char);
        let after_ok = !text[after..].chars().next().is_some_and(is_spec_id_char);
        if before_ok && after_ok {
            return true;
        }
        let step = text[pos..].chars().next().map_or(1, char::len_utf8);
        start = pos + step;
    }
    false
}

/// Deterministic document checks for `doc-stage1@1`: plain UTF-8 (no BOM/NUL),
/// zero unresolved placeholder tokens, and every baselined `spec_id` addressed.
pub fn check_doc_gates(body: &[u8], spec_ids: &[String], unbound: &mut Vec<FindingsUnbound>) {
    if body.starts_with(b"\xef\xbb\xbf") || body.contains(&0) {
        if !unbound.contains(&FindingsUnbound::NotUtf8) {
            unbound.push(FindingsUnbound::NotUtf8);
        }
        return;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        if !unbound.contains(&FindingsUnbound::NotUtf8) {
            unbound.push(FindingsUnbound::NotUtf8);
        }
        return;
    };
    if has_unresolved_placeholder(text) {
        unbound.push(FindingsUnbound::UnresolvedPlaceholder);
    }
    if spec_ids.iter().any(|id| !contains_spec_id(text, id)) {
        unbound.push(FindingsUnbound::SpecMissing);
    }
}

fn requires_doc_gates(records: &[Record], node_name: Option<&str>) -> bool {
    records.iter().any(|r| match &r.payload {
        Payload::BundlePinned(b) => match &b.graph.definition {
            None => b.graph.id == "doc-stage1",
            Some(def) => node_name.is_some_and(|name| {
                af_core::graph::from_value(def).is_ok_and(|g| {
                    g.node(name).is_some_and(|n| {
                        n.kind == af_core::graph::Kind::Findings
                            && n.params.get("doc_gates") == Some(&serde_json::Value::Bool(true))
                    })
                })
            }),
        },
        _ => false,
    })
}

/// The latest `evidence.tree` (any: a dirty one is `not_clean`).
fn latest_tree(records: &[Record]) -> Option<&EvidenceTree> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) => Some(t),
        _ => None,
    })
}

/// Run the probe for the `findings` invocation `invocation` against the int
/// ws `ws` and append its `evidence.findings` (the run lock is held by the
/// caller). Returns `bound`, `unbound:<codes>` or why nothing was recorded.
pub fn probe(l: &mut impl Ledger, ctl: &Ctl, ws: &Path, invocation: &str) -> Result<String, Fail> {
    let records = l.records();
    // Still this invocation's turn (another call may have recorded it).
    if af_core::next::findings_job(records).as_deref() != Some(invocation) {
        return Ok("superseded".to_owned());
    }
    let Some(tree) = latest_tree(records).cloned() else {
        return Ok("no_tree".to_owned());
    };
    let mut unbound = Vec::new();
    let mut outside = 0u64;
    let mut blob = Blob::default();
    if !tree.clean || tree.sha != tree.diff.target_oid {
        unbound.push(FindingsUnbound::NotClean);
    } else {
        let allowed = allowed(records);
        // Once the integration branch is the controller's (a fan-out run
        // after its first fan_out, proposal parallel-fanout §10.3), the
        // survey's commit is judged against the recorded integration head it
        // stands on: the integrated branches are the controller's, never the
        // orchestrator's code (orchestrate-mode §2).
        let state = af_core::next::fold(records);
        let chain = state.int_chain();
        let (paths, truncated) = match chain.last().filter(|_| state.fanned_out()) {
            Some(head) => {
                let out = git(
                    ctl,
                    ws,
                    &[
                        "diff-tree",
                        "-r",
                        "--name-only",
                        "-z",
                        "--no-renames",
                        head,
                        &tree.sha,
                    ],
                )?;
                let paths: Vec<String> = out
                    .split(|b| *b == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect();
                (paths, false)
            }
            None => (tree.changed_paths.clone(), tree.changed_paths_truncated),
        };
        outside = paths.iter().filter(|p| !allowed.contains(p)).count() as u64;
        // Fail closed: a truncated list is never judged within scope.
        if truncated || outside > 0 {
            unbound.push(FindingsUnbound::CodeChanged);
        }
        blob = report(ctl, ws, &tree.sha, &mut unbound)?;
        let active_node = state.invocation(invocation).map(|i| i.path.as_str());
        if requires_doc_gates(records, active_node)
            && let Some(body) = blob.body.as_deref()
        {
            let spec_ids = baselined_spec_ids(records);
            check_doc_gates(body, &spec_ids, &mut unbound);
        }
    }
    let codes: Vec<&str> = unbound.iter().map(|u| u.name()).collect();
    let payload = json!({
        "node_invocation": invocation,
        "sha": tree.sha,
        "blob_oid": blob.oid,
        "bytes": blob.bytes,
        "sha256": blob.sha256,
        "outside_paths": outside,
        "unbound": codes,
    });
    // The report a person will read is kept by digest, outside the ledger.
    if let (true, Some(body), Some(digest)) = (unbound.is_empty(), &blob.body, &blob.sha256) {
        l.write("findings", &format!("{digest}.md"), body)?;
    }
    l.push(crate::verify::rec("evidence.findings", payload))?;
    Ok(if codes.is_empty() {
        "bound".to_owned()
    } else {
        format!("unbound:{}", codes.join(","))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_stage1_gates_reject_bom_nul_placeholders_and_missing_spec_ids() {
        let spec_ids = vec!["S1".to_owned(), "S2".to_owned()];

        let mut u = Vec::new();
        check_doc_gates(
            b"# Report\nAddresses S1 and S2 cleanly.\n",
            &spec_ids,
            &mut u,
        );
        assert!(u.is_empty(), "{u:?}");

        let mut u_bom = Vec::new();
        check_doc_gates(b"\xef\xbb\xbfS1 S2\n", &spec_ids, &mut u_bom);
        assert_eq!(u_bom, vec![FindingsUnbound::NotUtf8]);

        let mut u_nul = Vec::new();
        check_doc_gates(b"S1 S2\0\n", &spec_ids, &mut u_nul);
        assert_eq!(u_nul, vec![FindingsUnbound::NotUtf8]);

        for bad in [
            "S1 S2 TODO: finish later",
            "S1 S2 TBD",
            "S1 S2 FIXME",
            "S1 S2 <fill-in>",
            "S1 S2 [TBD]",
        ] {
            let mut u_ph = Vec::new();
            check_doc_gates(bad.as_bytes(), &spec_ids, &mut u_ph);
            assert!(
                u_ph.contains(&FindingsUnbound::UnresolvedPlaceholder),
                "{bad} -> {u_ph:?}"
            );
        }

        let mut u_missing = Vec::new();
        check_doc_gates(b"Only addresses S1.\n", &spec_ids, &mut u_missing);
        assert_eq!(u_missing, vec![FindingsUnbound::SpecMissing]);
    }

    #[test]
    fn doc_stage1_spec_ids_require_token_boundaries() {
        let s1 = vec!["S1".to_owned()];
        for false_hit in [
            "Covers S10 cleanly.\n",
            "Covers AS1 cleanly.\n",
            "Covers S1-extra cleanly.\n",
            "Covers S1_v2 cleanly.\n",
            "Covers pre-S1 cleanly.\n",
        ] {
            let mut unbound = Vec::new();
            check_doc_gates(false_hit.as_bytes(), &s1, &mut unbound);
            assert_eq!(
                unbound,
                vec![FindingsUnbound::SpecMissing],
                "{false_hit} -> {unbound:?}"
            );
        }

        for valid in [
            "S1",
            "- S1: satisfied\n",
            "Addresses (S1) and S10.\n",
            "Mentioned `S1`.\n",
            "S10 first, then S1.\n",
        ] {
            let mut unbound = Vec::new();
            check_doc_gates(valid.as_bytes(), &s1, &mut unbound);
            assert!(unbound.is_empty(), "{valid} -> {unbound:?}");
        }

        let dashed = vec!["DOC-1".to_owned(), "S2".to_owned()];
        let mut u_dashed_miss = Vec::new();
        check_doc_gates(b"DOC-10 and S2.\n", &dashed, &mut u_dashed_miss);
        assert_eq!(u_dashed_miss, vec![FindingsUnbound::SpecMissing]);

        let mut u_dashed_hit = Vec::new();
        check_doc_gates(b"DOC-10, DOC-1, and S2.\n", &dashed, &mut u_dashed_hit);
        assert!(u_dashed_hit.is_empty(), "{u_dashed_hit:?}");
    }

    fn bundle_record(id: &str, definition: Option<serde_json::Value>) -> Record {
        let mut graph = json!({
            "id": id, "version": 1, "digest_source": "s", "digest_expanded": "e",
            "treatment_digest": "t", "subgraphs": {}, "node_types": {}, "prompts": {},
            "loader_format": "1", "source": null, "eval_status": "candidate",
            "selected_by": "explicit"
        });
        if let Some(def) = definition {
            graph["definition"] = def;
        }
        let payload = af_core::record::parse_payload(
            "bundle.pinned",
            json!({
                "graph": graph,
                "team": null, "skills": {}, "skills_placements": {},
                "profile": {
                    "stacks": [],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "d",
                    "effective_digest": "d"
                }
            }),
        )
        .unwrap();
        Record {
            seq: 1,
            ts: "t".into(),
            kind: "bundle.pinned".into(),
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).unwrap(),
            payload,
            hash: String::new(),
        }
    }

    #[test]
    fn requires_doc_gates_checks_builtin_and_custom_flag() {
        assert!(requires_doc_gates(
            &[bundle_record("doc-stage1", None)],
            Some("findings")
        ));
        assert!(requires_doc_gates(
            &[bundle_record("doc-stage1", None)],
            None
        ));
        assert!(!requires_doc_gates(
            &[bundle_record("figure-out", None)],
            Some("findings")
        ));

        let mut custom_on = af_core::graph::doc_stage1();
        custom_on.id = "my-doc-flow".into();
        custom_on.nodes[2]
            .params
            .insert("doc_gates".into(), json!(true));
        let on_rec = [bundle_record("my-doc-flow", Some(custom_on.to_value()))];
        assert!(requires_doc_gates(&on_rec, Some("findings")));
        assert!(!requires_doc_gates(&on_rec, None));

        let mut custom_off = af_core::graph::doc_stage1();
        custom_off.id = "my-doc-flow".into();
        custom_off.nodes[2]
            .params
            .insert("doc_gates".into(), json!(false));
        assert!(!requires_doc_gates(
            &[bundle_record("my-doc-flow", Some(custom_off.to_value()))],
            Some("findings")
        ));

        let mut custom_omitted = af_core::graph::doc_stage1();
        custom_omitted.id = "my-doc-flow".into();
        assert!(!requires_doc_gates(
            &[bundle_record(
                "my-doc-flow",
                Some(custom_omitted.to_value())
            )],
            Some("findings")
        ));

        let same_id_custom = af_core::graph::doc_stage1();
        assert!(!requires_doc_gates(
            &[bundle_record("doc-stage1", Some(same_id_custom.to_value()))],
            Some("findings")
        ));
    }

    #[test]
    fn requires_doc_gates_is_scoped_to_the_active_findings_node() {
        let mut graph = af_core::graph::doc_stage1();
        graph.id = "two-findings-doc".into();
        let mut outline = graph.nodes[2].clone();
        outline.name = "outline_check".into();
        outline.params.insert("doc_gates".into(), json!(false));
        let mut final_check = graph.nodes[2].clone();
        final_check.name = "final_check".into();
        final_check.params.insert("doc_gates".into(), json!(true));
        let mut outline_decide = graph.nodes[3].clone();
        outline_decide.name = "outline_decide".into();
        outline_decide
            .params
            .insert("display".into(), json!("outline_check"));
        graph.nodes[2] = final_check;
        graph.nodes[2].name = "final_check".into();
        graph.nodes[3]
            .params
            .insert("display".into(), json!("final_check"));
        graph.nodes.extend([outline, outline_decide]);
        let recs = [bundle_record("two-findings-doc", Some(graph.to_value()))];
        assert!(!requires_doc_gates(&recs, Some("outline_check")));
        assert!(requires_doc_gates(&recs, Some("final_check")));
        assert!(!requires_doc_gates(&recs, Some("work")));
        assert!(!requires_doc_gates(&recs, None));
    }
}
