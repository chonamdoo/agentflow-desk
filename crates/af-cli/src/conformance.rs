//! Host conformance grades — display only (design §32.x
//! `feat/1b-host-conformance`, §8.2; multi r1 §4.4·§4.5; #295).
//!
//! The embedded `assets/conformance.json` records, per host, the L-D/L-H
//! state of C01–C21, the measurements and the grades derived from them. A row
//! counts only while its `adapter_digest` is this binary's adapter
//! declaration (the `(adapter ↔ kit)` key); otherwise it is `stale` and no
//! grade is shown. Nothing here is an input of `next()`, a gate or run
//! admission: `start` records the grade, the `status` card shows the record,
//! `doctor` reports the rows.

use af_decl::conformance::{self, Conformance, HostRow, ROLES};
use af_host::Host;
use serde_json::{Value, json};

use crate::Outcome;

pub fn embedded() -> Result<Conformance, String> {
    let bytes = af_install::asset_bytes("conformance.json")
        .ok_or_else(|| "embedded conformance.json is missing".to_owned())?;
    conformance::parse(bytes, "conformance.json").map_err(|e| e.to_string())
}

/// sha256 of the canonical JSON of the adapter declaration; `None` without one.
pub fn adapter_digest(host: Host) -> Option<String> {
    let caps = af_host::caps::capabilities(host)?;
    let value = serde_json::to_value(caps).expect("capabilities serialise");
    Some(af_decl::canonical_digest(&value))
}

fn grade_rank(grade: &str) -> u8 {
    match grade {
        "full" => 2,
        "degraded" => 1,
        _ => 0,
    }
}

/// The derivation rule of §32.x (`ld_ok`, `measured`, `complete`).
pub fn derive(host: Host, row: &HostRow) -> (Vec<(String, String)>, bool, Option<String>) {
    let caps = af_host::caps::capabilities(host);
    let ld_ok = row.checks.values().all(|c| c.ld != "no_adapter");
    let lh: Vec<&str> = row
        .checks
        .values()
        .map(|c| c.lh.as_str())
        .filter(|v| *v != "not_applicable")
        .collect();
    let measured = !lh.is_empty() && lh.iter().all(|v| *v == "pass");
    let complete = row.checks.values().all(|c| c.ld != "deferred");
    let grades = ROLES
        .iter()
        .map(|role| {
            let available = caps.as_ref().is_some_and(|c| match *role {
                "session" => c.roles.session.available,
                "worker" => c.roles.worker.available,
                _ => c.roles.reviewer.available,
            });
            let delta = caps.as_ref().is_some_and(|c| !c.degraded_delta.is_empty());
            let grade = if !available || !ld_ok {
                "unsupported"
            } else if delta || !measured || !complete {
                "degraded"
            } else {
                "full"
            };
            ((*role).to_owned(), grade.to_owned())
        })
        .collect();
    let last = row
        .measurements
        .iter()
        .filter(|m| m.check != "probe")
        .max_by(|a, b| a.date.cmp(&b.date))
        .and_then(|m| m.host_version.clone());
    (grades, measured, last)
}

/// A host's row when it belongs to this binary's adapter (`None` = stale or absent).
/// A row whose grades do not follow from its own checks is treated the same way.
fn current(c: &Conformance, host: Host) -> Option<&HostRow> {
    let row = c.hosts.get(host.name())?;
    if row.adapter_digest != adapter_digest(host) {
        return None;
    }
    let (grades, measured, last) = derive(host, row);
    let same = grades
        .iter()
        .all(|(role, grade)| row.grades.get(role) == Some(grade))
        && row.measured == measured
        && row.last_verified_version == last;
    same.then_some(row)
}

/// `run.created.host_compat{roles, grade, last_verified_version}` for `host`:
/// the available roles, the lowest of their grades, the row's last verified
/// version. A stale row or no available role records `grade: null`.
pub fn host_compat(host: Host) -> (Vec<String>, Option<String>, Option<String>) {
    let roles: Vec<String> = af_host::caps::capabilities(host)
        .map(|c| {
            [
                ("session", c.roles.session.available),
                ("worker", c.roles.worker.available),
                ("reviewer", c.roles.reviewer.available),
            ]
            .into_iter()
            .filter(|(_, available)| *available)
            .map(|(role, _)| role.to_owned())
            .collect()
        })
        .unwrap_or_default();
    let Ok(c) = embedded() else {
        return (roles, None, None);
    };
    let Some(row) = current(&c, host) else {
        return (roles, None, None);
    };
    let grade = roles
        .iter()
        .filter_map(|r| row.grades.get(r))
        .min_by_key(|g| grade_rank(g))
        .cloned();
    (roles, grade, row.last_verified_version.clone())
}

