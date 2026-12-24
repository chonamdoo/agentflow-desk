use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use af_adr_lint::dead_write::{DEAD_WRITE_BASELINE_PATH, DeadWriteMode, check_dead_writes};
use af_desk_server::capability::{self, Capability, CapabilityState, ProbeCtx, Verb};
use http::Method;

use super::runner;

#[test]
fn property_p08_capability_routes() {
    let probe = ProbeCtx::default();
    let caps = capability::snapshot_capabilities(&probe);
    let web = include_str!("../../../../../app/packages/contracts/src/capabilities.ts");
    let entries = web
        .split_once("export const CapabilityId = z.enum([")
        .unwrap()
        .1
        .split_once("]);")
        .unwrap()
        .0;
    let web_ids: BTreeSet<_> = entries
        .lines()
        .filter_map(|s| s.trim().strip_prefix('"')?.strip_suffix("\","))
        .collect();
    let ids: BTreeSet<_> = Capability::ALL.iter().map(|c| c.id()).collect();
    assert_eq!(ids, web_ids);
    assert_eq!(ids.len(), Capability::ALL.len());
    let finite = (0..Capability::ALL.len() as u64).map(|i| [i, 0]);
    runner::check(
        "P-08",
        finite,
        [Capability::ALL.len() as u64, 1000],
        64,
        |[index, salt]| {
            let id = Capability::ALL[index as usize];
            let mut rows = capability::rows().filter(|r| r.capability == id);
            let row = rows
                .next()
                .ok_or_else(|| format!("{} missing server row", id.id()))?;
            if rows.next().is_some() {
                return Err(format!("{} duplicate row", id.id()));
            }
            let state = caps
                .items
                .get(id.id())
                .ok_or_else(|| format!("{} missing snapshot", id.id()))?;
            for route in row.routes {
                let path = route
                    .pattern
                    .replace("**", &format!("o/p{salt}"))
                    .replace('*', &format!("p{salt}"));
                let methods: &[Method] = match route.verb {
                    Verb::Any => &[
                        Method::GET,
                        Method::POST,
                        Method::PUT,
                        Method::DELETE,
                        Method::PATCH,
                    ],
                    Verb::Get => &[Method::GET, Method::HEAD],
                    Verb::Post => &[Method::POST],
                    Verb::GetPost => &[Method::GET, Method::HEAD, Method::POST],
                    Verb::GetPatch => &[Method::GET, Method::HEAD, Method::PATCH],
                    Verb::GetPut => &[Method::GET, Method::HEAD, Method::PUT],
                    Verb::Delete => &[Method::DELETE],
                };
                for method in methods {
                    if capability::match_route(method, &path).map(|r| r.capability) != Some(id) {
                        return Err(format!("{} lost {method} {path}", id.id()));
                    }
                    let response = capability::gate(method, &path, &probe, None, true);
                    let expected = match state {
                        CapabilityState::Available => None,
                        CapabilityState::Unavailable { reason } => {
                            Some(capability::reason_status(*reason))
                        }
                    };
                    if response.map(|r| r.status()) != expected {
                        return Err(format!("{method} {path} diverged from snapshot {state:?}"));
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn property_p10_repository_readers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let report = check_dead_writes(
        &root,
        DeadWriteMode::Ratchet,
        DEAD_WRITE_BASELINE_PATH,
        None,
    )
    .unwrap();
    let keys: Vec<_> = report
        .new_findings
        .iter()
        .map(|finding| &finding.key)
        .collect();
    let gallery = root.join("experiments/desk-gpui/crates/desk-gpui/src/gallery");
    let registry = fs::read_to_string(gallery.join("registry.rs")).unwrap();
    let fixtures: Vec<_> = fs::read_dir(gallery.join("fixtures"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("rs"))
        .filter(|path| path.file_stem().unwrap() != "mod")
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let count = fixtures.len() as u64;
    assert!(count > 0, "missing gallery fixtures");
    runner::check("P-10", (0..count).map(|i| [i]), [count], 0, |[i]| {
        if !keys.is_empty() || !report.violations.is_empty() {
            return Err(format!(
                "new dead writes: {keys:?}, violations={:?}",
                report.violations
            ));
        }
        let fixture = fixtures[i as usize].file_stem().unwrap().to_str().unwrap();
        let source = fs::read_to_string(&fixtures[i as usize]).unwrap();
        let entries: Vec<_> = source
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("pub const ")?
                    .split_once(": &[GalleryEntry] =")
                    .map(|(name, _)| name)
            })
            .collect();
        if entries.is_empty()
            || entries
                .iter()
                .any(|name| !registry.contains(&format!("entries: fixtures::{fixture}::{name},")))
        {
            return Err(format!(
                "gallery fixture {fixture} has no registered screen"
            ));
        }
        Ok(())
    });
}
