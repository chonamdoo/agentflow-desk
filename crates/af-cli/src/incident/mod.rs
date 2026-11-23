pub mod model;
pub mod publish;
#[cfg(test)]
mod publish_tests;
pub mod store;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use serde_json::json;

use crate::Outcome;
use crate::principal::{Principal, ScopeClass, classify_scope_detail, derive};

use model::{
    ContractId, DraftStatus, EvidenceSource, IncidentInput, NormalizedReasonCode,
    ObservationPointId, OwnerRepo,
};
use publish::{
    GhCliTransport, PublishAction, PublishRequest, PublishStore, RecurrenceProvenance,
    evaluate_reopen,
};
use store::IncidentStore;

pub const USAGE: &str = "usage: af incident report --occurrence <id> [--contract <id>] [--point <id>] [--reason <code>] [--source <src>] [--repo core|desk|both] [--cli-reproduced] [--core-snapshot-valid] [--desk-only] [--both-confirmed] [--sensitive] [--version <v>] [--kit-version <v>] [--binary-sha256 <hex>] [--observed-at <ts>] [--run <id>] [--alias <fp>] [--note <text>] [--json]\n\
                         | af incident ingest [--diag-dir <path>] [--json]\n\
                         | af incident list [--include-private] [--json]\n\
                         | af incident show <draft-id> [--json]\n\
                         | af incident reassign <draft-id> --repo core|desk|both [--status confirmed|investigating|unclassified] [--json]\n\
                         | af incident merge --into <target-id> --from <source-id> [--json]\n\
                         | af incident split <draft-id> --occurrence <id> [--occurrence <id> ...] [--json]\n\
                         | af incident link <draft-id> --issue <owner/repo#n> [--json]\n\
                         | af incident publish-config --target <owner/repo> --writer <id> [--registry <dir>] [--enable|--disable] [--json]\n\
                         | af incident approve <draft-id> --target <owner/repo> --action create|update|reopen [--issue <n>] [--json]\n\
                         | af incident publish <draft-id> --target <owner/repo> --action create|update|reopen --approval <id> [--issue <n>] [--json]\n\
                         | af incident publish-status [--json]";

#[derive(Clone, Debug)]
pub enum Verb {
    Report(IncidentInput),
    Ingest {
        diag_dir: Option<PathBuf>,
    },
    List {
        include_private: bool,
    },
    Show {
        draft_id: String,
    },
    Reassign {
        draft_id: String,
        owner_repo: OwnerRepo,
        status: Option<DraftStatus>,
    },
    Merge {
        target_id: String,
        source_id: String,
    },
    Split {
        draft_id: String,
        occurrences: Vec<String>,
    },
    Link {
        draft_id: String,
        issue_ref: String,
    },
    PublishConfig {
        target_repo: String,
        writer_id: String,
        registry_dir: Option<PathBuf>,
        enable: bool,
    },
    Approve {
        draft_id: String,
        target_repo: String,
        action: PublishAction,
        issue_number: Option<u64>,
    },
    Publish {
        draft_id: String,
        target_repo: String,
        action: PublishAction,
        approval_id: String,
        issue_number: Option<u64>,
    },
    PublishStatus,
    EvaluateReopen(RecurrenceProvenance),
}

pub fn is_help_args(rest: &[String]) -> bool {
    matches!(
        rest.first().map(String::as_str),
        Some("help" | "--help" | "-h")
    )
}

pub fn is_write_subcommand(sub: Option<&str>) -> Option<&'static str> {
    match sub {
        Some("report") => Some("incident report"),
        Some("ingest") => Some("incident ingest"),
        Some("reassign") => Some("incident reassign"),
        Some("merge") => Some("incident merge"),
        Some("split") => Some("incident split"),
        Some("link") => Some("incident link"),
        Some("publish-config") => Some("incident publish-config"),
        Some("approve") => Some("incident approve"),
        Some("publish") => Some("incident publish"),
        _ => None,
    }
}

