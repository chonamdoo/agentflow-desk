//! `assets/conformance.json` — the shipped host conformance record (design
//! §32.x `feat/1b-host-conformance`, §8.2; multi r1 §4.4). Read strictly like
//! every declaration file (G-P15): every level is a closed mapping, the host
//! set is the closed host enum, the check set is C01–C24, and the closed value
//! sets are checked. The record is display data: nothing reads it as a
//! decision input.

use std::collections::BTreeMap;

use serde_json::Value as J;

use crate::schema::{Cx, R, hex, index, obj, one_of, schema_one, seq, string, text, uint};
use crate::yaml::{self, Node, Value};

/// The closed host enum, in its declared order (design §3).
pub const HOSTS: [&str; 6] = ["claude", "codex", "omp", "pi", "agy", "generic"];
pub const ROLES: [&str; 3] = ["session", "worker", "reviewer"];
pub const LD: [&str; 4] = ["pass", "not_applicable", "deferred", "no_adapter"];
pub const LH: [&str; 5] = [
    "pass",
    "fail",
    "inconclusive",
    "unmeasured",
    "not_applicable",
];
pub const GRADES: [&str; 3] = ["full", "degraded", "unsupported"];
pub const PROJECTION_SCHEMA: u64 = 1;

/// `C01` … `C24`.
pub fn check_ids() -> Vec<String> {
    (1..=24).map(|i| format!("C{i:02}")).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub ld: String,
    pub lh: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub date: String,
    pub check: String,
    pub host_version: Option<String>,
    pub n: u64,
    pub pass: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostRow {
    pub adapter_digest: Option<String>,
    pub fixtures_digest: Option<String>,
    pub delta: Vec<String>,
    pub checks: BTreeMap<String, Check>,
    pub measured: bool,
    pub last_verified_version: Option<String>,
    /// `role → grade` for `session`, `worker`, `reviewer`.
    pub grades: BTreeMap<String, String>,
    pub measurements: Vec<Measurement>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conformance {
    pub hosts: BTreeMap<String, HostRow>,
    /// The document as read (for `af decl check conformance`).
    pub json: J,
}

fn opt_hex(cx: &Cx, node: &Node, path: &str) -> R<Option<String>> {
    match node.value {
        Value::Null => Ok(None),
        _ => hex(cx, node, path, 64).map(|s| Some(s.to_owned())),
    }
}

fn opt_text(cx: &Cx, node: &Node, path: &str) -> R<Option<String>> {
    match node.value {
        Value::Null => Ok(None),
        _ => text(cx, node, path).map(|s| Some(s.to_owned())),
    }
}

fn date(cx: &Cx, node: &Node, path: &str) -> R<String> {
    let s = string(cx, node, path)?;
    let b = s.as_bytes();
    let ok = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
    if !ok {
        return Err(cx.err(node, path, "expected a date YYYY-MM-DD"));
    }
    Ok(s.to_owned())
}

fn cost(cx: &Cx, node: &Node, path: &str) -> R<()> {
    match node.value {
        Value::Null => Ok(()),
        Value::Int(i) if i >= 0 => Ok(()),
        Value::Float(f) if f.is_finite() && f >= 0.0 => Ok(()),
        _ => Err(cx.err(node, path, "expected null or a non-negative number")),
    }
}

const MEASUREMENT_KEYS: [&str; 10] = [
    "date",
    "check",
    "host_version",
    "binary_sha256",
    "n",
    "pass",
    "calls",
    "cost_usd",
    "procedure",
    "observed",
];

fn measurement(cx: &Cx, node: &Node, path: &str, ids: &[String]) -> R<Measurement> {
    let o = obj(cx, node, path, &MEASUREMENT_KEYS)?;
    for key in MEASUREMENT_KEYS {
        o.req(cx, key)?;
    }
    let check_node = o.req(cx, "check")?;
    let check = string(cx, check_node, &o.at("check"))?;
    if check != "probe" && !ids.iter().any(|id| id == check) {
        return Err(cx.err(check_node, &o.at("check"), "must be probe or C01 … C24"));
    }
    let n = uint(cx, o.req(cx, "n")?, &o.at("n"))?;
    let pass_node = o.req(cx, "pass")?;
    let pass = uint(cx, pass_node, &o.at("pass"))?;
    if pass > n {
        return Err(cx.err(pass_node, &o.at("pass"), "must not exceed n"));
    }
    uint(cx, o.req(cx, "calls")?, &o.at("calls"))?;
    cost(cx, o.req(cx, "cost_usd")?, &o.at("cost_usd"))?;
    opt_hex(cx, o.req(cx, "binary_sha256")?, &o.at("binary_sha256"))?;
    text(cx, o.req(cx, "procedure")?, &o.at("procedure"))?;
    let observed = o.req(cx, "observed")?;
    if observed.entries().is_none() {
        return Err(cx.err(observed, &o.at("observed"), "expected a mapping"));
    }
    Ok(Measurement {
        date: date(cx, o.req(cx, "date")?, &o.at("date"))?,
        check: check.to_owned(),
        host_version: opt_text(cx, o.req(cx, "host_version")?, &o.at("host_version"))?,
        n,
        pass,
    })
}

const ROW_KEYS: [&str; 8] = [
    "adapter_digest",
    "fixtures_digest",
    "delta",
    "checks",
    "measured",
    "last_verified_version",
    "grades",
    "measurements",
];

fn host_row(cx: &Cx, node: &Node, path: &str, ids: &[String]) -> R<HostRow> {
    let o = obj(cx, node, path, &ROW_KEYS)?;
    for key in ROW_KEYS {
        o.req(cx, key)?;
    }
    let delta_path = o.at("delta");
    let delta = seq(cx, o.req(cx, "delta")?, &delta_path)?
        .iter()
        .enumerate()
        .map(|(i, d)| text(cx, d, &index(&delta_path, i)).map(str::to_owned))
        .collect::<R<Vec<_>>>()?;
    let checks_path = o.at("checks");
    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let co = obj(cx, o.req(cx, "checks")?, &checks_path, &id_refs)?;
    let mut checks = BTreeMap::new();
    for id in ids {
        let path = co.at(id);
        let c = obj(cx, co.req(cx, id)?, &path, &["ld", "lh"])?;
        checks.insert(
            id.clone(),
            Check {
                ld: one_of(cx, c.req(cx, "ld")?, &c.at("ld"), &LD)?.to_owned(),
                lh: one_of(cx, c.req(cx, "lh")?, &c.at("lh"), &LH)?.to_owned(),
            },
        );
    }
    let go = obj(cx, o.req(cx, "grades")?, &o.at("grades"), &ROLES)?;
    let mut grades = BTreeMap::new();
    for role in ROLES {
        let grade = one_of(cx, go.req(cx, role)?, &go.at(role), &GRADES)?;
        grades.insert(role.to_owned(), grade.to_owned());
    }
    let measured_node = o.req(cx, "measured")?;
    let measured = match measured_node.value {
        Value::Bool(b) => b,
        _ => return Err(cx.err(measured_node, &o.at("measured"), "expected true or false")),
    };
    let mpath = o.at("measurements");
    let measurements = seq(cx, o.req(cx, "measurements")?, &mpath)?
        .iter()
        .enumerate()
        .map(|(i, m)| measurement(cx, m, &index(&mpath, i), ids))
        .collect::<R<Vec<_>>>()?;
    Ok(HostRow {
        adapter_digest: opt_hex(cx, o.req(cx, "adapter_digest")?, &o.at("adapter_digest"))?,
        fixtures_digest: opt_hex(cx, o.req(cx, "fixtures_digest")?, &o.at("fixtures_digest"))?,
        delta,
        checks,
        measured,
        last_verified_version: opt_text(
            cx,
            o.req(cx, "last_verified_version")?,
            &o.at("last_verified_version"),
        )?,
        grades,
        measurements,
    })
}

/// Check a conformance document already loaded as `node`.
pub fn validate(cx: &Cx, node: &Node) -> R<Conformance> {
    let o = obj(cx, node, "", &["schema", "projection_schema", "hosts"])?;
    schema_one(cx, &o)?;
    let ps = o.req(cx, "projection_schema")?;
    if uint(cx, ps, &o.at("projection_schema"))? != PROJECTION_SCHEMA {
        return Err(cx.err(
            ps,
            &o.at("projection_schema"),
            format_args!("unsupported projection schema (this kit reads {PROJECTION_SCHEMA})"),
        ));
    }
    let ids = check_ids();
    let ho = obj(cx, o.req(cx, "hosts")?, "hosts", &HOSTS)?;
    let mut hosts = BTreeMap::new();
    for host in HOSTS {
        let row = host_row(cx, ho.req(cx, host)?, &ho.at(host), &ids)?;
        hosts.insert(host.to_owned(), row);
    }
    Ok(Conformance {
        hosts,
        json: node.to_json(),
    })
}

/// Parse conformance bytes (`label` names the file in errors).
pub fn parse(bytes: &[u8], label: &str) -> R<Conformance> {
    let mut cx = Cx::new();
    let src = cx.add(label);
    let node = yaml::load_json(bytes, label, src)?;
    validate(&cx, &node)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(extra_row: &str, measurements: &str) -> String {
        let checks: Vec<String> = check_ids()
            .iter()
            .map(|id| format!("\"{id}\": {{\"ld\": \"pass\", \"lh\": \"not_applicable\"}}"))
            .collect();
        let row = |h: &str| {
            format!(
                "\"{h}\": {{\"adapter_digest\": null, \"fixtures_digest\": null, \"delta\": [], \"checks\": {{{}}}, \
                 \"measured\": false, \"last_verified_version\": null, \"grades\": {{\"session\": \"degraded\", \
                 \"worker\": \"unsupported\", \"reviewer\": \"unsupported\"}}, \"measurements\": [{}]{}}}",
                checks.join(", "),
                if h == "claude" { measurements } else { "" },
                if h == "claude" { extra_row } else { "" }
            )
        };
        let rows: Vec<String> = HOSTS.iter().map(|h| row(h)).collect();
        format!(
            "{{\"schema\": 1, \"projection_schema\": 1, \"hosts\": {{{}}}}}",
            rows.join(", ")
        )
    }

    const M: &str = "{\"date\": \"2026-10-29\", \"check\": \"C20\", \"host_version\": \"1.0\", \
                     \"binary_sha256\": null, \"n\": 3, \"pass\": 3, \"calls\": 3, \"cost_usd\": 0.01, \
                     \"procedure\": \"p\", \"observed\": {}}";

    #[test]
    fn a_well_formed_record_reads() {
        let c = parse(doc("", M).as_bytes(), "c.json").unwrap();
        assert_eq!(c.hosts.len(), 6);
        assert_eq!(c.hosts["claude"].measurements[0].n, 3);
        assert_eq!(c.hosts["pi"].checks.len(), 24);
    }

    #[test]
    fn unknown_keys_and_values_are_errors_with_their_line() {
        for (bad, fragment) in [
            (doc(", \"note\": 1", M), "hosts.claude: unknown keys: note"),
            (
                doc("", &M.replace("\"n\": 3", "\"n\": 2")),
                "must not exceed n",
            ),
            (doc("", &M.replace("C20", "C25")), "must be probe or C01"),
            (doc("", &M.replace("2026-10-29", "29 Oct")), "YYYY-MM-DD"),
            (
                doc("", M).replacen("\"lh\": \"not_applicable\"", "\"lh\": \"ok\"", 1),
                "must be one of",
            ),
        ] {
            let e = parse(bad.as_bytes(), "c.json").unwrap_err().to_string();
            assert!(
                e.starts_with("c.json:") && e.contains(fragment),
                "{e} / {fragment}"
            );
        }
    }
}
