//! The work-type router, first unit (proposal
//! docs/design/proposals/work-type-router.md §3.1·§3.3·§3.4·§5): the kit
//! routing table `compositions/routing.yaml` (`af composition list
//! --routing` prints its bytes) and the checks of `start --route
//! <route.json>`.
//!
//! The agent picks a composition before `start`; the controller checks its
//! statement (closed shape, routing-table ids only — V19 (a), `choice` =
//! the pinned composition, the team pin wins, `supersedes` names an aborted
//! run) and records it as `route.recorded`, advice only: no handler of
//! `next()` reads it. The free-text `reason` goes through the common secret
//! check of the ledger writer (`af_core::secret::free_strings`), like every
//! enumerated free string.

use af_decl::yaml;
use serde_json::{Map, Value, json};

/// The embedded routing table asset.
pub(crate) const TABLE: &str = "compositions/routing.yaml";
/// `route.json`'s `reason` bound (bytes).
pub(crate) const REASON_MAX: usize = 512;
/// `route.json`'s `considered` bound (entries).
pub(crate) const CONSIDERED_MAX: usize = 4;
/// The keys of `route.json` — exactly these (the `route.recorded` payload).
const KEYS: [&str; 5] = ["schema", "choice", "considered", "reason", "supersedes"];
/// The keys a routing table entry may carry.
const ENTRY_KEYS: [&str; 5] = ["id", "ends_in", "use_when", "gate", "wrong_choice"];

/// The routing table's bytes (`af composition list --routing`).
pub(crate) fn table_bytes() -> Option<&'static [u8]> {
    if crate::seams::disabled("embedded_routing_table") {
        return None;
    }
    af_install::asset_bytes(TABLE)
}

/// The ids (`<id>@<version>`) of the routing table, in table order.
pub(crate) fn table_ids() -> Result<Vec<String>, String> {
    let bytes = table_bytes().ok_or_else(|| format!("{TABLE} is not embedded"))?;
    table_ids_from_bytes(bytes)
}

pub(crate) fn table_ids_from_bytes(bytes: &[u8]) -> Result<Vec<String>, String> {
    let doc = yaml::load(bytes, &format!("kit:{TABLE}"), 0)
        .map_err(|e| e.to_string())?
        .to_json();
    let fail = |why: &str| Err(format!("kit:{TABLE}: {why}"));
    let Some(top) = doc.as_object() else {
        return fail("not a mapping");
    };
    if top.get("schema") != Some(&json!(1)) || top.keys().any(|k| k != "schema" && k != "entries") {
        return fail("must be {schema: 1, entries: [...]}");
    }
    let Some(entries) = top.get("entries").and_then(Value::as_array) else {
        return fail("entries is not a list");
    };
    let mut ids = Vec::new();
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            return fail("an entry is not a mapping");
        };
        if entry.keys().any(|k| !ENTRY_KEYS.contains(&k.as_str())) {
            return fail("an entry has a key outside id, ends_in, use_when, gate, wrong_choice");
        }
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            return fail("an entry has no id");
        };
        if !matches!(
            entry.get("ends_in").and_then(Value::as_str),
            Some("pr" | "report")
        ) {
            return fail("ends_in is pr or report");
        }
        if split(id).is_none() || ids.iter().any(|i| i == id) {
            return fail("ids are distinct <id>@<version>");
        }
        ids.push(id.to_owned());
    }
    Ok(ids)
}

/// `<id>@<version>` → `(id, version)`.
pub(crate) fn split(ident: &str) -> Option<(&str, u64)> {
    let (id, version) = ident.split_once('@')?;
    let version = version.parse::<u64>().ok().filter(|v| *v > 0)?;
    (!id.is_empty() && version.to_string() == ident[id.len() + 1..]).then_some((id, version))
}

/// A refusal of `start --route`: a stable code and a one-line message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    /// Extra machine-readable report keys (`team_pin`); empty for the rest.
    pub(crate) extra: Map<String, Value>,
}

fn refused(code: &'static str, message: impl Into<String>) -> Refused {
    Refused {
        code,
        message: message.into(),
        extra: Map::new(),
    }
}

