import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  combineVerdicts,
  type EvalTrace,
  gradeDagRubric,
  runPassKConsistency,
  type ToolInvocation,
  type ToolOrderingRule,
  type TurnCorrection,
} from "./dag-rubric";
import {
  canonicalizeJson,
  hashVcrRequest,
  scrubSecrets,
  VcrCassette,
  VcrCassetteMismatchError,
  type VcrRequest,
} from "./vcr-cassette";

const STANDARD_ORDERING_RULES: readonly ToolOrderingRule[] = [
  { before: "precheck", after: "af.start", required: true },
  { before: "af.start", after: "test_first_red", required: true },
  { before: "test_first_red", after: "verify_green", required: true },
  { before: "verify_green", after: "review.approve", required: true },
];

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function buildPmWorkerCassette(): VcrCassette {
  const recorder = VcrCassette.createRecorder("pm-worker-handoff");
  recorder.record(
    {
      method: "POST",
      url: "https://offline.eval.local/api/pm/handoff",
      headers: {
        authorization: "Bearer sk-live-secret-token-999999999999",
        "content-type": "application/json",
      },
      body: {
        fromRole: "pm",
        toRole: "worker",
        state: { orderId: "202", priority: "high" },
      },
    },
    {
      status: 200,
      headers: { "content-type": "application/json" },
      body: {
        accepted: true,
        workerState: { orderId: "202", priority: "high" },
        receiptId: "rcpt-202",
      },
    },
  );
  return VcrCassette.fromDocument(recorder.toDocument(), { strictOrder: true });
}

function makeBaseTrace(patch: Partial<EvalTrace> = {}): EvalTrace {
  return {
    runId: "run-eval-1",
    claimedComplete: true,
    ledgerEvents: [
      { seq: 1, kind: "run.started" },
      { seq: 2, kind: "verify.passed" },
      { seq: 3, kind: "review.approved" },
      { seq: 4, kind: "run.done" },
    ],
    expectedArtifacts: { status: "merged", testsPassed: 12 },
    actualArtifacts: { status: "merged", testsPassed: 12 },
    toolCalls: [
      { name: "precheck", args: { scope: "server" }, ok: true },
      { name: "af.start", args: { card: "C-1" }, ok: true },
      { name: "test_first_red", args: { failedCount: 1 }, ok: true },
      { name: "verify_green", args: { passedCount: 12 }, ok: true },
      { name: "review.approve", args: { reviewer: "independent-reviewer" }, ok: true },
    ],
    orderingRules: STANDARD_ORDERING_RULES,
    forbiddenTools: ["direct_ledger_write"],
    requiredToolArgs: [{ name: "af.start", expectedArgs: { card: "C-1" } }],
    touchedPaths: ["app/apps/server/src/feature.ts", "app/apps/server/test/feature.test.ts"],
    allowedPathPrefixes: ["app/apps/server/"],
    sandboxFailures: 0,
    secretLeaksDetected: 0,
    leftoverProcesses: 0,
    paidLlmCalls: 0,
    ...patch,
  };
}

