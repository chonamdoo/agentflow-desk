import { describe, expect, it } from "vitest";
import {
  type AfRetroReport,
  parseAfRetroJson,
  projectRetroProposals,
  RetroProposalError,
} from "../src/af/retro-proposals";

function createBaseRetroReport(overrides: Partial<AfRetroReport> = {}): AfRetroReport {
  return {
    format: "af-retro/1",
    read_only: true,
    run: null,
    runs_analyzed: 2,
    outcomes: {
      done: 2,
      aborted: 0,
      active: 0,
      blocked_events: 0,
      task_failures: 0,
      provider_errors: 0,
    },
    verify: {
      total: 4,
      green: 2,
      failed: 2,
      error: 0,
      unavailable: 0,
      incomplete: 0,
      invalid: 0,
      flaky: 0,
      contract_broken: 0,
      test_first: 2,
      failing_gates: { unit: 2 },
    },
    cost: {
      calls: 6,
      usd: 0.42,
      known_usd: 0.42,
      usd_missing: 0,
      effort_drift_calls: 0,
      effort_unknown_calls: 0,
      model_drift_calls: 0,
    },
    review: {
      total: 4,
      approve: 2,
      request_changes: 2,
      unavailable: 0,
      rework_renders: 2,
      ungrounded_findings: 0,
      partial_or_failed_coverage: 0,
      limit_reached: 0,
      max_request_changes_per_run: 2,
    },
    skills: {
      renders: 4,
      budget_over_renders: 1,
      truncated_renders: 0,
      total_render_bytes: 12_000,
      total_skill_bytes: 4_000,
      skipped_skill_events: 0,
      skill_reads: 4,
      full_reads: 4,
      partial_reads: 0,
      duplicate_reads: 0,
      top_read_files: [],
    },
    runs: [
      {
        run: "0194a000-0000-7000-8000-000000000001",
        composition: "default@1",
        status: "done",
        verify_total: 2,
        verify_failed: 1,
        verify_error: 0,
        verify_unavailable: 0,
        verify_incomplete: 0,
        verify_invalid: 0,
        verify_flaky: 0,
        review_request_changes: 1,
        rework_renders: 1,
        calls: 3,
        known_usd: 0.21,
        usd_missing: 0,
        effort_drift_calls: 0,
        skill_reads: 2,
        duplicate_skill_reads: 0,
        budget_over_renders: 1,
      },
      {
        run: "0194a000-0000-7000-8000-000000000002",
        composition: "default@1",
        status: "done",
        verify_total: 2,
        verify_failed: 1,
        verify_error: 0,
        verify_unavailable: 0,
        verify_incomplete: 0,
        verify_invalid: 0,
        verify_flaky: 0,
        review_request_changes: 1,
        rework_renders: 1,
        calls: 3,
        known_usd: 0.21,
        usd_missing: 0,
        effort_drift_calls: 0,
        skill_reads: 2,
        duplicate_skill_reads: 0,
        budget_over_renders: 0,
      },
    ],
    recommendations: [
      {
        code: "skill_budget_or_truncation",
        severity: "medium",
        category: "skills",
        evidence: "1 over-budget renders across 4 total",
        action: "Convert oversized inline skills to index form.",
      },
      {
        code: "repeated_verify_failures",
        severity: "high",
        category: "verify",
        evidence: "2 failed verify runs across 4 total (top gates: unit (2))",
        action: "Isolate the failing verify gate and add a fast targeted pre-check.",
      },
      {
        code: "high_review_rework",
        severity: "medium",
        category: "review",
        evidence: "2 request-changes verdicts and 2 rework renders",
        action: "Promote recurring review findings into deterministic lint gates.",
      },
    ],
    ...overrides,
  };
}