/// Read and check a route record against the routing table (`ids`): the
/// closed shape (`route_invalid`) and V19 (a) (`route_not_in_table`).
/// `label` names where it came from in messages (`--route <file>`,
/// `--flow/--reason`). Returns the `route.recorded` payload (the record's
/// object, key for key).
pub(crate) fn read(label: &str, bytes: &[u8], ids: &[String]) -> Result<Value, Refused> {
    let invalid = |why: String| refused("route_invalid", format!("{label}: {why}"));
    let doc = yaml::load_json(bytes, label, 0)
        .map_err(|e| invalid(format!("not a JSON object ({e})")))?
        .to_json();
    let Some(obj) = doc.as_object() else {
        return Err(invalid("not a JSON object".into()));
    };
    for key in obj.keys() {
        if !KEYS.contains(&key.as_str()) {
            return Err(invalid(format!(
                "unknown key {key:?} (the keys are {})",
                KEYS.join(", ")
            )));
        }
    }
    for key in KEYS {
        if !obj.contains_key(key) {
            return Err(invalid(format!("missing key {key:?}")));
        }
    }
    if obj["schema"] != json!(1) {
        return Err(invalid("schema must be 1".into()));
    }
    let Some(choice) = obj["choice"].as_str() else {
        return Err(invalid("choice must be a string <id>@<version>".into()));
    };
    let Some(considered) = obj["considered"].as_array() else {
        return Err(invalid("considered must be a list of ids".into()));
    };
    let Some(reason) = obj["reason"].as_str() else {
        return Err(invalid("reason must be a string".into()));
    };
    if reason.len() > REASON_MAX {
        return Err(invalid(format!(
            "reason is {} bytes, more than {REASON_MAX}",
            reason.len()
        )));
    }
    match &obj["supersedes"] {
        Value::Null => {}
        Value::String(run) if crate::is_uuidv7(run) => {}
        _ => {
            return Err(invalid(
                "supersedes must be null or the run id (UUIDv7) of an aborted run".into(),
            ));
        }
    }
    if considered.len() > CONSIDERED_MAX {
        return Err(invalid(format!(
            "considered lists {} ids, more than {CONSIDERED_MAX}",
            considered.len()
        )));
    }
    let mut seen: Vec<&str> = Vec::new();
    for id in considered {
        let Some(id) = id.as_str() else {
            return Err(invalid("considered must be a list of ids".into()));
        };
        if seen.contains(&id) {
            return Err(invalid(format!("considered repeats {id:?}")));
        }
        seen.push(id);
    }
    let table = ids.join(", ");
    if !ids.iter().any(|i| i == choice) {
        return Err(refused(
            "route_not_in_table",
            format!(
                "{label}: choice {choice:?} is not in the kit routing table ({table}); the router picks kit graphs only (V19)"
            ),
        ));
    }
    if let Some(id) = seen.iter().find(|id| !ids.iter().any(|i| i == *id)) {
        return Err(refused(
            "route_not_in_table",
            format!(
                "{label}: considered lists {id:?}, which is not in the kit routing table ({table})"
            ),
        ));
    }
    Ok(Value::Object(obj.clone()))
}

/// Bind a checked route to the composition `start` resolved: `choice` must
/// be the `--composition` given (`route_choice_mismatch`; a route never
/// stands in for `--composition`), and a team composition pin wins — a
/// route naming another graph is refused (`route_conflicts_team_pin`).
pub(crate) fn bind(
    route: &Value,
    explicit: Option<&str>,
    resolved: &str,
    team_pin: Option<&Value>,
    ids: &[String],
) -> Result<(), Refused> {
    let choice = route["choice"].as_str().unwrap_or("");
    if explicit.is_none() {
        return Err(without_composition(route));
    }
    if choice != resolved {
        return Err(refused(
            "route_choice_mismatch",
            format!(
                "the route's choice {choice} is not the composition of this start ({resolved}); pass --composition {choice} with --route"
            ),
        ));
    }
    if let Some(pin) = team_pin {
        let pinned = pin_label(pin);
        if pinned != choice {
            let mut r = refused(
                "route_conflicts_team_pin",
                format!(
                    "the team pins {pinned} (.agent-flow/team.yaml composition) and the team pin wins; the route chose {choice}"
                ),
            );
            r.extra.insert("team_pin".into(), team_pin_value(pin, ids));
            return Err(r);
        }
    }
    Ok(())
}

/// The team composition pin as `route` and `start` compare it with a
/// resolved `<id>@<version>`: the same form, or `the graph at <path>` for a
/// custom `{path, blob_digest}` pin (which no kit graph equals).
pub(crate) fn pin_label(pin: &Value) -> String {
    match (
        pin.get("id").and_then(Value::as_str),
        pin.get("version").and_then(Value::as_u64),
    ) {
        (Some(id), Some(version)) => format!("{id}@{version}"),
        _ => format!(
            "the graph at {}",
            pin.get("path").and_then(Value::as_str).unwrap_or("?")
        ),
    }
}