pub fn parse(rest: &[&str]) -> Option<Verb> {
    let (&sub, tail) = rest.split_first()?;
    match sub {
        "report" => parse_report(tail),
        "ingest" => parse_ingest(tail),
        "list" => parse_list(tail),
        "show" => parse_show(tail),
        "reassign" => parse_reassign(tail),
        "merge" => parse_merge(tail),
        "split" => parse_split(tail),
        "link" => parse_link(tail),
        "publish-config" => parse_publish_config(tail),
        "approve" => parse_approve(tail),
        "publish" => parse_publish(tail),
        "publish-status" => parse_publish_status(tail),
        "evaluate-reopen" => parse_evaluate_reopen(tail),
        _ => None,
    }
}

fn parse_report(tail: &[&str]) -> Option<Verb> {
    let mut occurrence_id: Option<String> = None;
    let mut contract_id = ContractId::Unclassified;
    let mut observation_point_id = ObservationPointId::UserReportedUnclassified;
    let mut reason_code = NormalizedReasonCode::UserImpact;
    let mut source = EvidenceSource::UserReport;
    let mut first_observed_repo = OwnerRepo::Core;
    let mut cli_reproduced = false;
    let mut core_snapshot_valid = false;
    let mut desk_only_divergence = false;
    let mut both_repos_confirmed = false;
    let mut sensitive = false;
    let mut version = crate::VERSION.to_owned();
    let mut kit_version: Option<String> = None;
    let mut binary_sha256: Option<String> = None;
    let mut observed_at: Option<String> = None;
    let mut run_alias: Option<String> = None;
    let mut legacy_aliases: Vec<String> = Vec::new();
    let mut raw_note: Option<String> = None;

    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--occurrence" => {
                occurrence_id = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--contract" => {
                contract_id = ContractId::parse(tail.get(i + 1)?)?;
                i += 2;
            }
            "--point" => {
                observation_point_id = ObservationPointId::parse(tail.get(i + 1)?)?;
                i += 2;
            }
            "--reason" => {
                reason_code = NormalizedReasonCode::parse(tail.get(i + 1)?)?;
                i += 2;
            }
            "--source" => {
                source = EvidenceSource::parse(tail.get(i + 1)?)?;
                i += 2;
            }
            "--repo" => {
                first_observed_repo = OwnerRepo::parse(tail.get(i + 1)?)?;
                i += 2;
            }
            "--cli-reproduced" => {
                cli_reproduced = true;
                i += 1;
            }
            "--core-snapshot-valid" => {
                core_snapshot_valid = true;
                i += 1;
            }
            "--desk-only" => {
                desk_only_divergence = true;
                i += 1;
            }
            "--both-confirmed" => {
                both_repos_confirmed = true;
                i += 1;
            }
            "--sensitive" => {
                sensitive = true;
                i += 1;
            }
            "--version" => {
                version = (*tail.get(i + 1)?).to_owned();
                i += 2;
            }
            "--kit-version" => {
                kit_version = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--binary-sha256" => {
                binary_sha256 = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--observed-at" => {
                observed_at = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--run" => {
                run_alias = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--alias" => {
                legacy_aliases.push((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--note" => {
                raw_note = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--json" => i += 1,
            _ => return None,
        }
    }
    let occurrence_id = occurrence_id?;
    let observed_at = observed_at.unwrap_or_else(now_rfc3339_utc);
    Some(Verb::Report(IncidentInput {
        occurrence_id,
        contract_id,
        observation_point_id,
        reason_code,
        source,
        first_observed_repo,
        cli_reproduced,
        core_snapshot_valid,
        desk_only_divergence,
        both_repos_confirmed,
        sensitive,
        version,
        kit_version,
        binary_sha256,
        observed_at,
        run_alias,
        legacy_aliases,
        raw_note_for_sensitivity_check: raw_note,
    }))
}

fn parse_ingest(tail: &[&str]) -> Option<Verb> {
    let mut diag_dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--diag-dir" => {
                diag_dir = Some(PathBuf::from(tail.get(i + 1)?));
                i += 2;
            }
            "--json" => i += 1,
            _ => return None,
        }
    }
    Some(Verb::Ingest { diag_dir })
}

fn parse_list(tail: &[&str]) -> Option<Verb> {
    let mut include_private = false;
    for &arg in tail {
        match arg {
            "--include-private" => include_private = true,
            "--json" => {}
            _ => return None,
        }
    }
    Some(Verb::List { include_private })
}