fn host_view(c: &Conformance, host: Host, registered: bool) -> (Value, Vec<String>) {
    let row = &c.hosts[host.name()];
    let stale = current(c, host).is_none();
    let caps = af_host::caps::capabilities(host);
    let mut roles = serde_json::Map::new();
    for role in ROLES {
        let available = caps.as_ref().is_some_and(|c| match role {
            "session" => c.roles.session.available,
            "worker" => c.roles.worker.available,
            _ => c.roles.reviewer.available,
        });
        let grade = if stale {
            Value::Null
        } else {
            json!(row.grades[role])
        };
        roles.insert(
            role.to_owned(),
            json!({"available": available, "grade": grade}),
        );
    }
    let count =
        |f: &dyn Fn(&conformance::Check) -> bool| row.checks.values().filter(|c| f(c)).count();
    let mut counts = serde_json::Map::new();
    for value in conformance::LD {
        counts.insert(value.to_owned(), json!(count(&|c| c.ld == value)));
    }
    for value in conformance::LH {
        counts.insert(format!("lh_{value}"), json!(count(&|c| c.lh == value)));
    }
    let mut warnings = Vec::new();
    if registered {
        if stale {
            warnings.push(format!(
                "{}: the conformance row does not match this binary's adapter (stale) — no grade is shown",
                host.name()
            ));
        } else {
            for role in ROLES {
                let available = roles[role]["available"].as_bool().unwrap_or(false);
                let grade = row.grades[role].as_str();
                if !available || grade == "full" {
                    continue;
                }
                let mut why = Vec::new();
                if caps.is_none() {
                    why.push("no adapter in this kit");
                }
                if row.checks.values().any(|c| c.ld == "deferred") {
                    why.push("checks deferred to later PRs");
                }
                if !row.measured {
                    why.push("not every host check measured (L-H)");
                }
                if !row.delta.is_empty() {
                    why.push("degraded delta");
                }
                let why = why.join(", ");
                warnings.push(format!(
                    "{}: {role} {grade} — {why}; grades are display only and never block a run",
                    host.name()
                ));
            }
        }
    }
    (
        json!({
            "host": host.name(),
            "registered": registered,
            "adapter": caps.is_some(),
            "stale": stale,
            "roles": roles,
            "measured": row.measured,
            "last_verified_version": row.last_verified_version,
            "checks": counts,
        }),
        warnings,
    )
}

/// `af doctor` — the conformance part (§32.x skeleton; the rest is PR 8).
/// Read only: the installed kit.json, the embedded record.
pub fn doctor() -> Outcome {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("doctor: not inside a git repository".to_owned(), 2))?;
    let leader = af_install::target::leader_of(&common).ok_or_else(|| {
        (
            "doctor: the repository has no leader checkout (a bare or separate git dir)".to_owned(),
            2,
        )
    })?;
    let layout = af_install::kitjson::Layout::new(&leader, &common);
    let (installed, registered): (bool, Vec<String>) = match af_install::kitjson::read(&layout) {
        af_install::kitjson::Installed::Present(record) => (
            true,
            record.value["hooks"]["hosts"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        ),
        af_install::kitjson::Installed::Missing => (false, Vec::new()),
        af_install::kitjson::Installed::Damaged(why) => {
            return Err((
                format!(
                    "doctor: the installation could not be verified: {why} (repair with `af install --recover`)"
                ),
                2,
            ));
        }
    };
    let c = embedded().map_err(|e| (format!("doctor: {e}"), 1))?;
    let mut hosts = Vec::new();
    let mut warnings = Vec::new();
    if !installed {
        warnings.push("agent-flow is not installed in this repository (`af install`)".to_owned());
    }
    for host in af_host::KNOWN_HOSTS {
        let (view, w) = host_view(&c, host, registered.iter().any(|h| h == host.name()));
        hosts.push(view);
        warnings.extend(w);
    }
    let body = json!({"doctor": {
        "kit_version": crate::VERSION,
        "installed": installed,
        "conformance": {"schema": 1, "hosts": hosts},
        "warnings": warnings,
    }});
    let code = if warnings.is_empty() { 0 } else { 1 };
    Ok((
        format!("{}\n", serde_json::to_string(&body).expect("serialises")),
        code,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_record_parses_and_matches_this_binary() {
        let c = embedded().expect("embedded conformance.json");
        for host in af_host::KNOWN_HOSTS {
            let row = &c.hosts[host.name()];
            assert_eq!(row.adapter_digest, adapter_digest(host), "{host:?}");
            let (grades, measured, last) = derive(host, row);
            for (role, grade) in grades {
                assert_eq!(row.grades[&role], grade, "{host:?} {role}");
            }
            assert_eq!(row.measured, measured, "{host:?}");
            assert_eq!(row.last_verified_version, last, "{host:?}");
        }
    }

    #[test]
    fn host_compat_records_available_roles_and_the_lowest_grade() {
        let (roles, grade, _) = host_compat(Host::Claude);
        assert_eq!(roles, ["session", "worker", "reviewer"]);
        assert_eq!(grade.as_deref(), Some("degraded"));
        let (roles, grade, _) = host_compat(Host::Generic);
        assert_eq!(roles, ["session"]);
        assert_eq!(grade.as_deref(), Some("degraded"));
        // §32.x feat/1b-codex-omp-adapters: Pi has a fixture-only adapter.
        let (roles, grade, last) = host_compat(Host::Pi);
        assert_eq!(roles, ["session", "worker"]);
        assert_eq!(grade.as_deref(), Some("degraded"));
        assert!(last.is_none());
    }
}
