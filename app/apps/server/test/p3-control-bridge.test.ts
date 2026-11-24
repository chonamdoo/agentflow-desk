import { describe, expect, it, vi } from "vitest";
import {
  AfControlBridge,
  evaluateBoardRunCompletion,
  isBoardRunComplete,
} from "../src/af/control-bridge";
import type { AfBoardProjectBoard, AfBoardRunRow } from "../src/af/projection-types";
import type { AfCall, AfResult } from "../src/af/routes-table";
import { DEFAULT_AFDESK_FLAGS, resolveAfdeskFlags } from "../src/afdesk-flags";
import { FeatureDisabledError, ServiceError } from "../src/services/errors";

function makeRunRow(overrides: Partial<AfBoardRunRow> = {}): AfBoardRunRow {
  return {
    run: "run-001",
    desired: "live",
    intent_pending: false,
    origin: "card:CARD-1",
    request_id: "11111111-1111-4111-8111-111111111111",
    attempt: { task: "implement", n: 1 },
    waiting_on: "human",
    scope: { frozen: false, leaves: [] },
    cleanup: { pending: [], recovery: [] },
    lock: { held: false },
    card_state: "IN_PROGRESS",
    actions: [],
    ...overrides,
  };
}

function makeBoard(runs: AfBoardRunRow[]): AfBoardProjectBoard {
  return {
    schema: "af-board/1",
    runs,
    cards: [],
  };
}

function okResult(stdout = ""): AfResult {
  return { code: 0, stdout, stderr: "", timedOut: false };
}

function makeEnabledBridge(
  invoker: (call: AfCall) => Promise<AfResult>,
  overrides: {
    now?: () => number;
    tokenTtlMs?: number;
    flags?: ReturnType<typeof resolveAfdeskFlags>;
  } = {},
): AfControlBridge {
  return new AfControlBridge({
    invoker,
    resolveProjectCwd: (projectId) => `/tmp/projects/${projectId}`,
    getHostId: async () => "host-alpha",
    flags: overrides.flags ?? resolveAfdeskFlags({ remoteAccess: true }),
    now: overrides.now,
    tokenTtlMs: overrides.tokenTtlMs,
  });
}