fn parse_show(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    for &arg in tail {
        match arg {
            "--json" => {}
            a if !a.starts_with('-') && draft_id.is_none() => draft_id = Some(a.to_owned()),
            _ => return None,
        }
    }
    Some(Verb::Show {
        draft_id: draft_id?,
    })
}

fn parse_reassign(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    let mut owner_repo: Option<OwnerRepo> = None;
    let mut status: Option<DraftStatus> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--repo" => {
                owner_repo = Some(OwnerRepo::parse(tail.get(i + 1)?)?);
                i += 2;
            }
            "--status" => {
                status = Some(DraftStatus::parse(tail.get(i + 1)?)?);
                i += 2;
            }
            "--json" => i += 1,
            a if !a.starts_with('-') && draft_id.is_none() => {
                draft_id = Some(a.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    Some(Verb::Reassign {
        draft_id: draft_id?,
        owner_repo: owner_repo?,
        status,
    })
}

fn parse_merge(tail: &[&str]) -> Option<Verb> {
    let mut target_id: Option<String> = None;
    let mut source_id: Option<String> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--into" => {
                target_id = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--from" => {
                source_id = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--json" => i += 1,
            _ => return None,
        }
    }
    Some(Verb::Merge {
        target_id: target_id?,
        source_id: source_id?,
    })
}

