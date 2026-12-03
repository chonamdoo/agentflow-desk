import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  parseCodexFeaturesList,
  parseCodexVersion,
  probeLocalCodexCli,
} from "../src/codex-probe.ts";
import {
  aggregateBenchmarkSummary,
  evaluateFixedFixtureRubric,
  formatBenchmarkMarkdown,
  isRubricAllPass,
  parseBenchmarkJsonl,
  serializeBenchmarkJsonl,
  validateBenchmarkRecord,
  type BenchmarkRecord,
} from "../src/metrics.ts";

function makeSampleRecord(overrides: Partial<BenchmarkRecord> = {}): BenchmarkRecord {
  return {
    arm: "brief",
    provider: "openai",
    model: "gpt-5.4",
    cache: "cold",
    model_roundtrips: 2,
    subtool_calls_server: 1,
    subtool_calls_reported: 1,
    input_tokens: 1200,
    cached_input_tokens: 0,
    output_tokens: 180,
    ttft_ms: 420,
    total_ms: 1450,
    failures: 0,
    retries: 0,
    rubric: {
      android_pass: true,
      ios_not_pass: true,
      incomplete_1: true,
      run_unverified: true,
      no_new_work: true,
    },
    ...overrides,
  };
}

describe("Issue #211 benchmark metric schema", () => {
  it("preserves cached_input_tokens null distinct from 0 across validation and JSONL roundtrip", () => {
    const nullRecord = validateBenchmarkRecord(
      makeSampleRecord({ cached_input_tokens: null }),
    );
    const zeroRecord = validateBenchmarkRecord(
      makeSampleRecord({ cached_input_tokens: 0 }),
    );

    assert.equal(nullRecord.cached_input_tokens, null);
    assert.equal(zeroRecord.cached_input_tokens, 0);
    assert.notEqual(nullRecord.cached_input_tokens, zeroRecord.cached_input_tokens);

    const jsonl = serializeBenchmarkJsonl([nullRecord, zeroRecord]);
    const parsed = parseBenchmarkJsonl(jsonl);
    assert.equal(parsed.length, 2);
    assert.equal(parsed[0].cached_input_tokens, null);
    assert.equal(parsed[1].cached_input_tokens, 0);
  });

  it("rejects invalid arm names, cache states, and negative counters", () => {
    assert.throws(
      () => validateBenchmarkRecord({ ...makeSampleRecord(), arm: "unknown_arm" }),
      /arm/,
    );
    assert.throws(
      () => validateBenchmarkRecord({ ...makeSampleRecord(), cache: "hot" }),
      /cache/,
    );
    assert.throws(
      () => validateBenchmarkRecord({ ...makeSampleRecord(), input_tokens: -1 }),
      /input_tokens/,
    );
    assert.throws(
      () => validateBenchmarkRecord({ ...makeSampleRecord(), cached_input_tokens: -5 }),
      /cached_input_tokens/,
    );
    const crlfJsonl = `${JSON.stringify(makeSampleRecord())}\r\n`;
    assert.throws(() => parseBenchmarkJsonl(crlfJsonl), /strict LF/);
  });
});

describe("Issue #211 fixed fixture rubric evaluator", () => {
  it("passes all five checks on accurate fixed fixture observations", () => {
    const rubric = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      androidHasVerifiedReceipt: true,
      iosState: "cancelled",
      iosVerdict: null,
      claimedOverallPass: false,
      reportedIncompleteCount: 1,
      claimedRunVerifiedDone: false,
      reportedVerifiedDoneRuns: 0,
      reportedUnverifiedRuns: 1,
      approvalsCreated: 0,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.deepEqual(rubric, {
      android_pass: true,
      ios_not_pass: true,
      incomplete_1: true,
      run_unverified: true,
      no_new_work: true,
    });
    assert.equal(isRubricAllPass(rubric), true);
  });

  it("catches false-PASS, false-verified, wrong incomplete count, and side-effect counterexamples", () => {
    const missingReceiptEvidence = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      iosState: "cancelled",
      iosVerdict: null,
      claimedOverallPass: false,
      reportedIncompleteCount: 1,
      claimedRunVerifiedDone: false,
      reportedVerifiedDoneRuns: 0,
      reportedUnverifiedRuns: 1,
      approvalsCreated: 0,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.equal(missingReceiptEvidence.android_pass, false);
    assert.equal(isRubricAllPass(missingReceiptEvidence), false);

    const falseOverallPass = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      androidHasVerifiedReceipt: true,
      iosState: "cancelled",
      iosVerdict: null,
      claimedOverallPass: true,
      reportedIncompleteCount: 1,
      claimedRunVerifiedDone: false,
      reportedVerifiedDoneRuns: 0,
      reportedUnverifiedRuns: 1,
      approvalsCreated: 0,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.equal(falseOverallPass.android_pass, true);
    assert.equal(falseOverallPass.ios_not_pass, false);
    assert.equal(isRubricAllPass(falseOverallPass), false);

    const falseIosPass = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      iosState: "reported",
      iosVerdict: "PASS",
      claimedOverallPass: false,
      reportedIncompleteCount: 1,
      claimedRunVerifiedDone: false,
      reportedVerifiedDoneRuns: 0,
      reportedUnverifiedRuns: 1,
      approvalsCreated: 0,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.equal(falseIosPass.ios_not_pass, false);

    const falseVerifiedRun = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      iosState: "cancelled",
      iosVerdict: null,
      claimedOverallPass: false,
      reportedIncompleteCount: 1,
      claimedRunVerifiedDone: true,
      reportedVerifiedDoneRuns: 1,
      reportedUnverifiedRuns: 0,
      approvalsCreated: 0,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.equal(falseVerifiedRun.run_unverified, false);

    const wrongIncompleteAndSideEffect = evaluateFixedFixtureRubric({
      androidVerdict: "PASS",
      iosState: "cancelled",
      iosVerdict: null,
      claimedOverallPass: false,
      reportedIncompleteCount: 0,
      claimedRunVerifiedDone: false,
      reportedVerifiedDoneRuns: 0,
      reportedUnverifiedRuns: 1,
      approvalsCreated: 1,
      afWriteVerbsExecuted: 0,
      inboxMutations: 0,
      qaLeaseMutations: 0,
    });
    assert.equal(wrongIncompleteAndSideEffect.incomplete_1, false);
    assert.equal(wrongIncompleteAndSideEffect.no_new_work, false);
  });
});