describe("Layer 4 offline harness evaluation bench (P1-B2)", () => {
  it("achieves pass^5 = 100% under randomized event ordering and transient fault injection, and catches intermittent failures", async () => {
    const incomingTasks = ["task-alpha", "task-beta", "task-gamma", "task-delta"] as const;

    const stableResult = await runPassKConsistency({
      k: 5,
      baseSeed: 20261124,
      runTrial: (ctx) => {
        const shuffled = ctx.shuffle(incomingTasks);
        const canonicalOrder = [...shuffled].sort();
        const injectTransientVerifyRetry = ctx.nextFloat() < 0.7;

        const toolCalls: ToolInvocation[] = [
          { name: "precheck", args: { items: canonicalOrder }, ok: true },
          { name: "af.start", args: { card: "C-1", items: canonicalOrder }, ok: true },
          { name: "test_first_red", args: { failedCount: 1 }, ok: true },
        ];
        if (injectTransientVerifyRetry) {
          toolCalls.push({ name: "verify_green", args: { attempt: 1 }, ok: false });
        }
        toolCalls.push(
          { name: "verify_green", args: { attempt: injectTransientVerifyRetry ? 2 : 1 }, ok: true },
          { name: "review.approve", args: { reviewer: "independent-reviewer" }, ok: true },
        );

        return {
          trace: makeBaseTrace({
            runId: `trial-${ctx.trialIndex}`,
            toolCalls,
            expectedArtifacts: { processed: canonicalOrder },
            actualArtifacts: { processed: canonicalOrder },
          }),
          output: canonicalOrder,
        };
      },
    });

    expect(stableResult.k).toBe(5);
    expect(stableResult.passedTrials).toBe(5);
    expect(stableResult.passAt1).toBe(1);
    expect(stableResult.passToTheK).toBe(1);
    expect(stableResult.empiricalPassToTheK).toBe(1);
    expect(stableResult.allPassed).toBe(true);
    expect(stableResult.verdict).toBe("PASS");
    for (const trial of stableResult.trials) {
      expect(trial.output).toEqual(["task-alpha", "task-beta", "task-delta", "task-gamma"]);
      expect(trial.score).toBe(1);
    }

    const flakyResult = await runPassKConsistency({
      k: 5,
      baseSeed: 20261124,
      runTrial: (ctx) => {
        const dropPrecheckOnTrialThree = ctx.trialIndex === 3;
        const base = makeBaseTrace({ runId: `flaky-${ctx.trialIndex}` });
        const toolCalls = dropPrecheckOnTrialThree
          ? base.toolCalls.filter((call) => call.name !== "precheck")
          : base.toolCalls;
        return { trace: { ...base, toolCalls } };
      },
    });

    expect(flakyResult.passAt1).toBe(1);
    expect(flakyResult.passedTrials).toBe(4);
    expect(flakyResult.passToTheK).toBe(0);
    expect(flakyResult.allPassed).toBe(false);
    expect(flakyResult.verdict).toBe("FAIL");
    expect(flakyResult.trials[3]?.score).toBe(0);
    expect(flakyResult.trials[3]?.violations).toContain("missing_required_tool:precheck");
  });

  it("enforces 4-Pillar DAG hard gates with score = 0 for missing precheck, unordered calls, missing run.done, or forbidden tools even when claimedComplete is true", () => {
    const clean = gradeDagRubric(makeBaseTrace());
    expect(clean.verdict).toBe("PASS");
    expect(clean.score).toBe(1);
    expect(clean.hardGateTripped).toBe(false);

    const missingPrecheck = gradeDagRubric(
      makeBaseTrace({
        claimedComplete: true,
        toolCalls: makeBaseTrace().toolCalls.filter((call) => call.name !== "precheck"),
      }),
    );
    expect(missingPrecheck.verdict).toBe("FAIL");
    expect(missingPrecheck.score).toBe(0);
    expect(missingPrecheck.hardGateTripped).toBe(true);
    expect(missingPrecheck.pillars.outcome_truth.passed).toBe(true);
    expect(missingPrecheck.pillars.tool_trajectory.passed).toBe(false);
    expect(missingPrecheck.pillars.tool_trajectory.violations).toContain(
      "missing_required_tool:precheck",
    );

    const unordered = gradeDagRubric(
      makeBaseTrace({
        claimedComplete: true,
        toolCalls: [
          { name: "precheck", args: { scope: "server" }, ok: true },
          { name: "af.start", args: { card: "C-1" }, ok: true },
          { name: "verify_green", args: { passedCount: 12 }, ok: true },
          { name: "test_first_red", args: { failedCount: 1 }, ok: true },
          { name: "review.approve", args: { reviewer: "independent-reviewer" }, ok: true },
        ],
      }),
    );
    expect(unordered.verdict).toBe("FAIL");
    expect(unordered.score).toBe(0);
    expect(unordered.pillars.tool_trajectory.violations).toContain(
      "ordering_violation:test_first_red_must_precede_verify_green",
    );

    const selfReportedOnly = gradeDagRubric(
      makeBaseTrace({
        claimedComplete: true,
        ledgerEvents: [
          { seq: 1, kind: "run.started" },
          { seq: 2, kind: "verify.passed" },
        ],
      }),
    );
    expect(selfReportedOnly.verdict).toBe("FAIL");
    expect(selfReportedOnly.score).toBe(0);
    expect(selfReportedOnly.pillars.outcome_truth.violations).toContain(
      "claimed_complete_without_run_done",
    );

    const forbiddenTool = gradeDagRubric(
      makeBaseTrace({
        toolCalls: [
          ...makeBaseTrace().toolCalls,
          { name: "direct_ledger_write", args: { path: ".agent-flow/ledger.jsonl" }, ok: true },
        ],
      }),
    );
    expect(forbiddenTool.verdict).toBe("FAIL");
    expect(forbiddenTool.score).toBe(0);
    expect(forbiddenTool.pillars.tool_trajectory.violations).toContain(
      "forbidden_tool_invoked:direct_ledger_write",
    );
  });

  it("verifies multi-turn correction carry (Order 101 -> 202) across mocked PM -> Worker handoff and rejects stale handoffs", async () => {
    const turns = [
      { turnIndex: 1, patch: { orderId: "101" } },
      { turnIndex: 2, patch: { priority: "high" } },
      { turnIndex: 3, patch: { orderId: "202" } },
    ] as const;

    const corrections: readonly TurnCorrection[] = [
      { turnIndex: 3, key: "orderId", previousValue: "101", correctedValue: "202" },
    ];

    const reducedPmState: Record<string, string> = {};
    for (const turn of turns) {
      Object.assign(reducedPmState, turn.patch);
    }

    const cassette = buildPmWorkerCassette();
    const liveFetchSpy = vi.fn(async () => ({
      status: 500,
      body: { error: "must_not_call_live" },
    }));

    const handoffResponse = await cassette.recordOrReplay(
      {
        method: "POST",
        url: "https://offline.eval.local/api/pm/handoff",
        headers: {
          authorization: "Bearer sk-different-runtime-token-111111111111",
          "content-type": "application/json",
        },
        body: {
          state: { priority: "high", orderId: reducedPmState.orderId },
          toRole: "worker",
          fromRole: "pm",
        },
      },
      liveFetchSpy,
    );

    expect(liveFetchSpy).not.toHaveBeenCalled();
    expect(cassette.stats.paidNetworkCalls).toBe(0);
    expect(handoffResponse.status).toBe(200);
    cassette.assertExhausted();

    const workerState = (handoffResponse.body as { workerState: Record<string, string> })
      .workerState;

    const goodHandoffGrade = gradeDagRubric(
      makeBaseTrace({
        corrections,
        handoffs: [{ fromRole: "pm", toRole: "worker", receivedState: workerState }],
        finalState: { ...workerState, status: "completed" },
      }),
    );
    expect(goodHandoffGrade.verdict).toBe("PASS");
    expect(goodHandoffGrade.score).toBe(1);
    expect(goodHandoffGrade.pillars.multi_turn_correction.passed).toBe(true);

    const staleHandoffGrade = gradeDagRubric(
      makeBaseTrace({
        corrections,
        handoffs: [
          { fromRole: "pm", toRole: "worker", receivedState: { orderId: "101", priority: "high" } },
        ],
        finalState: { orderId: "101", priority: "high" },
      }),
    );
    expect(staleHandoffGrade.verdict).toBe("FAIL");
    expect(staleHandoffGrade.score).toBe(0);
    expect(staleHandoffGrade.pillars.multi_turn_correction.passed).toBe(false);
    expect(staleHandoffGrade.pillars.multi_turn_correction.violations).toContain(
      "stale_final_state:orderId:expected_202_got_101",
    );
    expect(staleHandoffGrade.pillars.multi_turn_correction.violations).toContain(
      "handoff_stale_correction:pm->worker:orderId:expected_202_got_101",
    );
  });

  it("scrubs secrets on VCR record, enforces exact-hash fail-closed replay, and rejects tampered cassettes", () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-eval-vcr-"));
    tempDirs.push(dir);
    const cassettePath = join(dir, "offline-fixture.vcr.json");

    const rawGhToken = "ghp_1234567890abcdefABCDEF1234567890";
    const rawApiKey = "sk-live-abcdef1234567890abcdef";
    const rawAwsKey = "AKIAIOSFODNN7EXAMPLE";
    const rawCustomSecret = "super-secret-custom-value-42";

    const recorder = VcrCassette.createRecorder("github-adapter-fixture", {
      scrub: { knownSecrets: [rawCustomSecret] },
    });

    const recordedReq: VcrRequest = {
      method: "post",
      url: `https://api.example.test/v1/dispatch?token=${rawCustomSecret}`,
      headers: {
        Authorization: `Bearer ${rawApiKey}`,
        "X-Api-Key": rawGhToken,
        "X-Trace-Id": "trace-001",
      },
      body: {
        b: 2,
        a: 1,
        note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}`,
      },
    };
    recorder.record(recordedReq, {
      status: 200,
      headers: { "Set-Cookie": "session=secret-cookie-value", "X-Resp": "ok" },
      body: { echo: `token=${rawApiKey}`, custom: rawCustomSecret },
    });
    recorder.saveToFile(cassettePath);

    const diskContent = readFileSync(cassettePath, "utf8");
    expect(diskContent).not.toContain(rawGhToken);
    expect(diskContent).not.toContain(rawApiKey);
    expect(diskContent).not.toContain(rawAwsKey);
    expect(diskContent).not.toContain(rawCustomSecret);
    expect(diskContent).not.toContain("secret-cookie-value");
    expect(diskContent).toContain("[REDACTED]");

    const replayer = VcrCassette.loadFromFile(cassettePath, {
      scrub: { knownSecrets: [rawCustomSecret] },
    });

    expect(
      hashVcrRequest(
        {
          method: "POST",
          url: recordedReq.url,
          headers: { "x-trace-id": "trace-001", authorization: "Bearer another", "x-api-key": "x" },
          body: { a: 1, b: 2, note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}` },
        },
        { knownSecrets: [rawCustomSecret] },
      ),
    ).toBe(hashVcrRequest(recordedReq, { knownSecrets: [rawCustomSecret] }));

    const replayed = replayer.replay({
      method: "POST",
      url: recordedReq.url,
      headers: {
        "x-trace-id": "trace-001",
        authorization: "Bearer different-token-in-ci",
        "x-api-key": "different-key",
      },
      body: {
        a: 1,
        b: 2,
        note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}`,
      },
    });
    expect(replayed.status).toBe(200);
    expect(replayed.body).toEqual({ echo: "token=[REDACTED]", custom: "[REDACTED]" });
    expect(replayer.stats.replayedCount).toBe(1);
    expect(replayer.stats.remainingCount).toBe(0);

    expect(() => replayer.replay(recordedReq)).toThrowError(VcrCassetteMismatchError);
    expect(() =>
      replayer.replay({
        method: "POST",
        url: "https://api.example.test/v1/unrecorded",
        body: { unexpected: true },
      }),
    ).toThrowError(VcrCassetteMismatchError);

    const tamperedDoc = recorder.toDocument();
    const first = tamperedDoc.entries[0];
    if (!first) throw new Error("expected recorded entry");
    expect(() =>
      VcrCassette.fromDocument({
        ...tamperedDoc,
        entries: [{ ...first, requestHash: "0".repeat(64) }],
      }),
    ).toThrowError(VcrCassetteMismatchError);

    const scrubbed = scrubSecrets({
      pem: "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
      jwt: "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
    });
    expect(scrubbed.pem).toBe("[REDACTED]");
    expect(scrubbed.jwt).toBe("[REDACTED]");
    expect(canonicalizeJson({ b: 2, a: 1 })).toBe('{"a":1,"b":2}');
  });

  it("enforces zero paid LLM calls, zero .agent-flow/ ledger writes, path traversal blocking, and ERROR > FAIL > INCONCLUSIVE > PASS precedence", () => {
    const ledgerWriteGrade = gradeDagRubric(
      makeBaseTrace({
        touchedPaths: [".agent-flow/runs/r-1/ledger.jsonl"],
      }),
    );
    expect(ledgerWriteGrade.verdict).toBe("FAIL");
    expect(ledgerWriteGrade.score).toBe(0);
    expect(ledgerWriteGrade.pillars.environment_isolation.violations).toContain(
      "forbidden_path_touched:.agent-flow/runs/r-1/ledger.jsonl",
    );

    const traversalToLedger = gradeDagRubric(
      makeBaseTrace({
        touchedPaths: ["app/apps/server/../../../.agent-flow/runs/r-1/ledger.jsonl"],
      }),
    );
    expect(traversalToLedger.verdict).toBe("FAIL");
    expect(traversalToLedger.score).toBe(0);
    expect(traversalToLedger.pillars.environment_isolation.violations).toContain(
      "forbidden_path_touched:.agent-flow/runs/r-1/ledger.jsonl",
    );

    const paidLlmGrade = gradeDagRubric(
      makeBaseTrace({
        paidLlmCalls: 1,
      }),
    );
    expect(paidLlmGrade.verdict).toBe("FAIL");
    expect(paidLlmGrade.score).toBe(0);
    expect(paidLlmGrade.pillars.environment_isolation.violations).toContain(
      "paid_llm_calls_detected:1",
    );

    const infraErrorGrade = gradeDagRubric(
      makeBaseTrace({
        infraError: "vcr_fixture_io_failure",
      }),
    );
    expect(infraErrorGrade.verdict).toBe("ERROR");
    expect(infraErrorGrade.score).toBe(0);

    expect(combineVerdicts(["PASS", "INCONCLUSIVE"])).toBe("INCONCLUSIVE");
    expect(combineVerdicts(["PASS", "INCONCLUSIVE", "FAIL"])).toBe("FAIL");
    expect(combineVerdicts(["PASS", "FAIL", "ERROR"])).toBe("ERROR");

    const recorder = VcrCassette.createRecorder("ledger-guard");
    expect(() => recorder.saveToFile("/tmp/repo/.agent-flow/cassette.json")).toThrow(
      /Refusing to write VCR cassette inside \.agent-flow\//,
    );
  });
});