/// The `team_pin` key of a team-pin refusal: the pin's label and whether an
/// agent can route to it (the label is an id of the routing table `ids`; a
/// path-pinned graph never is).
pub(crate) fn team_pin_value(pin: &Value, ids: &[String]) -> Value {
    let label = pin_label(pin);
    let routable = ids.contains(&label);
    json!({"label": label, "routable": routable})
}

/// How the routing table says `id` ends (`pr` or `report`); `None` when the
/// id is not in the table.
pub(crate) fn ends_in(id: &str) -> Option<String> {
    let bytes = table_bytes()?;
    let doc = yaml::load(bytes, &format!("kit:{TABLE}"), 0)
        .ok()?
        .to_json();
    doc["entries"]
        .as_array()?
        .iter()
        .find(|e| e["id"].as_str() == Some(id))
        .and_then(|e| e["ends_in"].as_str().map(str::to_owned))
}

/// `composition list --routing --brief`: one line per table entry,
/// `<id>\t<ends_in>\t<use_when>`, in table order.
pub(crate) fn brief() -> Result<String, String> {
    table_ids()?;
    let bytes = table_bytes().ok_or_else(|| format!("{TABLE} is not embedded"))?;
    let doc = yaml::load(bytes, &format!("kit:{TABLE}"), 0)
        .map_err(|e| e.to_string())?
        .to_json();
    let mut out = String::new();
    for entry in doc["entries"].as_array().into_iter().flatten() {
        let field = |key: &str| {
            entry[key]
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        out.push_str(&format!(
            "{}\t{}\t{}\n",
            field("id"),
            field("ends_in"),
            field("use_when")
        ));
    }
    Ok(out)
}

/// A route given without `--composition`: the choice never stands in for it.
pub(crate) fn without_composition(route: &Value) -> Refused {
    let choice = route["choice"].as_str().unwrap_or("");
    refused(
        "route_choice_mismatch",
        format!(
            "the route's choice {choice} is not the composition of this start (no --composition); pass --composition {choice} with --route"
        ),
    )
}

/// `supersedes` names a run of this repository whose ledger ended with
/// `run.aborted` (`route_supersedes_not_aborted` otherwise): a re-choice
/// follows an abort, never a second live run of the same task.
pub(crate) fn check_supersedes(
    route: &Value,
    views: &[crate::runsel::RunView],
) -> Result<(), Refused> {
    let Some(run) = route["supersedes"].as_str() else {
        return Ok(());
    };
    let aborted = views
        .iter()
        .find(|v| v.run == run)
        .and_then(|v| v.records.as_ref())
        .is_some_and(|records| {
            records
                .iter()
                .any(|r| matches!(r.payload, af_core::record::Payload::RunAborted(_)))
        });
    if aborted {
        Ok(())
    } else {
        Err(refused(
            "route_supersedes_not_aborted",
            format!(
                "supersedes names run {run}, which is not an aborted run of this repository; abort it first, or set supersedes to null"
            ),
        ))
    }
}

/// The `route.recorded` payload in the record's key order.
pub(crate) fn payload(route: &Value) -> Value {
    let mut out = Map::new();
    for key in KEYS {
        out.insert(key.to_owned(), route[key].clone());
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> Vec<String> {
        table_ids().expect("the shipped table loads")
    }

    /// V19 (a): the table lists exactly the kit's built-in graphs — every
    /// kit composition asset, each a built-in graph — and says how each one
    /// ends (`report` only for a graph whose done is a report).
    #[test]
    fn the_routing_table_lists_exactly_the_builtin_graphs() {
        let ids = ids();
        let mut kit: Vec<String> = crate::start::kit_compositions()
            .into_iter()
            .flat_map(|(id, versions)| versions.into_iter().map(move |v| format!("{id}@{v}")))
            .collect();
        kit.sort();
        let mut listed = ids.clone();
        listed.sort();
        assert_eq!(listed, kit);
        let doc = yaml::load(table_bytes().unwrap(), TABLE, 0)
            .unwrap()
            .to_json();
        for entry in doc["entries"].as_array().unwrap() {
            let (id, version) = split(entry["id"].as_str().unwrap()).unwrap();
            let builtin = af_core::graph::builtin(id, version).expect("a built-in graph");
            let exp = af_core::graph::expand(&builtin);
            let done = exp
                .graph
                .nodes
                .iter()
                .find(|n| n.kind == af_core::graph::Kind::Done)
                .expect("a done node");
            let ends = match done.disposition() {
                af_core::graph::Disposition::Pr => "pr",
                af_core::graph::Disposition::Report => "report",
            };
            assert_eq!(entry["ends_in"], json!(ends), "{id}@{version}");
        }
    }

    #[test]
    fn a_route_file_is_closed_and_names_table_ids_only() {
        let ids = ids();
        let ok = br#"{"schema": 1, "choice": "bugfix@1", "considered": ["bugfix@1"], "reason": "r", "supersedes": null}"#;
        let route = read("--route r.json", ok, &ids).unwrap();
        assert_eq!(payload(&route)["choice"], json!("bugfix@1"));
        let bad = |text: &str| {
            read("--route r.json", text.as_bytes(), &ids)
                .unwrap_err()
                .code
        };
        assert_eq!(bad("[]"), "route_invalid");
        assert_eq!(
            bad(
                r#"{"schema": 1, "choice": "bugfix@1", "choice": "bugfix@1", "considered": [], "reason": "", "supersedes": null}"#
            ),
            "route_invalid"
        );
        assert_eq!(
            bad(r#"{"schema": 1, "choice": "bugfix@1", "considered": [], "reason": ""}"#),
            "route_invalid"
        );
        assert_eq!(
            bad(
                r#"{"schema": 1, "choice": "mine@1", "considered": [], "reason": "", "supersedes": null}"#
            ),
            "route_not_in_table"
        );
        assert_eq!(
            bad(
                r#"{"schema": 1, "choice": "bugfix@1", "considered": ["x@1"], "reason": "", "supersedes": null}"#
            ),
            "route_not_in_table"
        );
        assert_eq!(split("bugfix@01"), None);
        assert_eq!(split("bugfix@0"), None);
        assert_eq!(split("bugfix@1"), Some(("bugfix", 1)));
    }

    #[test]
    fn the_choice_is_the_composition_and_the_team_pin_wins() {
        let route = json!({"choice": "bugfix@1"});
        assert!(bind(&route, Some("bugfix@1"), "bugfix@1", None, &ids()).is_ok());
        assert_eq!(
            bind(&route, None, "bugfix@1", None, &ids())
                .unwrap_err()
                .code,
            "route_choice_mismatch"
        );
        assert_eq!(
            bind(&route, Some("core-stage1@1"), "core-stage1@1", None, &ids())
                .unwrap_err()
                .code,
            "route_choice_mismatch"
        );
        let pin = json!({"id": "core-stage1", "version": 1});
        assert_eq!(
            bind(&route, Some("bugfix@1"), "bugfix@1", Some(&pin), &ids())
                .unwrap_err()
                .code,
            "route_conflicts_team_pin"
        );
        let same = json!({"id": "bugfix", "version": 1});
        assert!(bind(&route, Some("bugfix@1"), "bugfix@1", Some(&same), &ids()).is_ok());
        let custom = json!({"path": ".agent-flow/compositions/x.yaml", "blob_digest": "d"});
        assert_eq!(
            bind(&route, Some("bugfix@1"), "bugfix@1", Some(&custom), &ids())
                .unwrap_err()
                .code,
            "route_conflicts_team_pin"
        );
    }

    #[test]
    fn the_team_pin_value_says_whether_the_pin_is_routable() {
        let ids = ids();
        let kit = json!({"id": "core-stage1", "version": 1});
        assert_eq!(
            team_pin_value(&kit, &ids),
            json!({"label": "core-stage1@1", "routable": true})
        );
        // A kit graph outside the routing table, and a version the table lacks, cannot be routed to.
        let opt_in = json!({"id": "parallel", "version": 1});
        assert_eq!(
            team_pin_value(&opt_in, &ids),
            json!({"label": "parallel@1", "routable": false})
        );
        let v2 = json!({"id": "bugfix", "version": 2});
        assert_eq!(team_pin_value(&v2, &ids)["routable"], json!(false));
        let custom = json!({"path": ".agent-flow/compositions/x.yaml", "blob_digest": "d"});
        assert_eq!(
            team_pin_value(&custom, &ids),
            json!({"label": "the graph at .agent-flow/compositions/x.yaml", "routable": false})
        );
        // The refusal of `bind` carries the same value.
        let route = json!({"choice": "bugfix@1"});
        let refused = bind(&route, Some("bugfix@1"), "bugfix@1", Some(&kit), &ids).unwrap_err();
        assert_eq!(refused.extra["team_pin"], team_pin_value(&kit, &ids));
    }

    #[test]
    fn the_brief_table_has_one_tab_separated_line_per_entry() {
        let brief = brief().unwrap();
        let ids = ids();
        let lines: Vec<&str> = brief.lines().collect();
        assert_eq!(lines.len(), ids.len());
        for (line, id) in lines.iter().zip(&ids) {
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols.len(), 3, "{line}");
            assert_eq!(cols[0], id);
            assert!(matches!(cols[1], "pr" | "report") && !cols[2].is_empty());
        }
        assert!(brief.ends_with('\n'));
    }
}
