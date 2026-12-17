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

#[test]
fn moving_an_incident_between_periods_defeats_a_count_only_check() {
    let mut input = cohort();
    input
        .incidents
        .push(report("i4", "r11", "approve-X", Some("stale-card")));
    let original = link_incident_cohort(&input).unwrap();
    input.incidents[0].run_id = "r5".into();
    let moved = link_incident_cohort(&input).unwrap();
    let count = |r: &Value| {
        r["incidentBreakdown"]["confirmedRecurrenceCount"]
            .as_u64()
            .unwrap()
    };
    let matches = |r: &Value| {
        count(r) == 1 && r["failureRateComparison"]["after"]["confirmedIncidentRunCount"] == 1
    };
    let outcomes = [matches(&original), matches(&moved), count(&moved) == 1];
    assert_eq!(outcomes, [true, false, true]);
    assert_eq!(
        moved["failureRateComparison"]["before"]["incidentRate"],
        json!(0.1)
    );
    assert_eq!(
        moved["failureRateComparison"]["after"]["incidentRate"],
        json!(0.0)
    );
    eprintln!("observed / moved incident / count only = {outcomes:?}");
    input.incidents[0].run_id = "other-server".into();
    let unmatched = link_incident_cohort(&input).unwrap();
    assert_eq!(
        unmatched["incidentBreakdown"]["unmatchedRunIncidentCount"],
        1
    );
    assert!(!matches(&unmatched));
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

#[test]
fn incident_rate_requires_comparable_evidence_and_separate_review() {
    let mut input = cohort();
    input
        .incidents
        .push(report("i4", "r11", "approve-X", Some("stale-card")));
    assert_eq!(evidence(&input, true, "A"), Ok(0.2));
    assert_eq!(evidence(&input, false, "A"), Err("legacy_lower_bound"));
    assert_eq!(evidence(&input, true, "B"), Err("other_server"));
    input.started_runs[10].verify_error = 1;
    assert_eq!(evidence(&input, true, "A"), Err("environment_error"));
    input.started_runs[10].verify_error = 0;
    input.incidents[0].owner_confirmed = false;
    assert_eq!(evidence(&input, true, "A"), Err("unconfirmed"));
    for run in &mut input.started_runs[10..] {
        run.status = "active".into();
    }
    assert_eq!(evidence(&input, true, "A"), Err("no_terminal_runs"));
    let mut request = RetroProposalReviewInput {
        proposal: RetroProposalReviewProposalRef {
            proposal_id: "prop_recur".into(),
            device_class: "class_b".into(),
        },
        confirmed_device_class: "class_b".into(),
        author_id: "system:review_cap".into(),
        reviewer_id: "system:review_cap".into(),
        decision: "approve_draft".into(),
        intent: None,
        target_stage: Some("proposed".into()),
        model_observed: Some("model-a".into()),
    };
    let denied = evaluate_retro_proposal_review(&request);
    assert!(!denied.allowed);
    assert_eq!(denied.code, "self_approval_forbidden");
    request.reviewer_id = "desktop_owner:local-human".into();
    let reviewed = evaluate_retro_proposal_review(&request);
    assert!(reviewed.allowed);
    assert_eq!(reviewed.max_allowed_stage, "proposed");
    assert!(
        !reviewed.mutates_ledger && !reviewed.mutates_run_input && !reviewed.mutates_eval_criteria
    );
}

#[test]
fn regression_review_needs_distinct_eligible_runs_for_the_same_pair() {
    let mut input = cohort();
    input.deployed_sample_run_ids = None;
    for (i, run) in ["r1", "r1", "r2", "r3", "r4", "r5", "r6"]
        .iter()
        .enumerate()
    {
        let mut event = report(&format!("i{i}"), run, "approve-X", Some("stale-card"));
        event.linked_issue_id = Some(if i == 3 { "other" } else { "card" }.into());
        if i == 4 {
            event.linked_regression_test_id = Some("other".into());
        }
        input.incidents.push(event);
    }
    input.started_runs[4].verify_error = 1;
    input.started_runs[5].status = "active".into();
    let review = |data: &IncidentCohortLinkageInput| {
        link_incident_cohort(data).unwrap()["regressionReview"].clone()
    };
    let result = review(&input);
    assert_eq!(result["excludedConfirmedIncidents"], 2);
    assert_eq!(
        result["candidates"],
        json!([{"issueId":"card","regressionTestId":"confirm-live","distinctTerminalRuns":2,"inDeployedSample":0,"outsideDeployedSample":2}])
    );
    input.incidents.reverse();
    assert_eq!(review(&input), result);
    input.incidents.retain(|i| i.run_id != "r2");
    assert_eq!(review(&input)["candidates"], json!([]));
}