fn parse_split(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    let mut occurrences: Vec<String> = Vec::new();
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--occurrence" => {
                occurrences.push((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--json" => i += 1,
            a if !a.starts_with('-') && draft_id.is_none() => {
                draft_id = Some(a.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    if occurrences.is_empty() {
        return None;
    }
    Some(Verb::Split {
        draft_id: draft_id?,
        occurrences,
    })
}

fn parse_link(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    let mut issue_ref: Option<String> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--issue" => {
                issue_ref = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--json" => i += 1,
            a if !a.starts_with('-') && draft_id.is_none() => {
                draft_id = Some(a.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    Some(Verb::Link {
        draft_id: draft_id?,
        issue_ref: issue_ref?,
    })
}

fn parse_publish_config(tail: &[&str]) -> Option<Verb> {
    let mut target_repo: Option<String> = None;
    let mut writer_id: Option<String> = None;
    let mut registry_dir: Option<PathBuf> = None;
    let mut enable = false;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--target" => {
                target_repo = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--writer" => {
                writer_id = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--registry" => {
                registry_dir = Some(PathBuf::from(tail.get(i + 1)?));
                i += 2;
            }
            "--enable" => {
                enable = true;
                i += 1;
            }
            "--disable" => {
                enable = false;
                i += 1;
            }
            "--json" => i += 1,
            _ => return None,
        }
    }
    Some(Verb::PublishConfig {
        target_repo: target_repo?,
        writer_id: writer_id?,
        registry_dir,
        enable,
    })
}

fn parse_approve(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    let mut target_repo: Option<String> = None;
    let mut action: Option<PublishAction> = None;
    let mut issue_number: Option<u64> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--target" => {
                target_repo = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--action" => {
                action = Some(PublishAction::parse(tail.get(i + 1)?)?);
                i += 2;
            }
            "--issue" => {
                issue_number = Some(tail.get(i + 1)?.parse::<u64>().ok()?);
                i += 2;
            }
            "--json" => i += 1,
            a if !a.starts_with('-') && draft_id.is_none() => {
                draft_id = Some(a.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    Some(Verb::Approve {
        draft_id: draft_id?,
        target_repo: target_repo?,
        action: action?,
        issue_number,
    })
}

fn parse_publish(tail: &[&str]) -> Option<Verb> {
    let mut draft_id: Option<String> = None;
    let mut target_repo: Option<String> = None;
    let mut action: Option<PublishAction> = None;
    let mut approval_id: Option<String> = None;
    let mut issue_number: Option<u64> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--target" => {
                target_repo = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--action" => {
                action = Some(PublishAction::parse(tail.get(i + 1)?)?);
                i += 2;
            }
            "--approval" => {
                approval_id = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--issue" => {
                issue_number = Some(tail.get(i + 1)?.parse::<u64>().ok()?);
                i += 2;
            }
            "--json" => i += 1,
            a if !a.starts_with('-') && draft_id.is_none() => {
                draft_id = Some(a.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    Some(Verb::Publish {
        draft_id: draft_id?,
        target_repo: target_repo?,
        action: action?,
        approval_id: approval_id?,
        issue_number,
    })
}

fn parse_publish_status(tail: &[&str]) -> Option<Verb> {
    for &arg in tail {
        if arg != "--json" {
            return None;
        }
    }
    Some(Verb::PublishStatus)
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_evaluate_reopen(tail: &[&str]) -> Option<Verb> {
    let mut prov = RecurrenceProvenance {
        binary_version: crate::VERSION.to_owned(),
        binary_sha256: None,
        kit_version: None,
        kit_sha256: None,
        desk_version: None,
        desk_sha256: None,
        provenance_verified: false,
        binary_fix_included: None,
        kit_fix_included: None,
        desk_fix_included: None,
        same_contract_violation: true,
    };
    let mut i = 0;
    while i < tail.len() {
        match tail[i] {
            "--binary-version" => {
                prov.binary_version = (*tail.get(i + 1)?).to_owned();
                i += 2;
            }
            "--binary-sha256" => {
                prov.binary_sha256 = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--kit-version" => {
                prov.kit_version = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--kit-sha256" => {
                prov.kit_sha256 = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--desk-version" => {
                prov.desk_version = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--desk-sha256" => {
                prov.desk_sha256 = Some((*tail.get(i + 1)?).to_owned());
                i += 2;
            }
            "--provenance-verified" => {
                prov.provenance_verified = true;
                i += 1;
            }
            "--binary-fix-included" => {
                prov.binary_fix_included = Some(parse_bool_flag(tail.get(i + 1)?)?);
                i += 2;
            }
            "--kit-fix-included" => {
                prov.kit_fix_included = Some(parse_bool_flag(tail.get(i + 1)?)?);
                i += 2;
            }
            "--desk-fix-included" => {
                prov.desk_fix_included = Some(parse_bool_flag(tail.get(i + 1)?)?);
                i += 2;
            }
            "--different-cause" => {
                prov.same_contract_violation = false;
                i += 1;
            }
            "--json" => i += 1,
            _ => return None,
        }
    }
    Some(Verb::EvaluateReopen(prov))
}

fn require_human_outside_scope(verb: &str) -> Result<(), (String, u8)> {
    require_outside_scope(verb)?;
    if derive() != Principal::Human {
        return Err((
            format!(
                "needs_human: `{verb}` requires a human principal outside execution scope; nothing was written"
            ),
            2,
        ));
    }
    Ok(())
}

fn require_outside_scope(verb: &str) -> Result<(), (String, u8)> {
    require_outside_scope_with(verb, || classify_scope_detail(None, None))
}

pub(crate) fn require_outside_scope_with(
    verb: &str,
    classify: impl FnOnce() -> (ScopeClass, Option<String>),
) -> Result<(), (String, u8)> {
    let (cls, detail) = classify();
    match cls {
        ScopeClass::Outside => Ok(()),
        ScopeClass::RoleScope => Err((
            format!(
                "forbidden_role: `{verb}` is forbidden inside a role scope; nothing was written"
            ),
            2,
        )),
        ScopeClass::WorkerLeaf | ScopeClass::ControlOrTaskLeaf | ScopeClass::StartScope => Err((
            format!(
                "forbidden_in_leaf: `{verb}` is forbidden inside an execution scope; nothing was written"
            ),
            2,
        )),
        ScopeClass::Error => Err((
            format!(
                "forbidden_in_leaf: scope classification failed ({}) — failing closed for `{verb}`; nothing was written",
                detail.as_deref().unwrap_or("unreadable scope")
            ),
            2,
        )),
    }
}

pub fn run(verb: Verb) -> Outcome {
    let store = IncidentStore::from_process()?;
    match verb {
        Verb::Report(input) => {
            require_outside_scope("incident report")?;
            let res = store.submit(&input)?;
            format_json(&res)
        }
        Verb::Ingest { diag_dir } => {
            require_outside_scope("incident ingest")?;
            let root = match diag_dir {
                Some(d) => d,
                None => {
                    let cwd = std::env::current_dir()
                        .map_err(|e| (format!("working directory: {e}"), 1))?;
                    let common = af_git::common_dir(&cwd)
                        .map_err(|e| (format!("git common dir: {e}"), 2))?;
                    crate::diag_store::diag_root(&common)
                }
            };
            let res = store.ingest_diagnostics(&root)?;
            format_json(&res)
        }
        Verb::List { include_private } => {
            if include_private {
                require_outside_scope("incident list --include-private")?;
            }
            let val = store.list(include_private)?;
            format_json(&val)
        }
        Verb::Show { draft_id } => {
            let allow_private = matches!(classify_scope_detail(None, None).0, ScopeClass::Outside);
            if !allow_private && draft_id.starts_with("priv-") {
                require_outside_scope("incident show")?;
            }
            let draft = store.show_scoped(&draft_id, allow_private)?;
            format_json(&draft)
        }
        Verb::Reassign {
            draft_id,
            owner_repo,
            status,
        } => {
            require_outside_scope("incident reassign")?;
            let draft = store.reassign(&draft_id, owner_repo, status)?;
            format_json(&draft)
        }
        Verb::Merge {
            target_id,
            source_id,
        } => {
            require_outside_scope("incident merge")?;
            let draft = store.merge(&target_id, &source_id)?;
            format_json(&draft)
        }
        Verb::Split {
            draft_id,
            occurrences,
        } => {
            require_outside_scope("incident split")?;
            let (kept, split_out) = store.split(&draft_id, &occurrences)?;
            format_json(&json!({
                "kept": kept,
                "split": split_out,
                "network_requests": 0,
            }))
        }
        Verb::Link {
            draft_id,
            issue_ref,
        } => {
            require_outside_scope("incident link")?;
            let draft = store.link(&draft_id, &issue_ref)?;
            format_json(&draft)
        }
        Verb::PublishConfig {
            target_repo,
            writer_id,
            registry_dir,
            enable,
        } => {
            require_human_outside_scope("incident publish-config")?;
            let pub_store = PublishStore::from_process()?;
            let cfg = pub_store.configure_target(
                &target_repo,
                &writer_id,
                registry_dir.as_deref(),
                enable,
            )?;
            format_json(&cfg)
        }
        Verb::Approve {
            draft_id,
            target_repo,
            action,
            issue_number,
        } => {
            require_human_outside_scope("incident approve")?;
            let pub_store = PublishStore::from_process()?;
            let rec = pub_store.approve(
                &draft_id,
                &target_repo,
                action,
                issue_number,
                &now_rfc3339_utc(),
            )?;
            format_json(&rec)
        }
        Verb::Publish {
            draft_id,
            target_repo,
            action,
            approval_id,
            issue_number,
        } => {
            require_outside_scope("incident publish")?;
            let pub_store = PublishStore::from_process()?;
            let mut transport = GhCliTransport;
            let now = now_rfc3339_utc();
            let req = PublishRequest {
                draft_id: &draft_id,
                target_repo: &target_repo,
                action,
                existing_issue_number: issue_number,
                approval_id: &approval_id,
                now_ts: &now,
            };
            let out = pub_store.publish_with_transport(&req, &mut transport)?;
            format_json(&out)
        }
        Verb::PublishStatus => {
            let pub_store = PublishStore::from_process()?;
            let cfg = pub_store.read_config()?;
            let ledger = pub_store.read_ledger()?;
            format_json(&json!({
                "config": cfg,
                "ledger": ledger,
            }))
        }
        Verb::EvaluateReopen(prov) => {
            let decision = evaluate_reopen(&prov);
            format_json(&json!({
                "decision": decision,
                "provenance": prov,
            }))
        }
    }
}

fn format_json<T: serde::Serialize>(val: &T) -> Outcome {
    let text =
        serde_json::to_string(val).map_err(|e| (format!("serialize incident output: {e}"), 1))?;
    Ok((format!("{text}\n"), 0))
}

fn now_rfc3339_utc() -> String {
    crate::now_rfc3339()
}