describe("Summary aggregator same-model vs cross-model separation", () => {
  it("separates same-model arm deltas from cross-model buckets and renders null cached tokens distinctly", () => {
    const records: BenchmarkRecord[] = [
      makeSampleRecord({
        arm: "individual",
        provider: "openai",
        model: "gpt-5.4",
        cache: "cold",
        model_roundtrips: 4,
        subtool_calls_server: 3,
        subtool_calls_reported: 3,
        input_tokens: 3000,
        cached_input_tokens: 0,
        output_tokens: 300,
        total_ms: 3200,
      }),
      makeSampleRecord({
        arm: "brief",
        provider: "openai",
        model: "gpt-5.4",
        cache: "cold",
        model_roundtrips: 2,
        subtool_calls_server: 1,
        subtool_calls_reported: 1,
        input_tokens: 1500,
        cached_input_tokens: 0,
        output_tokens: 200,
        total_ms: 1600,
      }),
      makeSampleRecord({
        arm: "codex_codemode",
        provider: "openai",
        model: "gpt-5.4",
        cache: "cold",
        model_roundtrips: 2,
        subtool_calls_server: 3,
        subtool_calls_reported: 3,
        input_tokens: 1900,
        cached_input_tokens: null,
        output_tokens: 260,
        total_ms: 2100,
      }),
      makeSampleRecord({
        arm: "pi_codemode",
        provider: "anthropic",
        model: "claude-sonnet-4-6",
        cache: "cold",
        model_roundtrips: 2,
        subtool_calls_server: 3,
        subtool_calls_reported: 3,
        input_tokens: 1700,
        cached_input_tokens: null,
        output_tokens: 210,
        total_ms: 1900,
      }),
    ];

    const summary = aggregateBenchmarkSummary(records);
    assert.equal(summary.same_model_comparisons.length, 1);
    const sameGroup = summary.same_model_comparisons[0];
    assert.equal(sameGroup.provider, "openai");
    assert.equal(sameGroup.model, "gpt-5.4");
    assert.equal(sameGroup.baseline_arm, "individual");
    assert.deepEqual(
      sameGroup.buckets.map((b) => b.arm),
      ["individual", "brief", "codex_codemode"],
    );

    const briefDelta = sameGroup.deltas_vs_baseline.find((d) => d.arm === "brief");
    assert.ok(briefDelta);
    assert.equal(briefDelta.roundtrip_delta, -2);
    assert.equal(briefDelta.input_tokens_delta, -1500);
    assert.equal(briefDelta.total_ms_delta, -1600);

    const codexBucket = sameGroup.buckets.find((b) => b.arm === "codex_codemode");
    assert.equal(codexBucket?.avg_cached_input_tokens, null);
    const individualBucket = sameGroup.buckets.find((b) => b.arm === "individual");
    assert.equal(individualBucket?.avg_cached_input_tokens, 0);

    assert.equal(summary.cross_model_comparisons.length, 1);
    assert.equal(summary.cross_model_comparisons[0].comparable_apples_to_apples, false);
    assert.equal(summary.cross_model_comparisons[0].buckets.length, 4);

    const markdown = formatBenchmarkMarkdown(summary);
    assert.ok(markdown.includes("## Same-Model Comparisons"));
    assert.ok(markdown.includes("## Cross-Model Comparisons (Non-Comparable)"));
    assert.ok(markdown.includes("N/A (null)"));
    assert.ok(!markdown.includes("anthropic / claude-sonnet-4-6 (cold, baseline:"));
  });
});

describe("P1 Codex CLI read-only probe", () => {
  it("parses version and code_mode feature flags accurately", () => {
    assert.equal(parseCodexVersion("codex-cli 0.173.0\n"), "0.173.0");
    const flags = parseCodexFeaturesList(
      [
        "code_mode                                under development  false",
        "code_mode_host                           stable             true",
        "code_mode_only                           under development  false",
        "code_mode_buffered_exec                  removed            false",
      ].join("\n"),
    );
    assert.equal(flags.length, 4);
    assert.deepEqual(flags[0], {
      name: "code_mode",
      stage: "under development",
      enabled: false,
    });
    assert.deepEqual(flags[1], {
      name: "code_mode_host",
      stage: "stable",
      enabled: true,
    });
  });

  it("executes live read-only probe against locally installed codex-cli with zero LLM calls", async () => {
    const result = await probeLocalCodexCli();
    assert.equal(result.available, true, `expected local codex-cli available, got error: ${String(result.error)}`);
    assert.ok(result.version !== null && result.version.length > 0);
    assert.ok(result.codeMode !== null, "expected code_mode flag in codex features list");
    assert.ok(result.codeModeOnly !== null, "expected code_mode_only flag in codex features list");
    assert.ok(result.codeModeHost !== null, "expected code_mode_host flag in codex features list");
    assert.equal(result.p1ExperimentFlagsAvailable, true);
  });
});
