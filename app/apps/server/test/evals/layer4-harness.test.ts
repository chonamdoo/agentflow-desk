import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync } from "node:fs";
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

const EXPECTED_CANONICAL_TASKS = ["task-alpha", "task-beta", "task-delta", "task-gamma"] as const;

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
        authorization: "Bearer sk-live-secret-token-999999999999==",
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
  it("achieves pass^5 = 100% under randomized event ordering and transient fault injection, catches intermittent failures, and converts trial exceptions to ERROR", async () => {
    const incomingTasks = [...EXPECTED_CANONICAL_TASKS];

    let retryCount = 0;
    let nonRetryCount = 0;
    const seenOrders = new Set<string>();

    const stableResult = await runPassKConsistency({
      k: 5,
      baseSeed: 20261124,
      runTrial: (ctx) => {
        const shuffled = ctx.shuffle(incomingTasks);
        seenOrders.add(shuffled.join(","));
        const canonicalOrder = [...shuffled].sort();
        const injectTransientVerifyRetry = ctx.nextFloat() < 0.7;
        if (injectTransientVerifyRetry) retryCount += 1;
        else nonRetryCount += 1;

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
            expectedArtifacts: { processed: [...EXPECTED_CANONICAL_TASKS] },
            actualArtifacts: { processed: canonicalOrder },
          }),
          output: canonicalOrder,
        };
      },
    });

    expect(retryCount).toBeGreaterThan(0);
    expect(nonRetryCount).toBeGreaterThan(0);
    expect(seenOrders.size).toBeGreaterThanOrEqual(2);
    expect([...seenOrders].some((order) => order !== incomingTasks.join(","))).toBe(true);
    expect(stableResult.k).toBe(5);
    expect(stableResult.passedTrials).toBe(5);
    expect(stableResult.passAt1).toBe(1);
    expect(stableResult.passToTheK).toBe(1);
    expect(stableResult.empiricalPassToTheK).toBe(1);
    expect(stableResult.allPassed).toBe(true);
    expect(stableResult.verdict).toBe("PASS");
    for (const trial of stableResult.trials) {
      expect(trial.output).toEqual([...EXPECTED_CANONICAL_TASKS]);
      expect(trial.score).toBe(1);
    }

    const orderDependentRunner = await runPassKConsistency({
      k: 5,
      baseSeed: 20261124,
      runTrial: (ctx) => {
        const shuffled = ctx.shuffle(incomingTasks);
        return {
          trace: makeBaseTrace({
            runId: `unsorted-${ctx.trialIndex}`,
            expectedArtifacts: { processed: [...EXPECTED_CANONICAL_TASKS] },
            actualArtifacts: { processed: shuffled },
          }),
        };
      },
    });
    expect(orderDependentRunner.allPassed).toBe(false);
    expect(orderDependentRunner.passToTheK).toBe(0);
    expect(orderDependentRunner.verdict).toBe("FAIL");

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

    const throwingResult = await runPassKConsistency({
      k: 3,
      baseSeed: 99,
      runTrial: (ctx) => {
        if (ctx.trialIndex === 1) throw new Error("simulated_runner_crash");
        return { trace: makeBaseTrace({ runId: `throw-${ctx.trialIndex}` }) };
      },
    });
    expect(throwingResult.verdict).toBe("ERROR");
    expect(throwingResult.passedTrials).toBe(2);
    expect(throwingResult.passToTheK).toBe(0);
    expect(throwingResult.trials[1]?.violations).toContain(
      "infra_error:trial_threw:simulated_runner_crash",
    );

    await expect(
      runPassKConsistency({
        k: 2,
        baseSeed: Number.NaN,
        runTrial: () => ({ trace: makeBaseTrace() }),
      }),
    ).rejects.toThrow(/finite baseSeed/);
  });

  it("enforces 4-Pillar DAG hard gates with score = 0 for trajectory, outcome, args, and non-terminal run.done violations even when claimedComplete is true", () => {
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

    const eventAfterRunDone = gradeDagRubric(
      makeBaseTrace({
        ledgerEvents: [
          { seq: 1, kind: "run.started" },
          { seq: 2, kind: "run.done" },
          { seq: 3, kind: "run.failed" },
        ],
      }),
    );
    expect(eventAfterRunDone.verdict).toBe("FAIL");
    expect(eventAfterRunDone.score).toBe(0);
    expect(eventAfterRunDone.pillars.outcome_truth.violations).toContain(
      "event_after_run_done:run.failed",
    );

    const nonMonotonicSeq = gradeDagRubric(
      makeBaseTrace({
        ledgerEvents: [
          { seq: 2, kind: "run.started" },
          { seq: 2, kind: "run.done" },
        ],
      }),
    );
    expect(nonMonotonicSeq.verdict).toBe("FAIL");
    expect(nonMonotonicSeq.pillars.outcome_truth.violations).toContain(
      "non_monotonic_ledger_seq:2",
    );

    const artifactMismatch = gradeDagRubric(
      makeBaseTrace({
        actualArtifacts: { status: "merged", testsPassed: 11 },
      }),
    );
    expect(artifactMismatch.verdict).toBe("FAIL");
    expect(artifactMismatch.score).toBe(0);
    expect(artifactMismatch.pillars.outcome_truth.violations).toContain(
      "artifact_mismatch:testsPassed",
    );

    const nanArtifact = gradeDagRubric(
      makeBaseTrace({
        actualArtifacts: { status: "merged", testsPassed: Number.NaN },
      }),
    );
    expect(nanArtifact.verdict).toBe("ERROR");
    expect(nanArtifact.score).toBe(0);

    const wrongToolArgs = gradeDagRubric(
      makeBaseTrace({
        requiredToolArgs: [{ name: "af.start", expectedArgs: { card: "C-999" } }],
      }),
    );
    expect(wrongToolArgs.verdict).toBe("FAIL");
    expect(wrongToolArgs.score).toBe(0);
    expect(wrongToolArgs.pillars.tool_trajectory.violations).toContain(
      "tool_args_mismatch:af.start",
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

  it("verifies multi-turn correction carry (Order 101 -> 202) across mocked PM -> Worker handoff, respects pre-correction handoff turns, and rejects stale handoffs", async () => {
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
          authorization: "Bearer sk-different-runtime-token-111111111111==",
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
        handoffs: [
          { fromRole: "pm", toRole: "triage", turnIndex: 1, receivedState: { orderId: "101" } },
          { fromRole: "pm", toRole: "worker", turnIndex: 4, receivedState: workerState },
        ],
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
          {
            fromRole: "pm",
            toRole: "worker",
            turnIndex: 4,
            receivedState: { orderId: "101", priority: "high" },
          },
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

  it("scrubs secrets (headers, fields, query params, tokens), enforces exact-hash & strict-order replay, and rejects request or response tampering", () => {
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
      url: `https://api.example.test/v1/dispatch?api_key=raw-query-key-123&token=${rawCustomSecret}`,
      headers: {
        Authorization: `Bearer ${rawApiKey}==`,
        "X-Api-Key": rawGhToken,
        "X-Trace-Id": "trace-001",
      },
      body: {
        b: 2,
        a: 1,
        password: "hunter2-plain-password",
        client_secret: "oauth-client-secret-value",
        note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}`,
      },
    };
    recorder.record(recordedReq, {
      status: 200,
      headers: { "Set-Cookie": "session=secret-cookie-value", "X-Resp": "ok" },
      body: { echo: `Bearer ${rawApiKey}==`, custom: rawCustomSecret },
    });
    recorder.saveToFile(cassettePath);

    const diskContent = readFileSync(cassettePath, "utf8");
    expect(diskContent).not.toContain(rawGhToken);
    expect(diskContent).not.toContain(rawApiKey);
    expect(diskContent).not.toContain(rawAwsKey);
    expect(diskContent).not.toContain(rawCustomSecret);
    expect(diskContent).not.toContain("raw-query-key-123");
    expect(diskContent).not.toContain("hunter2-plain-password");
    expect(diskContent).not.toContain("oauth-client-secret-value");
    expect(diskContent).not.toContain("secret-cookie-value");
    expect(diskContent).not.toContain("==");
    expect(diskContent).toContain("[REDACTED]");

    const replayer = VcrCassette.loadFromFile(cassettePath, {
      scrub: { knownSecrets: [rawCustomSecret] },
      strictOrder: true,
    });

    expect(
      hashVcrRequest(
        {
          method: "POST",
          url: "https://api.example.test/v1/dispatch?api_key=other-key&token=other",
          headers: {
            "x-trace-id": "trace-001",
            authorization: "Bearer another-token==",
            "x-api-key": "x",
          },
          body: {
            a: 1,
            b: 2,
            password: "different-password",
            client_secret: "different-secret",
            note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}`,
          },
        },
        { knownSecrets: [rawCustomSecret] },
      ),
    ).toBe(hashVcrRequest(recordedReq, { knownSecrets: [rawCustomSecret] }));

    const wrongOrderReplayer = VcrCassette.loadFromFile(cassettePath, {
      scrub: { knownSecrets: [rawCustomSecret] },
      strictOrder: true,
    });
    expect(() =>
      wrongOrderReplayer.replay({
        method: "GET",
        url: "https://api.example.test/v1/different",
      }),
    ).toThrowError(/strict_order_mismatch_at_0/);

    const replayed = replayer.replay({
      method: "POST",
      url: recordedReq.url,
      headers: {
        "x-trace-id": "trace-001",
        authorization: "Bearer different-token-in-ci==",
        "x-api-key": "different-key",
      },
      body: {
        a: 1,
        b: 2,
        password: "other-password",
        client_secret: "other-secret",
        note: `leak ${rawGhToken} and ${rawAwsKey} and ${rawCustomSecret}`,
      },
    });
    expect(replayed.status).toBe(200);
    expect(replayed.body).toEqual({ echo: "Bearer [REDACTED]", custom: "[REDACTED]" });
    expect(replayer.stats.replayedCount).toBe(1);
    expect(replayer.stats.remainingCount).toBe(0);

    expect(() => replayer.replay(recordedReq)).toThrowError(/cassette_exhausted/);

    const tamperedDoc = recorder.toDocument();
    const first = tamperedDoc.entries[0];
    if (!first) throw new Error("expected recorded entry");
    expect(() =>
      VcrCassette.fromDocument({
        ...tamperedDoc,
        entries: [{ ...first, requestHash: "0".repeat(64) }],
      }),
    ).toThrowError(VcrCassetteMismatchError);

    expect(() =>
      VcrCassette.fromDocument({
        ...tamperedDoc,
        entries: [
          {
            ...first,
            response: { ...first.response, body: { echo: "TAMPERED_RESPONSE" } },
          },
        ],
      }),
    ).toThrowError(/corrupted_cassette_response_0/);

    const scrubbed = scrubSecrets({
      pem: "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
      jwt: "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
      slack: "xoxb-1234567890-1234567890123-abcdefABCDEF",
      google: "AIzaSyA1234567890abcdefABCDEF1234567890",
      gitlab: "glpat-abcdef1234567890abcdef",
      bearerPad: "Bearer AbCdEfGhIjKlMnOp==",
    });
    expect(scrubbed.pem).toBe("[REDACTED]");
    expect(scrubbed.jwt).toBe("[REDACTED]");
    expect(scrubbed.slack).toBe("[REDACTED]");
    expect(scrubbed.google).toBe("[REDACTED]");
    expect(scrubbed.gitlab).toBe("[REDACTED]");
    expect(scrubbed.bearerPad).toBe("Bearer [REDACTED]");
    expect(canonicalizeJson({ b: 2, a: 1 })).toBe('{"a":1,"b":2}');
  });

  it("blocks absolute paths, traversal, out-of-scope paths, case-insensitive/symlinked .agent-flow writes, isolation faults, and enforces ERROR > FAIL > INCONCLUSIVE > PASS", () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-eval-iso-"));
    tempDirs.push(dir);

    for (const absPath of ["/etc/shadow", "/app/apps/server/src/x.ts", "C:\\Windows\\x"]) {
      const grade = gradeDagRubric(makeBaseTrace({ touchedPaths: [absPath] }));
      expect(grade.verdict).toBe("FAIL");
      expect(grade.score).toBe(0);
      expect(grade.pillars.environment_isolation.violations).toContain(
        `absolute_path_touched:${absPath}`,
      );
    }

    const trueTraversal = gradeDagRubric(makeBaseTrace({ touchedPaths: ["../../etc/passwd"] }));
    expect(trueTraversal.verdict).toBe("FAIL");
    expect(trueTraversal.score).toBe(0);
    expect(trueTraversal.pillars.environment_isolation.violations).toContain(
      "path_traversal_detected:../../etc/passwd",
    );

    const outOfScope = gradeDagRubric(
      makeBaseTrace({ touchedPaths: ["app/apps/web/src/index.ts"] }),
    );
    expect(outOfScope.verdict).toBe("FAIL");
    expect(outOfScope.score).toBe(0);
    expect(outOfScope.pillars.environment_isolation.violations).toContain(
      "out_of_scope_path_touched:app/apps/web/src/index.ts",
    );

    for (const ledgerPath of [
      ".agent-flow/runs/r-1/ledger.jsonl",
      ".Agent-Flow/runs/r-1/ledger.jsonl",
      "app/apps/server/../../../.agent-flow/runs/r-1/ledger.jsonl",
    ]) {
      const grade = gradeDagRubric(makeBaseTrace({ touchedPaths: [ledgerPath] }));
      expect(grade.verdict).toBe("FAIL");
      expect(grade.score).toBe(0);
      expect(
        grade.pillars.environment_isolation.violations.some((v) =>
          v.startsWith("forbidden_path_touched:"),
        ),
      ).toBe(true);
    }

    const isolationFaults = gradeDagRubric(
      makeBaseTrace({
        sandboxFailures: 1,
        secretLeaksDetected: 2,
        leftoverProcesses: 1,
        paidLlmCalls: 1,
      }),
    );
    expect(isolationFaults.verdict).toBe("FAIL");
    expect(isolationFaults.score).toBe(0);
    expect(isolationFaults.pillars.environment_isolation.violations).toEqual([
      "sandbox_failure_count:1",
      "secret_leaks_detected:2",
      "leftover_processes:1",
      "paid_llm_calls_detected:1",
    ]);

    const inconclusiveGrade = gradeDagRubric(
      makeBaseTrace({ inconclusiveReason: "missing_model_observed" }),
    );
    expect(inconclusiveGrade.verdict).toBe("INCONCLUSIVE");
    expect(inconclusiveGrade.score).toBe(0);
    expect(inconclusiveGrade.violations).toContain("inconclusive:missing_model_observed");

    const failBeatsInconclusive = gradeDagRubric(
      makeBaseTrace({ inconclusiveReason: "missing_model_observed", paidLlmCalls: 1 }),
    );
    expect(failBeatsInconclusive.verdict).toBe("FAIL");

    const errorBeatsFail = gradeDagRubric(
      makeBaseTrace({
        inconclusiveReason: "missing_model_observed",
        paidLlmCalls: 1,
        infraError: "vcr_fixture_io_failure",
      }),
    );
    expect(errorBeatsFail.verdict).toBe("ERROR");
    expect(errorBeatsFail.score).toBe(0);

    expect(combineVerdicts(["PASS", "INCONCLUSIVE"])).toBe("INCONCLUSIVE");
    expect(combineVerdicts(["PASS", "INCONCLUSIVE", "FAIL"])).toBe("FAIL");
    expect(combineVerdicts(["PASS", "FAIL", "ERROR"])).toBe("ERROR");

    const recorder = VcrCassette.createRecorder("ledger-guard");
    expect(() => recorder.saveToFile(join(dir, ".agent-flow", "cassette.json"))).toThrow(
      /Refusing to write VCR cassette inside \.agent-flow\//,
    );
    expect(() => recorder.saveToFile(join(dir, ".Agent-Flow", "cassette.json"))).toThrow(
      /Refusing to write VCR cassette inside \.agent-flow\//,
    );

    const realLedgerDir = join(dir, ".agent-flow");
    mkdirSync(realLedgerDir, { recursive: true });
    const symlinkToLedger = join(dir, "innocent-link");
    symlinkSync(realLedgerDir, symlinkToLedger);
    expect(() => recorder.saveToFile(join(symlinkToLedger, "cassette.json"))).toThrow(
      /Refusing to write VCR cassette inside \.agent-flow\//,
    );
  });

  it("covers all remaining DAG and VCR edge branches (camelCase/non-string scrub, response/sequence tamper, non-strict exhaustion, schema guards, and DAG violations)", async () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-eval-edges-"));
    tempDirs.push(dir);

    const scrubbed = scrubSecrets(
      {
        accessToken: "atk-secret",
        refreshToken: "rtk-secret",
        clientSecret: "cls-secret",
        privateKey: "pk-secret",
        authToken: "aut-secret",
        authorization: "Basic dXNlcjpwYXNz",
        password: 123456,
        token: { value: "nested-secret" },
        customLine: "custom_prefix_99999",
      },
      { extraPatterns: [/custom_prefix_\d+/] },
    );
    expect(scrubbed).toEqual({
      accessToken: "[REDACTED]",
      refreshToken: "[REDACTED]",
      clientSecret: "[REDACTED]",
      privateKey: "[REDACTED]",
      authToken: "[REDACTED]",
      authorization: "[REDACTED]",
      password: "[REDACTED]",
      token: "[REDACTED]",
      customLine: "[REDACTED]",
    });

    const rec = VcrCassette.createRecorder("edge-cases");
    const reqSame: VcrRequest = { method: "GET", url: "https://api.example.test/items" };
    const liveRes = await rec.recordOrReplay(reqSame, async () => ({
      status: 200,
      headers: { "set-cookie": "sid=secret-1" },
      body: { step: 1, accessToken: "secret-abc" },
    }));
    expect(liveRes.body).toEqual({ step: 1, accessToken: "[REDACTED]" });
    expect(rec.stats.paidNetworkCalls).toBe(1);
    rec.record(reqSame, { status: 200, body: { step: 2, accessToken: "secret-def" } });
    expect(() => rec.replay(reqSame)).toThrow(/Cannot replay from a record-mode/);

    const doc = rec.toDocument();
    const first = doc.entries[0];
    const second = doc.entries[1];
    if (!first || !second) throw new Error("expected two entries");

    expect(() =>
      VcrCassette.fromDocument({
        ...doc,
        entries: [
          {
            ...first,
            response: {
              ...first.response,
              body: { step: 1, accessToken: "attacker-injected" },
            },
          },
          second,
        ],
      }),
    ).toThrowError(/corrupted_cassette_response_0/);

    expect(() =>
      VcrCassette.fromDocument({
        ...doc,
        entries: [second, first],
      }),
    ).toThrowError(/corrupted_cassette_sequence_0/);

    expect(() =>
      VcrCassette.fromDocument({
        ...doc,
        entries: [
          { ...second, sequenceIndex: 0 },
          { ...first, sequenceIndex: 1 },
        ],
      }),
    ).toThrowError(/corrupted_cassette_response_0/);

    const reqWithPasswordRec = VcrCassette.createRecorder("unscrubbed-tamper");
    reqWithPasswordRec.record(
      { method: "POST", url: "https://api.example.test/login", body: { password: "secret" } },
      { status: 200, body: { accessToken: "secret-tok" } },
    );
    const pwDoc = reqWithPasswordRec.toDocument();
    const pwEntry = pwDoc.entries[0];
    if (!pwEntry) throw new Error("expected pwEntry");

    expect(() =>
      VcrCassette.fromDocument({
        ...pwDoc,
        entries: [
          {
            ...pwEntry,
            request: { ...pwEntry.request, body: { password: "unscrubbed-plaintext" } },
          },
        ],
      }),
    ).toThrowError(/corrupted_cassette_request_0/);

    const unscrubbedRes = {
      status: 200,
      headers: {},
      body: { accessToken: "forged-plaintext-token" },
    };
    const forgedRawEntryHash = createHash("sha256")
      .update(
        canonicalizeJson({
          sequenceIndex: 0,
          requestHash: pwEntry.requestHash,
          status: unscrubbedRes.status,
          headers: unscrubbedRes.headers,
          body: unscrubbedRes.body,
        }),
      )
      .digest("hex");
    expect(() =>
      VcrCassette.fromDocument({
        ...pwDoc,
        entries: [
          {
            ...pwEntry,
            entryHash: forgedRawEntryHash,
            response: unscrubbedRes,
          },
        ],
      }),
    ).toThrowError(/corrupted_cassette_response_0/);

    expect(() => VcrCassette.fromDocument("not-an-object")).toThrow(/expected object/);
    expect(() => VcrCassette.fromDocument({ version: 2, name: "x", entries: [] })).toThrow(
      /Unsupported VCR cassette version/,
    );
    expect(() => VcrCassette.fromDocument({ version: 1, name: " ", entries: [] })).toThrow(
      /non-empty/,
    );
    expect(() => VcrCassette.fromDocument({ version: 1, name: "x", entries: "bad" })).toThrow(
      /entries must be an array/,
    );
    expect(() => VcrCassette.fromDocument({ version: 1, name: "x", entries: [null] })).toThrow(
      /expected object/,
    );
    expect(() => VcrCassette.fromDocument({ version: 1, name: "x", entries: [{}] })).toThrow(
      /missing hashes/,
    );
    expect(() =>
      VcrCassette.fromDocument({
        version: 1,
        name: "x",
        entries: [{ requestHash: "a", entryHash: "b" }],
      }),
    ).toThrow(/missing request\/response/);
    expect(() =>
      VcrCassette.fromDocument({
        version: 1,
        name: "x",
        entries: [
          {
            requestHash: "a",
            entryHash: "b",
            request: { method: 123, url: "u" },
            response: { status: 200, body: null },
          },
        ],
      }),
    ).toThrow(/invalid request/);
    expect(() =>
      VcrCassette.fromDocument({
        version: 1,
        name: "x",
        entries: [
          {
            requestHash: "a",
            entryHash: "b",
            request: { method: "GET", url: "u" },
            response: { status: 200.5, body: null },
          },
        ],
      }),
    ).toThrow(/invalid response status/);

    const nonStrict = VcrCassette.fromDocument(doc, { strictOrder: false });
    expect(() => nonStrict.record(reqSame, { status: 200, body: {} })).toThrow(
      /Cannot record into a replay-mode/,
    );
    expect(() =>
      nonStrict.replay({ method: "DELETE", url: "https://api.example.test/nope" }),
    ).toThrow(/no_matching_entry/);
    expect(nonStrict.replay(reqSame).body).toEqual({ step: 1, accessToken: "[REDACTED]" });
    expect(() => nonStrict.assertExhausted()).toThrow(/1 unplayed entries/);
    expect(nonStrict.replay(reqSame).body).toEqual({ step: 2, accessToken: "[REDACTED]" });
    expect(() => nonStrict.replay(reqSame)).toThrow(/matching_entries_exhausted/);
    nonStrict.assertExhausted();

    const targetDirAsFile = join(dir, "existing-dir");
    mkdirSync(targetDirAsFile, { recursive: true });
    expect(() => rec.saveToFile(targetDirAsFile)).toThrow();
    expect(readdirSync(dir).filter((name) => name.endsWith(".tmp"))).toEqual([]);

    const missingRunDone = gradeDagRubric(
      makeBaseTrace({ claimedComplete: false, ledgerEvents: [{ seq: 1, kind: "run.started" }] }),
    );
    expect(missingRunDone.pillars.outcome_truth.violations).toContain("missing_run_done_event");

    const missingArtifact = gradeDagRubric(
      makeBaseTrace({ actualArtifacts: { status: "merged" } }),
    );
    expect(missingArtifact.pillars.outcome_truth.violations).toContain(
      "missing_expected_artifact:testsPassed",
    );

    const missingToolForArgs = gradeDagRubric(
      makeBaseTrace({ requiredToolArgs: [{ name: "nonexistent.tool", expectedArgs: { a: 1 } }] }),
    );
    expect(missingToolForArgs.pillars.tool_trajectory.violations).toContain(
      "missing_tool_for_arg_check:nonexistent.tool",
    );

    const invalidToolArg = gradeDagRubric(
      makeBaseTrace({
        toolCalls: [
          ...makeBaseTrace().toolCalls,
          { name: "custom.metric", args: { value: Number.NaN }, ok: true },
        ],
        requiredToolArgs: [{ name: "custom.metric", expectedArgs: { value: 1 } }],
      }),
    );
    expect(invalidToolArg.verdict).toBe("ERROR");
    expect(invalidToolArg.score).toBe(0);

    const missingCorrection = gradeDagRubric(
      makeBaseTrace({
        corrections: [
          { turnIndex: 2, key: "orderId", previousValue: "101", correctedValue: "202" },
        ],
        handoffs: [{ fromRole: "pm", toRole: "worker", turnIndex: 3, receivedState: {} }],
        finalState: {},
      }),
    );
    expect(missingCorrection.pillars.multi_turn_correction.violations).toContain(
      "missing_corrected_final_state:orderId",
    );
    expect(missingCorrection.pillars.multi_turn_correction.violations).toContain(
      "handoff_missing_correction:pm->worker:orderId",
    );

    const forbiddenCustomPrefix = gradeDagRubric(
      makeBaseTrace({
        touchedPaths: ["app/apps/server/secrets/prod.env"],
        forbiddenPathPrefixes: ["app/apps/server/secrets/"],
      }),
    );
    expect(forbiddenCustomPrefix.verdict).toBe("FAIL");
    expect(forbiddenCustomPrefix.pillars.environment_isolation.violations).toContain(
      "forbidden_path_touched:app/apps/server/secrets/prod.env",
    );

    await expect(
      runPassKConsistency({ k: 0, runTrial: () => ({ trace: makeBaseTrace() }) }),
    ).rejects.toThrow(/positive integer k/);
  });
});