describe("P3-1 AfControlBridge security & single-core boundaries (B1, B2)", () => {
  it("fails closed when remoteAccess flag is disabled by default", async () => {
    const calls: AfCall[] = [];
    const bridge = new AfControlBridge({
      invoker: async (call) => {
        calls.push(call);
        return okResult(JSON.stringify(makeBoard([])));
      },
      resolveProjectCwd: () => "/tmp/proj",
      getHostId: async () => "host-alpha",
      flags: DEFAULT_AFDESK_FLAGS,
    });

    await expect(bridge.execute({ op: "status", project: "demo" })).rejects.toBeInstanceOf(
      FeatureDisabledError,
    );
    expect(calls).toHaveLength(0);
  });

  it("rejects unmapped ops, raw argv injection, unknown keys, and flag-prefixed tasks before invoking af (B1)", async () => {
    const calls: AfCall[] = [];
    const bridge = makeEnabledBridge(async (call) => {
      calls.push(call);
      return okResult("{}");
    });

    const invalidPayloads: unknown[] = [
      { op: "exec", project: "demo", argv: ["status"] },
      { op: "raw", project: "demo", command: "af gc --run r1" },
      { op: "ledger-write", project: "demo", path: ".agent-flow/ledger.jsonl" },
      { op: "hold-global", mode: "cancel" },
      { op: "merge", project: "demo", run: "r1", expect: "abc" },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "--dangerously-skip-permissions",
      },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Fix bug",
        rawArgs: ["--yolo"],
      },
      {
        op: "act",
        project: "demo",
        action_id: "aaaaaaaaaaaaaaaaaaaaaaaa",
        argv: ["approve", "--run", "run-001"],
      },
      {
        op: "act",
        project: "demo",
        action_id: "--flag-token",
      },
      {
        op: "abort",
        project: "demo",
        run: "run-001",
        force: true,
      },
    ];

    for (const payload of invalidPayloads) {
      await expect(bridge.execute(payload)).rejects.toMatchObject({
        status: 400,
        code: "invalid_bridge_command",
      });
    }
    expect(calls).toHaveLength(0);
  });

  it("maps start and abort strictly through AF_ROUTES without raw flag passthrough", async () => {
    const calls: AfCall[] = [];
    const bridge = makeEnabledBridge(async (call) => {
      calls.push(call);
      return okResult("ok");
    });

    const startRes = await bridge.execute({
      op: "start",
      project: "demo",
      card: "CARD-42",
      request_id: "22222222-2222-4222-8222-222222222222",
      title: "Harden bridge",
      provider: "codex",
      composition: "standard",
      task: "Implement bridge checks",
    });

    expect(startRes.op).toBe("start");
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv).toEqual([
      "start",
      "--request-id",
      "22222222-2222-4222-8222-222222222222",
      "--origin",
      "card:CARD-42",
      "--host",
      "host-alpha",
      "--title",
      "Harden bridge",
      "--provider",
      "codex",
      "--composition",
      "standard",
      "Implement bridge checks",
    ]);
    expect(calls[0]?.kind).toBe("write");

    const abortRunRes = await bridge.execute({
      op: "abort",
      project: "demo",
      run: "run-001",
    });
    expect(abortRunRes.op).toBe("abort");
    expect(calls[1]?.argv).toEqual(["abort", "--run", "run-001"]);

    await bridge.execute({
      op: "abort",
      project: "demo",
      card: "CARD-42",
    });
    expect(calls[2]?.argv).toEqual(["abort", "--origin", "card:CARD-42"]);
  });

  it("mints opaque single-use action_id tokens, executes live actions[].argv verbatim, and rejects replays", async () => {
    const approveArgv = ["approve", "--run", "run-001"];
    const choiceArgv = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/wt-run-001",
      "--run",
      "run-001",
      "--option",
      "1",
      "--if-unanswered",
      "--",
      "ship",
    ];
    const textArgv = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/wt-run-001",
      "--run",
      "run-001",
      "--id",
      "notes",
      "--text-stdin",
    ];

    const currentBoard = makeBoard([
      makeRunRow({
        run: "run-001",
        actions: [
          { op: "approve", label: "Approve gate", argv: approveArgv },
          {
            op: "decide",
            decision: "ship",
            question: "Proceed with release?",
            choices: [{ label: "Proceed", argv: choiceArgv }],
          },
          {
            op: "decide",
            decision: "notes",
            question: "Provide reviewer note",
            choices: [],
            input: "text",
            argv: textArgv,
          },
        ],
      }),
    ]);

    const writeCalls: AfCall[] = [];
    const bridge = makeEnabledBridge(async (call) => {
      if (call.kind === "read" && call.argv[0] === "status") {
        return okResult(JSON.stringify(currentBoard));
      }
      writeCalls.push(call);
      return okResult("applied");
    });

    const status = await bridge.execute({ op: "status", project: "demo" });
    expect(status.op).toBe("status");
    if (status.op !== "status") throw new Error("expected status");
    expect(status.runs).toHaveLength(1);
    const offered = status.runs[0]?.actions ?? [];
    expect(offered).toHaveLength(3);
    for (const item of offered) {
      expect("argv" in item).toBe(false);
    }

    const approveOffer = offered.find((item) => item.op === "approve");
    const choiceOffer = offered.find((item) => item.op === "decide" && !item.requiresText);
    const textOffer = offered.find((item) => item.op === "decide" && item.requiresText);
    if (!approveOffer || !choiceOffer || !textOffer) {
      throw new Error("expected approve, choice, and text offers");
    }

    const [first, second] = await Promise.allSettled([
      bridge.execute({ op: "act", project: "demo", action_id: approveOffer.action_id }),
      bridge.execute({ op: "act", project: "demo", action_id: approveOffer.action_id }),
    ]);

    expect(first.status).toBe("fulfilled");
    expect(second.status).toBe("rejected");
    if (second.status === "rejected") {
      expect(second.reason).toBeInstanceOf(ServiceError);
      expect((second.reason as ServiceError).code).toBe("action_token_used");
    }
    expect(writeCalls).toHaveLength(1);
    expect(writeCalls[0]?.argv).toEqual(approveArgv);

    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: approveOffer.action_id }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_used" });

    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: textOffer.action_id }),
    ).rejects.toMatchObject({ status: 400, code: "missing_action_text" });

    await expect(
      bridge.execute({
        op: "act",
        project: "demo",
        action_id: choiceOffer.action_id,
        text: "unexpected",
      }),
    ).rejects.toMatchObject({ status: 400, code: "unexpected_action_text" });

    const choiceResult = await bridge.execute({
      op: "act",
      project: "demo",
      action_id: choiceOffer.action_id,
    });
    expect(choiceResult.op).toBe("act");
    if (choiceResult.op !== "act") throw new Error("expected act");
    expect(choiceResult.executedArgv).toEqual(choiceArgv);

    const textResult = await bridge.execute({
      op: "act",
      project: "demo",
      action_id: textOffer.action_id,
      text: "Looks good after retry fix",
    });
    expect(textResult.op).toBe("act");
    expect(writeCalls[2]?.argv).toEqual(textArgv);
    expect(writeCalls[2]?.stdin).toBe("Looks good after retry fix");
  });

  it("fails closed when live board action disappears, token expires, or project mismatches", async () => {
    let nowMs = 1_000_000;
    let board = makeBoard([
      makeRunRow({
        run: "run-002",
        actions: [{ op: "approve", label: "Approve", argv: ["approve", "--run", "run-002"] }],
      }),
    ]);
    const writeCalls: AfCall[] = [];
    const bridge = makeEnabledBridge(
      async (call) => {
        if (call.kind === "read") return okResult(JSON.stringify(board));
        writeCalls.push(call);
        return okResult("ok");
      },
      { now: () => nowMs, tokenTtlMs: 1_000 },
    );

    const status1 = await bridge.execute({ op: "status", project: "demo" });
    if (status1.op !== "status") throw new Error("expected status");
    const token1 = status1.runs[0]?.actions[0]?.action_id;
    if (!token1) throw new Error("expected token1");

    await expect(
      bridge.execute({ op: "act", project: "other-proj", action_id: token1 }),
    ).rejects.toMatchObject({ status: 403, code: "action_token_scope_mismatch" });

    board = makeBoard([makeRunRow({ run: "run-002", actions: [] })]);
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token1 }),
    ).rejects.toMatchObject({ status: 409, code: "action_unavailable" });
    expect(writeCalls).toHaveLength(0);

    board = makeBoard([
      makeRunRow({
        run: "run-002",
        actions: [{ op: "approve", label: "Approve", argv: ["approve", "--run", "run-002"] }],
      }),
    ]);
    const status2 = await bridge.execute({ op: "status", project: "demo" });
    if (status2.op !== "status") throw new Error("expected status");
    const token2 = status2.runs[0]?.actions[0]?.action_id;
    if (!token2) throw new Error("expected token2");
    nowMs += 2_000;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token2 }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });

    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: "forged_token_1234567890" }),
    ).rejects.toMatchObject({ status: 404, code: "action_token_invalid" });
    expect(writeCalls).toHaveLength(0);
  });

  it("treats af status --board desired === 'done' as the sole completion authority and ignores bot/LLM self-reports (B2)", async () => {
    const liveBoard = makeBoard([
      makeRunRow({ run: "run-live", desired: "live", card_state: "IN_PROGRESS" }),
      makeRunRow({ run: "run-ready", desired: "done", card_state: "READY_TO_MERGE" }),
      makeRunRow({ run: "run-pr-open", desired: "done", card_state: "PR_OPEN" }),
      makeRunRow({ run: "run-merged", desired: "done", card_state: "MERGED" }),
      makeRunRow({ run: "run-unknown-done-card", desired: "unknown", card_state: "DONE" }),
      makeRunRow({ run: "run-aborted", desired: "aborted", card_state: "ABORTED" }),
    ]);

    const fakeSelfReport = evaluateBoardRunCompletion(liveBoard, "run-live", {
      claimedComplete: true,
      workerDone: true,
      exitCode: 0,
      text: "TASK COMPLETE — all done!",
    });
    expect(fakeSelfReport).toEqual({
      complete: false,
      authority: "af_status_board",
      desired: "live",
      cardState: "IN_PROGRESS",
      ignoredExternalClaim: true,
    });

    const spoofedCardState = evaluateBoardRunCompletion(liveBoard, "run-unknown-done-card", {
      claimedComplete: true,
    });
    expect(spoofedCardState).toEqual({
      complete: false,
      authority: "af_status_board",
      desired: "unknown",
      cardState: "DONE",
      ignoredExternalClaim: true,
    });

    const missingRunReport = evaluateBoardRunCompletion(liveBoard, "run-missing", {
      claimedComplete: true,
      text: "TASK COMPLETE",
    });
    expect(missingRunReport.complete).toBe(false);
    expect(missingRunReport.ignoredExternalClaim).toBe(true);

    const abortedReport = evaluateBoardRunCompletion(liveBoard, "run-aborted", {
      claimedComplete: true,
    });
    expect(abortedReport.complete).toBe(false);
    expect(abortedReport.ignoredExternalClaim).toBe(true);

    expect(isBoardRunComplete(liveBoard.runs[1])).toBe(true);
    expect(isBoardRunComplete(liveBoard.runs[2])).toBe(true);
    expect(isBoardRunComplete(liveBoard.runs[3])).toBe(true);
    expect(isBoardRunComplete(liveBoard.runs[4])).toBe(false);
    expect(evaluateBoardRunCompletion(liveBoard, "run-ready", { claimedComplete: true })).toEqual({
      complete: true,
      authority: "af_status_board",
      desired: "done",
      cardState: "READY_TO_MERGE",
      ignoredExternalClaim: false,
    });

    const bridge = makeEnabledBridge(async () => okResult(JSON.stringify(liveBoard)));
    const status = await bridge.execute({ op: "status", project: "demo" });
    if (status.op !== "status") throw new Error("expected status");
    const completeMap = Object.fromEntries(status.runs.map((r) => [r.run, r.complete]));
    expect(completeMap).toEqual({
      "run-live": false,
      "run-ready": true,
      "run-pr-open": true,
      "run-merged": true,
      "run-unknown-done-card": false,
      "run-aborted": false,
    });
  });

  it("clamps non-finite tokenTtlMs/maxTokens and fails closed on expiry boundary or NaN clock", async () => {
    let nowMs = 5_000;
    const board = makeBoard([
      makeRunRow({
        run: "run-ttl",
        actions: [{ op: "approve", label: "Approve", argv: ["approve", "--run", "run-ttl"] }],
      }),
    ]);
    const writeCalls: AfCall[] = [];
    const bridge = new AfControlBridge({
      invoker: async (call) => {
        if (call.kind === "read") return okResult(JSON.stringify(board));
        writeCalls.push(call);
        return okResult("ok");
      },
      resolveProjectCwd: () => "/tmp/projects/demo",
      getHostId: async () => "host-alpha",
      flags: resolveAfdeskFlags({ remoteAccess: true }),
      tokenTtlMs: Number.NaN,
      maxTokens: Number.POSITIVE_INFINITY,
      now: () => nowMs,
    });

    const status = await bridge.execute({ op: "status", project: "demo" });
    if (status.op !== "status") throw new Error("expected status");
    const offered = status.runs[0]?.actions[0];
    if (!offered) throw new Error("expected offered action");
    expect(Number.isFinite(offered.expiresAt)).toBe(true);
    expect(offered.expiresAt).toBe(5_000 + 5 * 60 * 1000);

    nowMs = offered.expiresAt;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: offered.action_id }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });

    nowMs = 10_000;
    const status2 = await bridge.execute({ op: "status", project: "demo" });
    if (status2.op !== "status") throw new Error("expected status");
    const token2 = status2.runs[0]?.actions[0]?.action_id;
    if (!token2) throw new Error("expected token2");

    nowMs = Number.NaN;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token2 }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });
    expect(writeCalls).toHaveLength(0);
  });

  it("fails closed when af status --board returns malformed JSON or non-zero exit", async () => {
    const badJsonBridge = makeEnabledBridge(async () => okResult("not-json"));
    await expect(badJsonBridge.execute({ op: "status", project: "demo" })).rejects.toMatchObject({
      status: 502,
      code: "invalid_board_json",
    });

    const failingBridge = makeEnabledBridge(async () => ({
      code: 2,
      stdout: "",
      stderr: "af error",
      timedOut: false,
    }));
    await expect(failingBridge.execute({ op: "status", project: "demo" })).rejects.toMatchObject({
      status: 502,
      code: "af_status_failed",
    });

    const timedOutBridge = makeEnabledBridge(async () => ({
      code: 124,
      stdout: "",
      stderr: "",
      timedOut: true,
    }));
    await expect(timedOutBridge.execute({ op: "status", project: "demo" })).rejects.toMatchObject({
      status: 504,
      code: "af_status_timeout",
    });

    const spy = vi.fn(async () => okResult(JSON.stringify(makeBoard([]))));
    const emptyBridge = makeEnabledBridge(spy);
    const emptyRes = await emptyBridge.execute({ op: "status", project: "demo" });
    expect(emptyRes).toEqual({ op: "status", project: "demo", runs: [] });
    expect(spy).toHaveBeenCalledTimes(1);
  });
});
