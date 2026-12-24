use super::*;

fn cohort() -> IncidentCohortLinkageInput {
    let started_runs = (1..=15)
        .map(|i| StartedRunCohortEntry {
            run_id: format!("r{i}"),
            status: if i == 2 { "aborted" } else { "done" }.into(),
            started_at: format!("2026-12-{i:02}T00:00:00Z"),
            model_observed: None,
            composition: None,
            verify_failed: 0,
            verify_error: 0,
        })
        .collect::<Vec<_>>();
    let after = started_runs[10..]
        .iter()
        .map(|r| r.run_id.clone())
        .collect();
    IncidentCohortLinkageInput {
        project_id: "proj-rate".into(),
        cohort_scope: "all_started_runs".into(),
        total_started_runs: started_runs.len() as u64,
        started_runs,
        incidents: vec![],
        deployed_sample_run_ids: Some(after),
    }
}

fn report(id: &str, run: &str, input: &str, stage: Option<&str>) -> DeskIncidentLink {
    let classification = match (input, stage) {
        ("approve-X", Some("stale-card")) => "confirmed_recurrence",
        (_, None) => "unobserved",
        _ => "misclassified",
    };
    DeskIncidentLink {
        incident_id: id.into(),
        run_id: run.into(),
        owner_confirmed: stage.is_some(),
        classification: classification.into(),
        linked_issue_id: None,
        linked_regression_test_id: Some("confirm-live".into()),
        linked_pr_id: None,
        deployment_sample_id: None,
    }
}

#[test]
fn recurrence_compares_distinct_confirmed_terminal_runs() {
    let mut input = cohort();
    input.incidents = vec![
        report("i1", "r1", "approve-X", Some("stale-card")),
        report("i2", "r1", "approve-X", Some("stale-card")),
        report("i3", "r2", "approve-X", Some("stale-card")),
        report("i4", "r11", "approve-X", Some("stale-card")),
        report("i5", "r12", "approve-X", Some("wrong-badge")),
        report("i6", "r13", "approve-X", None),
        report("i7", "r14", "deny-X", Some("stale-card")),
    ];
    let result = link_incident_cohort(&input).unwrap();
    let counts = &result["incidentBreakdown"];
    let mut one_per_run = input.clone();
    one_per_run.incidents.remove(1);
    let distinct = link_incident_cohort(&one_per_run).unwrap();
    assert_eq!(
        result["failureRateComparison"],
        distinct["failureRateComparison"]
    );
    assert_eq!(distinct["incidentBreakdown"]["confirmedRecurrenceCount"], 3);
    assert_eq!(counts["misclassifiedOrDuplicateCount"], 2);
    assert_eq!(counts["unconfirmedCount"], 1);
    let comparison = &result["failureRateComparison"];
    for (period, hits, total) in [("before", 2, 10), ("after", 1, 5)] {
        let bucket = &comparison[period];
        assert_eq!(bucket["terminalRunCount"], total);
        assert_eq!(bucket["confirmedIncidentRunCount"], hits);
        assert_eq!(bucket["incidentRate"], json!(0.2));
        eprintln!(
            "{period}: {hits}/{total} = {:.0}%",
            bucket["incidentRate"].as_f64().unwrap() * 100.
        );
    }
    assert_eq!(comparison["before"]["abortedRunCount"], 1);
    input.incidents.push(input.incidents[0].clone());
    assert_eq!(
        link_incident_cohort(&input).unwrap_err().code,
        "duplicate_incident"
    );
    input.incidents.pop();
    for run in &mut input.started_runs[10..] {
        run.status = "active".into();
    }
    let empty = link_incident_cohort(&input).unwrap();
    let rates = &empty["failureRateComparison"];
    assert_eq!(rates["comparable"], false);
    assert_eq!(rates["after"]["incidentRate"], Value::Null);
}

fn evidence(
    input: &IncidentCohortLinkageInput,
    exact: bool,
    server: &str,
) -> Result<f64, &'static str> {
    if !exact {
        return Err("legacy_lower_bound");
    }
    if server != "A" {
        return Err("other_server");
    }
    if input.started_runs.iter().any(|r| r.verify_error > 0) {
        return Err("environment_error");
    }
    let projection = link_incident_cohort(input).unwrap();
    if projection["failureRateComparison"]["comparable"] != true {
        return Err("no_terminal_runs");
    }
    if projection["incidentBreakdown"]["unconfirmedCount"] != 0 {
        return Err("unconfirmed");
    }
    if projection["incidentBreakdown"]["unmatchedRunIncidentCount"] != 0 {
        return Err("unknown_run");
    }
    projection["failureRateComparison"]["after"]["incidentRate"]
        .as_f64()
        .ok_or("missing_rate")
}