describe("P3 Read-Only af retro -> Desk INBOX Lesson & Subtraction Projector (P2-B4)", () => {
  it("projects Gate-First Class J notes before versioned lx- experience drafts outside .agent-flow/skills/ with deterministic byte-identical idempotency", () => {
    const report = createBaseRetroReport();
    const rawJson = JSON.stringify(report);

    const first = projectRetroProposals(rawJson, {
      projectId: "proj-core",
      modelObserved: "claude-sonnet-4-6",
    });
    const second = projectRetroProposals(rawJson, {
      projectId: "proj-core",
      modelObserved: "claude-sonnet-4-6",
    });

    expect(JSON.stringify(first)).toBe(JSON.stringify(second));
    expect(first.readOnly).toBe(true);
    expect(first.format).toBe("af-retro-proposals/1");
    expect(first.proposals.map((p) => p.kind)).toEqual([
      "gate_first_note",
      "gate_first_note",
      "lx_experience_draft",
      "lx_experience_draft",
      "lx_experience_draft",
    ]);

    const gateNotes = first.proposals.filter((p) => p.kind === "gate_first_note");
    expect(gateNotes.map((p) => p.recommendationCode)).toEqual([
      "repeated_verify_failures",
      "high_review_rework",
    ]);
    for (const note of gateNotes) {
      expect(note.deviceClass).toBe("J");
      expect(note.requiresHumanApproval).toBe(true);
      expect(note.autoApplied).toBe(false);
      expect(note.mutatesLedger).toBe(false);
      expect(note.provenance).toBe("ledger");
    }

    const drafts = first.proposals.filter((p) => p.kind === "lx_experience_draft");
    expect(drafts).toHaveLength(3);
    for (const draft of drafts) {
      expect(draft.deviceClass).toBe("B");
      expect(draft.lessonId.startsWith("lx-")).toBe(true);
      expect(draft.targetLessonPath).toBe(`.agent-flow/lessons/${draft.lessonId}/EXPERIENCE.md`);
      expect(draft.targetLessonPath.includes(".agent-flow/skills/")).toBe(false);
      expect(draft.cue.length).toBeGreaterThan(0);
      expect(draft.lesson.length).toBeGreaterThan(0);
      expect(draft.evidence.length).toBeGreaterThan(0);
      expect(draft.removeWhen.length).toBeGreaterThan(0);
      expect(draft.modelObserved).toBe("claude-sonnet-4-6");
      expect(draft.modelObservedUnknown).toBe(false);
      expect(draft.experienceMarkdown).toContain("- **cue:**");
      expect(draft.experienceMarkdown).toContain("- **remove_when:**");
      expect(draft.requiresHumanApproval).toBe(true);
      expect(draft.mutatesLedger).toBe(false);
    }

    expect(() => {
      (first.proposals as unknown as { push: (x: unknown) => void }).push({});
    }).toThrowError(TypeError);
  });

  it("emits trailing-edge SUBTRACT proposals only on clean sustained post-upgrade green streaks with zero failures, zero rework, and zero model drift", () => {
    const cleanRuns = Array.from({ length: 5 }, (_, idx) => ({
      run: `0194a000-0000-7000-8000-00000000010${idx}`,
      composition: "default@1",
      status: "done" as const,
      verify_total: 1,
      verify_failed: 0,
      verify_error: 0,
      verify_unavailable: 0,
      verify_incomplete: 0,
      verify_invalid: 0,
      verify_flaky: 0,
      review_request_changes: 0,
      rework_renders: 0,
      calls: 2,
      known_usd: 0.1,
      usd_missing: 0,
      effort_drift_calls: 0,
      skill_reads: 1,
      duplicate_skill_reads: 0,
      budget_over_renders: 0,
    }));

    const cleanReport = createBaseRetroReport({
      runs_analyzed: 5,
      outcomes: {
        done: 5,
        aborted: 0,
        active: 0,
        blocked_events: 0,
        task_failures: 0,
        provider_errors: 0,
      },
      verify: {
        total: 5,
        green: 5,
        failed: 0,
        error: 0,
        unavailable: 0,
        incomplete: 0,
        invalid: 0,
        flaky: 0,
        contract_broken: 0,
        test_first: 5,
        failing_gates: {},
      },
      review: {
        total: 5,
        approve: 5,
        request_changes: 0,
        unavailable: 0,
        rework_renders: 0,
        ungrounded_findings: 0,
        partial_or_failed_coverage: 0,
        limit_reached: 0,
        max_request_changes_per_run: 0,
      },
      runs: cleanRuns,
      recommendations: [],
    });

    const attachedLessons = [
      {
        lessonId: "lx-verify-unit-precheck",
        attachedAtModel: "claude-sonnet-4-5",
        category: "verify",
        relatedCodes: ["repeated_verify_failures"],
      },
      {
        lessonId: "lx-review-same-model",
        attachedAtModel: "claude-opus-5-5",
        category: "review",
        relatedCodes: ["high_review_rework"],
      },
    ];

    const projected = projectRetroProposals(cleanReport, {
      projectId: "proj-core",
      modelObserved: "claude-opus-5-5",
      attachedLessons,
      minSustainedDoneRunsForSubtraction: 5,
    });
    expect(projected.proposals).toHaveLength(1);
    const sub = projected.proposals[0];
    expect(sub?.kind).toBe("subtract_lx_skill");
    if (sub?.kind === "subtract_lx_skill") {
      expect(sub.lessonId).toBe("lx-verify-unit-precheck");
      expect(sub.attachedAtModel).toBe("claude-sonnet-4-5");
      expect(sub.currentModelObserved).toBe("claude-opus-5-5");
      expect(sub.suggestedHumanCommand).toBe("af skill detach lx-verify-unit-precheck");
      expect(sub.requiresHumanApproval).toBe(true);
      expect(sub.mutatesLedger).toBe(false);
    }

    const unknownModel = projectRetroProposals(cleanReport, {
      projectId: "proj-core",
      modelObserved: null,
      attachedLessons,
    });
    expect(unknownModel.proposals).toHaveLength(0);

    const driftedReport = createBaseRetroReport({
      ...cleanReport,
      cost: { ...cleanReport.cost, model_drift_calls: 1 },
    });
    const confounded = projectRetroProposals(driftedReport, {
      projectId: "proj-core",
      modelObserved: "claude-opus-5-5",
      attachedLessons,
    });
    expect(confounded.proposals).toHaveLength(0);

    const flakyReport = createBaseRetroReport({
      ...cleanReport,
      verify: { ...cleanReport.verify, flaky: 1 },
    });
    const blockedByFlaky = projectRetroProposals(flakyReport, {
      projectId: "proj-core",
      modelObserved: "claude-opus-5-5",
      attachedLessons,
    });
    expect(blockedByFlaky.proposals).toHaveLength(0);
  });

  it("fails closed on malformed retro JSON, wrong format, non-read-only reports, runs_analyzed mismatch, prototype pollution, and invalid context options", () => {
    expect(() => parseAfRetroJson("")).toThrowError(RetroProposalError);
    expect(() => parseAfRetroJson("{not json")).toThrowError(
      expect.objectContaining({ code: "invalid_retro_json" }),
    );
    expect(() =>
      parseAfRetroJson('{"format":"af-retro/1","__proto__":{"polluted":true}}'),
    ).toThrowError(expect.objectContaining({ code: "invalid_retro_json" }));

    const wrongFormat = { ...createBaseRetroReport(), format: "af-retro/99" };
    expect(() => parseAfRetroJson(JSON.stringify(wrongFormat))).toThrowError(
      expect.objectContaining({ code: "invalid_retro_schema" }),
    );

    const nonReadOnly = { ...createBaseRetroReport(), read_only: false };
    expect(() => parseAfRetroJson(JSON.stringify(nonReadOnly))).toThrowError(
      expect.objectContaining({ code: "invalid_retro_schema" }),
    );

    const mismatchedCount = { ...createBaseRetroReport(), runs_analyzed: 99 };
    expect(() => parseAfRetroJson(JSON.stringify(mismatchedCount))).toThrowError(
      expect.objectContaining({ code: "invalid_retro_schema" }),
    );

    expect(() =>
      projectRetroProposals(createBaseRetroReport(), {
        projectId: "../escape",
        modelObserved: "claude-sonnet-4-6",
      }),
    ).toThrowError(expect.objectContaining({ code: "invalid_project_id" }));

    expect(() =>
      projectRetroProposals(createBaseRetroReport(), {
        projectId: "proj-core",
        modelObserved: "claude-sonnet-4-6",
        minSustainedDoneRunsForSubtraction: 0,
      }),
    ).toThrowError(expect.objectContaining({ code: "invalid_projection_options" }));
  });
});
