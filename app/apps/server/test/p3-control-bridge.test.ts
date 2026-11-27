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

function okResult(stdout = "", stderr = ""): AfResult {
  return { code: 0, stdout, stderr, timedOut: false };
}

function makeStartReceiptLine(call: AfCall, run = "run-started-1"): string {
  const reqIdx = call.argv.indexOf("--request-id");
  const originIdx = call.argv.indexOf("--origin");
  return JSON.stringify({
    requested: call.argv[reqIdx + 1],
    origin: call.argv[originIdx + 1],
    run,
  });
}

function makeEnabledBridge(
  invoker: (call: AfCall) => Promise<AfResult>,
  overrides: {
    now?: () => number;
    tokenTtlMs?: number;
    maxTokens?: number;
    flags?: ReturnType<typeof resolveAfdeskFlags>;
    testMode?: boolean;
    newRequestId?: () => string;
    newCardId?: () => string;
  } = {},
): AfControlBridge {
  return new AfControlBridge({
    invoker,
    resolveProjectCwd: (projectId) => `/tmp/projects/${projectId}`,
    getHostId: async () => "host-alpha",
    flags: overrides.flags ?? resolveAfdeskFlags({ remoteAccess: true }),
    now: overrides.now,
    tokenTtlMs: overrides.tokenTtlMs,
    maxTokens: overrides.maxTokens,
    testMode: overrides.testMode,
    newRequestId: overrides.newRequestId,
    newCardId: overrides.newCardId,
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

  it("rejects unmapped ops, raw argv, unsafe start flags, unknown keys, and long dash-prefixed action_id before invoking af (B1)", async () => {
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
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Bypass approvals",
        noApproval: true,
      },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Allow dirty",
        allowDirty: true,
      },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Reuse wt",
        reuseExistingWorktree: true,
      },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Managed",
        managed: true,
      },
      {
        op: "start",
        project: "demo",
        title: "Task",
        provider: "codex",
        composition: "dev",
        task: "Budget",
        budget: 100,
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
        action_id: "--flag-token-1234567890",
      },
      {
        op: "abort",
        project: "demo",
        run: "run-001",
        force: true,
      },
    ];

    for (const payload of invalidPayloads) {
      await expect(bridge.execute(payload, { human: true })).rejects.toMatchObject({
        status: 400,
        code: "invalid_bridge_command",
      });
    }
    expect(calls).toHaveLength(0);
  });

  it("executes start via on_requested_line with card: origin, rejects client request_id outside testMode, and maps abort strictly", async () => {
    const calls: AfCall[] = [];
    let releaseBackgroundStart: (() => void) | undefined;
    const bridge = makeEnabledBridge(
      async (call) => {
        calls.push(call);
        if (call.argv[0] === "start") {
          const line = makeStartReceiptLine(call, "run-42");
          call.onLine?.(line);
          await new Promise<void>((resolve) => {
            releaseBackgroundStart = resolve;
          });
          return okResult(line, "internal debug stderr");
        }
        return okResult("ok", "internal abort stderr");
      },
      {
        newRequestId: () => "33333333-3333-4333-8333-333333333333",
        newCardId: () => "generated-card-1",
      },
    );

    await expect(
      bridge.execute(
        {
          op: "start",
          project: "demo",
          request_id: "22222222-2222-4222-8222-222222222222",
          title: "Should reject client request_id",
          provider: "codex",
          composition: "standard",
          task: "Implement bridge checks",
        },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 400, code: "client_request_id_forbidden" });
    expect(calls).toHaveLength(0);

    const startRes = await bridge.execute(
      {
        op: "start",
        project: "demo",
        title: "Harden bridge",
        provider: "codex",
        composition: "standard",
        task: "Implement bridge checks",
      },
      { human: true },
    );

    expect(startRes.op).toBe("start");
    if (startRes.op !== "start") throw new Error("expected start");
    expect(startRes.result.stderr).toBe("");
    expect(calls).toHaveLength(1);
    expect(calls[0]?.human).toBe(true);
    expect(calls[0]?.argv).toEqual([
      "start",
      "--request-id",
      "33333333-3333-4333-8333-333333333333",
      "--origin",
      "card:generated-card-1",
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
    releaseBackgroundStart?.();

    const abortRunRes = await bridge.execute(
      {
        op: "abort",
        project: "demo",
        run: "run-001",
      },
      { human: false },
    );
    expect(abortRunRes.op).toBe("abort");
    if (abortRunRes.op !== "abort") throw new Error("expected abort");
    expect(abortRunRes.result.stderr).toBe("");
    expect(calls[1]?.argv).toEqual(["abort", "--run", "run-001"]);
    expect(calls[1]?.human).toBe(false);

    await bridge.execute(
      {
        op: "abort",
        project: "demo",
        card: "CARD-42",
      },
      { human: true },
    );
    expect(calls[2]?.argv).toEqual(["abort", "--origin", "card:CARD-42"]);
    expect(calls[2]?.human).toBe(true);
  });

  it("allows client request_id in testMode and rejects start calls missing a valid receipt without leaking stderr", async () => {
    const testBridge = makeEnabledBridge(
      async (call) => okResult(makeStartReceiptLine(call, "run-99")),
      { testMode: true },
    );
    const okStart = await testBridge.execute(
      {
        op: "start",
        project: "demo",
        card: "CARD-99",
        request_id: "22222222-2222-4222-8222-222222222222",
        title: "Test mode start",
        provider: "codex",
        composition: "standard",
        task: "Run task",
      },
      { human: true },
    );
    expect(okStart.op).toBe("start");
    if (okStart.op !== "start") throw new Error("expected start");
    expect(okStart.executedArgv).toContain("22222222-2222-4222-8222-222222222222");
    expect(okStart.executedArgv).toContain("card:CARD-99");

    const badReceiptBridge = makeEnabledBridge(async () =>
      okResult("no receipt here", "/private/secret/stacktrace"),
    );
    try {
      await badReceiptBridge.execute(
        {
          op: "start",
          project: "demo",
          card: "CARD-99",
          title: "Missing receipt",
          provider: "codex",
          composition: "standard",
          task: "Run task",
        },
        { human: true },
      );
      throw new Error("expected invalid_start_response");
    } catch (error) {
      expect(error).toBeInstanceOf(ServiceError);
      expect((error as ServiceError).status).toBe(502);
      expect((error as ServiceError).code).toBe("invalid_start_response");
      expect((error as ServiceError).message).not.toContain("/private/secret");
    }

    const customArgvs: string[][] = [];
    const customBridge = makeEnabledBridge(
      async (call) => {
        customArgvs.push(call.argv);
        const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "";
        const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "";
        const line = JSON.stringify({ requested: reqId, origin, run: "run-custom-bridge" });
        call.onLine?.(line);
        return okResult(`${line}\n`);
      },
      { testMode: true },
    );
    const customStart = await customBridge.execute(
      {
        op: "start",
        project: "demo",
        card: "CARD-100",
        title: "Custom YAML",
        provider: "codex",
        composition: ".agent-flow/compositions/custom.yaml",
        task: "Run custom graph",
      },
      { human: true },
    );
    expect(customStart.op).toBe("start");
    if (customStart.op !== "start") throw new Error("expected start");
    expect(customArgvs).toHaveLength(1);
    const invokedCompIdx = customArgvs[0]?.indexOf("--composition") ?? -1;
    expect(invokedCompIdx).toBeGreaterThan(-1);
    expect(customArgvs[0]?.[invokedCompIdx + 1]).toBe(".agent-flow/compositions/custom.yaml");
    const compIdx = customStart.executedArgv.indexOf("--composition");
    expect(compIdx).toBeGreaterThan(-1);
    expect(customStart.executedArgv[compIdx + 1]).toBe(".agent-flow/compositions/custom.yaml");

    await expect(
      customBridge.execute(
        {
          op: "start",
          project: "demo",
          card: "CARD-101",
          title: "Traversal",
          provider: "codex",
          composition: "../outside.yaml",
          task: "Must reject traversal",
        },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 400, code: "invalid_bridge_command" });
    expect(customArgvs).toHaveLength(1);

    const bridgeFindings = [
      { code: "V07", path: "edges.review", message: "forward cycle detected" },
    ];
    const invalidCompBridge = makeEnabledBridge(async () => ({
      code: 2,
      stdout: `${JSON.stringify({
        refused: "composition_invalid",
        message: "V07",
        errors: bridgeFindings,
      })}\n`,
      stderr: "af: composition_invalid: /private/secret/bad.yaml failed V07\n",
      timedOut: false,
    }));
    try {
      await invalidCompBridge.execute(
        {
          op: "start",
          project: "demo",
          card: "CARD-102",
          title: "Invalid YAML",
          provider: "codex",
          composition: ".agent-flow/compositions/bad.yaml",
          task: "Run invalid graph",
        },
        { human: true },
      );
      throw new Error("expected composition_invalid");
    } catch (error) {
      expect(error).toBeInstanceOf(ServiceError);
      expect((error as ServiceError).status).toBe(422);
      expect((error as ServiceError).code).toBe("composition_invalid");
      expect((error as ServiceError).message).not.toContain("/private/secret");
      expect((error as ServiceError).diagnostic).toEqual({
        code: "composition_invalid",
        exitCode: 2,
        message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
        errors: bridgeFindings,
      });
    }

    const oldKitBridge = makeEnabledBridge(async () => ({
      code: 78,
      stdout: "",
      stderr: "af: kit_too_old: /private/secret/kit lacks afdesk/5\n",
      timedOut: false,
    }));
    try {
      await oldKitBridge.execute(
        {
          op: "start",
          project: "demo",
          card: "CARD-103",
          title: "Old kit",
          provider: "codex",
          composition: ".agent-flow/compositions/custom.yaml",
          task: "Run on old kit",
        },
        { human: true },
      );
      throw new Error("expected kit_too_old");
    } catch (error) {
      expect(error).toBeInstanceOf(ServiceError);
      expect((error as ServiceError).status).toBe(409);
      expect((error as ServiceError).code).toBe("kit_too_old");
      expect((error as ServiceError).message).not.toContain("/private/secret");
      expect((error as ServiceError).diagnostic).toEqual({
        code: "kit_too_old",
        exitCode: 78,
        message: "Run `af install` for this repository after unfinished runs settle.",
      });
    }
  });

  it("enforces human principal for approval actions and propagates human flag on af invocations", async () => {
    const approveArgv = ["approve", "--run", "run-001"];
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
    const board = makeBoard([
      makeRunRow({
        run: "run-001",
        actions: [
          { op: "approve", label: "Approve gate", argv: approveArgv },
          {
            op: "decide",
            decision: "notes",
            question: "Note",
            choices: [],
            input: "text",
            argv: textArgv,
          },
        ],
      }),
    ]);

    const writeCalls: AfCall[] = [];
    const bridge = makeEnabledBridge(async (call) => {
      if (call.kind === "read") return okResult(JSON.stringify(board));
      writeCalls.push(call);
      return okResult("ok");
    });

    const nonHumanStatus = await bridge.execute({ op: "status", project: "demo" });
    if (nonHumanStatus.op !== "status") throw new Error("expected status");
    expect(nonHumanStatus.runs[0]?.actions.map((a) => a.op)).toEqual(["decide"]);

    const humanStatus = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (humanStatus.op !== "status") throw new Error("expected status");
    const approveOffer = humanStatus.runs[0]?.actions.find((a) => a.op === "approve");
    if (!approveOffer) throw new Error("expected approve offer for human caller");

    await expect(
      bridge.execute(
        { op: "act", project: "demo", action_id: approveOffer.action_id },
        { human: false },
      ),
    ).rejects.toMatchObject({ status: 403, code: "human_principal_required" });
    expect(writeCalls).toHaveLength(0);

    const approved = await bridge.execute(
      { op: "act", project: "demo", action_id: approveOffer.action_id },
      { human: true },
    );
    expect(approved.op).toBe("act");
    expect(writeCalls).toHaveLength(1);
    expect(writeCalls[0]?.human).toBe(true);
    expect(writeCalls[0]?.argv).toEqual(approveArgv);
  });

  it("mints opaque single-use action_id tokens, cancels sibling tokens across status polls, and rejects concurrent/replay execution", async () => {
    const approveArgv = ["approve", "--run", "run-001"];
    const choiceArgv0 = [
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
    const choiceArgv1 = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/wt-run-001",
      "--run",
      "run-001",
      "--option",
      "2",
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
            choices: [
              { label: "Proceed", argv: choiceArgv0 },
              { label: "Hold", argv: choiceArgv1 },
            ],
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

    const status1 = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    const status2 = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (status1.op !== "status" || status2.op !== "status") throw new Error("expected status");

    const offered1 = status1.runs[0]?.actions ?? [];
    const offered2 = status2.runs[0]?.actions ?? [];
    expect(offered1).toHaveLength(4);
    for (const item of offered1) {
      expect("argv" in item).toBe(false);
    }

    const approveOffer1 = offered1.find((item) => item.op === "approve");
    const approveOffer2 = offered2.find((item) => item.op === "approve");
    const choiceProceed = offered1.find((item) => item.choiceLabel === "Proceed");
    const choiceHold = offered1.find((item) => item.choiceLabel === "Hold");
    const textOffer = offered1.find((item) => item.op === "decide" && item.requiresText);
    if (!approveOffer1 || !approveOffer2 || !choiceProceed || !choiceHold || !textOffer) {
      throw new Error("expected offered actions");
    }

    const [first, second] = await Promise.allSettled([
      bridge.execute(
        { op: "act", project: "demo", action_id: approveOffer1.action_id },
        { human: true },
      ),
      bridge.execute(
        { op: "act", project: "demo", action_id: approveOffer2.action_id },
        { human: true },
      ),
    ]);

    expect(first.status).toBe("fulfilled");
    expect(second.status).toBe("rejected");
    if (second.status === "rejected") {
      expect(second.reason).toBeInstanceOf(ServiceError);
      expect((second.reason as ServiceError).code).toBe("action_token_used");
    }
    expect(writeCalls).toHaveLength(1);
    expect(writeCalls[0]?.argv).toEqual(approveArgv);
    expect(writeCalls[0]?.human).toBe(true);

    await expect(
      bridge.execute(
        { op: "act", project: "demo", action_id: approveOffer1.action_id },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 409, code: "action_token_used" });

    await expect(
      bridge.execute(
        { op: "act", project: "demo", action_id: textOffer.action_id },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 400, code: "missing_action_text" });

    await expect(
      bridge.execute(
        {
          op: "act",
          project: "demo",
          action_id: choiceProceed.action_id,
          text: "unexpected",
        },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 400, code: "unexpected_action_text" });

    const choiceResult = await bridge.execute(
      {
        op: "act",
        project: "demo",
        action_id: choiceProceed.action_id,
      },
      { human: true },
    );
    expect(choiceResult.op).toBe("act");
    if (choiceResult.op !== "act") throw new Error("expected act");
    expect(choiceResult.executedArgv).toEqual(choiceArgv0);

    await expect(
      bridge.execute(
        { op: "act", project: "demo", action_id: choiceHold.action_id },
        { human: true },
      ),
    ).rejects.toMatchObject({ status: 409, code: "action_token_used" });

    const textResult = await bridge.execute(
      {
        op: "act",
        project: "demo",
        action_id: textOffer.action_id,
        text: "Looks good after retry fix",
      },
      { human: true },
    );
    expect(textResult.op).toBe("act");
    expect(writeCalls[2]?.argv).toEqual(textArgv);
    expect(writeCalls[2]?.stdin).toBe("Looks good after retry fix");
  });

  it("prevents status polling on one run from evicting live tokens of another run and fails closed at global capacity", async () => {
    const board = makeBoard([
      makeRunRow({
        run: "run-a",
        actions: [{ op: "approve", label: "Approve A", argv: ["approve", "--run", "run-a"] }],
      }),
      makeRunRow({
        run: "run-b",
        actions: [{ op: "approve", label: "Approve B", argv: ["approve", "--run", "run-b"] }],
      }),
    ]);
    const writeCalls: AfCall[] = [];
    const bridge = makeEnabledBridge(
      async (call) => {
        if (call.kind === "read") return okResult(JSON.stringify(board));
        writeCalls.push(call);
        return okResult("ok");
      },
      { maxTokens: 6 },
    );

    const initial = await bridge.execute(
      { op: "status", project: "demo", run: "run-b" },
      { human: true },
    );
    if (initial.op !== "status") throw new Error("expected status");
    const tokenB = initial.runs[0]?.actions[0]?.action_id;
    if (!tokenB) throw new Error("expected tokenB");

    for (let i = 0; i < 10; i += 1) {
      await bridge.execute({ op: "status", project: "demo", run: "run-a" }, { human: true });
    }

    const resB = await bridge.execute(
      { op: "act", project: "demo", action_id: tokenB },
      { human: true },
    );
    expect(resB.op).toBe("act");
    expect(writeCalls).toHaveLength(1);
    expect(writeCalls[0]?.argv).toEqual(["approve", "--run", "run-b"]);

    const tinyBoard = makeBoard([
      makeRunRow({
        run: "r1",
        actions: [{ op: "approve", label: "A1", argv: ["approve", "--run", "r1"] }],
      }),
      makeRunRow({
        run: "r2",
        actions: [{ op: "approve", label: "A2", argv: ["approve", "--run", "r2"] }],
      }),
    ]);
    const cappedBridge = makeEnabledBridge(async () => okResult(JSON.stringify(tinyBoard)), {
      maxTokens: 1,
    });
    await expect(
      cappedBridge.execute({ op: "status", project: "demo" }, { human: true }),
    ).rejects.toMatchObject({ status: 503, code: "action_token_capacity" });

    const singleRunAfterRollback = await cappedBridge.execute(
      { op: "status", project: "demo", run: "r1" },
      { human: true },
    );
    expect(singleRunAfterRollback.op).toBe("status");
    if (singleRunAfterRollback.op !== "status") throw new Error("expected status");
    expect(singleRunAfterRollback.runs[0]?.actions).toHaveLength(1);
  });

  it("does not mint duplicate tokens for an action while its act call is in flight", async () => {
    const board = makeBoard([
      makeRunRow({
        run: "run-inflight",
        actions: [{ op: "approve", label: "Approve", argv: ["approve", "--run", "run-inflight"] }],
      }),
    ]);
    let releaseAct: (() => void) | undefined;
    const actStarted = new Promise<void>((resolve) => {
      releaseAct = resolve;
    });
    let resumeAct: (() => void) | undefined;
    const bridge = makeEnabledBridge(async (call) => {
      if (call.kind === "read") return okResult(JSON.stringify(board));
      releaseAct?.();
      await new Promise<void>((resolve) => {
        resumeAct = resolve;
      });
      return okResult("ok");
    });

    const initial = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (initial.op !== "status") throw new Error("expected status");
    const token = initial.runs[0]?.actions[0]?.action_id;
    if (!token) throw new Error("expected token");

    const inflightPromise = bridge.execute(
      { op: "act", project: "demo", action_id: token },
      { human: true },
    );
    await actStarted;

    const midStatus = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (midStatus.op !== "status") throw new Error("expected status");
    expect(midStatus.runs[0]?.actions).toHaveLength(0);

    resumeAct?.();
    await inflightPromise;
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

    const status1 = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (status1.op !== "status") throw new Error("expected status");
    const token1 = status1.runs[0]?.actions[0]?.action_id;
    if (!token1) throw new Error("expected token1");

    await expect(
      bridge.execute({ op: "act", project: "other-proj", action_id: token1 }, { human: true }),
    ).rejects.toMatchObject({ status: 403, code: "action_token_scope_mismatch" });

    board = makeBoard([makeRunRow({ run: "run-002", actions: [] })]);
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token1 }, { human: true }),
    ).rejects.toMatchObject({ status: 409, code: "action_unavailable" });
    expect(writeCalls).toHaveLength(0);

    board = makeBoard([
      makeRunRow({
        run: "run-002",
        actions: [{ op: "approve", label: "Approve", argv: ["approve", "--run", "run-002"] }],
      }),
    ]);
    const status2 = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (status2.op !== "status") throw new Error("expected status");
    const token2 = status2.runs[0]?.actions[0]?.action_id;
    if (!token2) throw new Error("expected token2");
    nowMs += 2_000;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token2 }, { human: true }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });

    await expect(
      bridge.execute(
        { op: "act", project: "demo", action_id: "forged_token_1234567890" },
        { human: true },
      ),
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

    const status = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (status.op !== "status") throw new Error("expected status");
    const offered = status.runs[0]?.actions[0];
    if (!offered) throw new Error("expected offered action");
    expect(Number.isFinite(offered.expiresAt)).toBe(true);
    expect(offered.expiresAt).toBe(5_000 + 5 * 60 * 1000);

    nowMs = offered.expiresAt;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: offered.action_id }, { human: true }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });

    nowMs = 10_000;
    const status2 = await bridge.execute({ op: "status", project: "demo" }, { human: true });
    if (status2.op !== "status") throw new Error("expected status");
    const token2 = status2.runs[0]?.actions[0]?.action_id;
    if (!token2) throw new Error("expected token2");

    nowMs = Number.NaN;
    await expect(
      bridge.execute({ op: "act", project: "demo", action_id: token2 }, { human: true }),
    ).rejects.toMatchObject({ status: 409, code: "action_token_expired" });
    expect(writeCalls).toHaveLength(0);
  });

  it("fails closed on malformed board JSON, null board rows, non-zero exit without stderr leakage, and timeout", async () => {
    const badJsonBridge = makeEnabledBridge(async () => okResult("not-json"));
    await expect(badJsonBridge.execute({ op: "status", project: "demo" })).rejects.toMatchObject({
      status: 502,
      code: "invalid_board_json",
    });

    const nullRowBridge = makeEnabledBridge(async () => okResult(JSON.stringify({ runs: [null] })));
    await expect(nullRowBridge.execute({ op: "status", project: "demo" })).rejects.toMatchObject({
      status: 502,
      code: "invalid_board_json",
    });

    const failingBridge = makeEnabledBridge(async () => ({
      code: 2,
      stdout: "",
      stderr: "/Users/secret/path/af failed with token=xyz",
      timedOut: false,
    }));
    try {
      await failingBridge.execute({ op: "status", project: "demo" });
      throw new Error("expected af_status_failed");
    } catch (error) {
      expect(error).toBeInstanceOf(ServiceError);
      expect((error as ServiceError).status).toBe(502);
      expect((error as ServiceError).code).toBe("af_status_failed");
      expect((error as ServiceError).message).not.toContain("/Users/secret");
      expect((error as ServiceError).message).not.toContain("token=xyz");
    }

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
