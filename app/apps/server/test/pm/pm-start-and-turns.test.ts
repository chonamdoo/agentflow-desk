import { afterEach, describe, expect, it } from "vitest";
import { AF_PM_ROUTES } from "../../src/af/routes-table";
import { wakeRole } from "../../src/af/wake";
import { waitUntil } from "../support/harness";
import { type AfPmHarness, startAfPmHarness } from "./pm-test-harness";

describe("M2 C16 PM start_session, turn cap, and wake provenance", () => {
  const harnesses: AfPmHarness[] = [];

  afterEach(async () => {
    delete process.env.AFDESK_B_OFF;
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
  });

  async function setupHarness(): Promise<AfPmHarness> {
    const h = await startAfPmHarness();
    harnesses.push(h);
    return h;
  }

  it("pm-start-returns-immediately: invokes af start with human:false and resolves on requested line", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");
    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Please start card c-fast", attachments: [] },
    });
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).ok);

    const startedCalls: Array<{ human?: boolean; argv: string[] }> = [];
    let workerHoldResolve: (() => void) | undefined;
    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      startedCalls.push({ human: call.human, argv: [...call.argv] });
      const reqIdx = call.argv.indexOf("--request-id");
      const reqId = reqIdx >= 0 ? call.argv[reqIdx + 1] : "req-1";
      const origIdx = call.argv.indexOf("--origin");
      const origin = origIdx >= 0 ? call.argv[origIdx + 1] : "card:c-fast";
      call.onLine?.(JSON.stringify({ requested: reqId, origin, card: "c-fast" }));
      return new Promise((resolve) => {
        workerHoldResolve = () =>
          resolve({
            code: 0,
            stdout: `${JSON.stringify({ requested: reqId, origin, card: "c-fast" })}\n`,
            stderr: "",
            timedOut: false,
          });
      });
    });

    const routeCheck = AF_PM_ROUTES.start.buildCall(
      {
        project: h.afProjectId,
        card: "c-route",
        title: "Route check",
        provider: "claude",
        composition: "default",
        task: "Check route args",
      },
      {
        cwd: h.repo,
        homeDir: h.home,
        getHostId: async () => "test-host",
        resolveStartTarget: () => ({ requestId: "req-route", origin: "card:c-route" }),
        readRunActions: async () => [],
      },
    );
    const resolvedRoute = await routeCheck;
    expect(resolvedRoute.human).toBe(false);
    expect(resolvedRoute.argv).toContain("--origin");
    expect(resolvedRoute.argv).toContain("--host");

    const res = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Implement C16 feature",
        purpose: "Implement C16",
        card: "c-fast",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );

    expect(res.isError).toBe(false);
    const body = JSON.parse(res.text) as { status: string; message: string; card?: string };
    expect(body.message).toContain("요청을 받았다");
    expect(body.card).toBe("c-fast");
    expect(startedCalls).toHaveLength(1);
    expect(startedCalls[0]?.human).toBe(false);
    expect(startedCalls[0]?.argv).toContain("--provider");
    expect(startedCalls[0]?.argv).toContain("--composition");
    workerHoldResolve?.();
  });

  it("pm-start-needs-user-turn: refuses start_session on non-user provenance turn without calling af", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    h.calls.length = 0;

    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "notice_wake",
      provenance: "ledger",
      input: { text: "Background ledger wake", attachments: [] },
      whenBusy: "queue",
      from: "codeden",
    });

    const res = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Unauthorized autonomous start",
        purpose: "Should refuse",
        card: "c-no-user",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );

    const parsed = JSON.parse(res.text) as { status: string };
    expect(parsed.status).toBe("needs_human");
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(false);
  });

  it("pm-turn-cap: allows up to 3 relayed turns from user turn, rejects 4th with needs_human, and lifts when AFDESK_B_OFF=1", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");
    await waitUntil(() => h.server.services.sessionRepo.get(orchestrator.id).status !== "starting");

    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "r";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c";
      return {
        code: 0,
        stdout: `${JSON.stringify({ requested: reqId, origin, card: origin })}\n`,
        stderr: "",
        timedOut: false,
      };
    });

    await h.server.services.orchestration.wakeRole("orchestrator", null, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Orchestrator start user chain", attachments: [] },
      userTurnId: "u-chain-1",
      turnNo: 1,
    });
    await waitUntil(
      () =>
        h.server.services.queue.list(orchestrator.id).length === 0 &&
        h.server.services.orchestration.wakeRecorder.getTurn(orchestrator.id)?.turnNo === 1,
    );
    const t2 = await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "relay",
      provenance: "user",
      input: { text: "Relay turn 2", attachments: [] },
      from: "orchestrator",
      fromSessionId: orchestrator.id,
    });
    expect(t2.turnNo).toBe(2);
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).turnNo === 2);

    const startTurn2 = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Turn 2 start",
        purpose: "Turn 2",
        card: "c-turn-2",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(startTurn2.text).status).toBe("requested");

    await waitUntil(() => h.server.services.queue.list(pm.id).length === 0);
    const t3 = await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "relay",
      provenance: "user",
      input: { text: "Relay turn 3", attachments: [] },
      from: "orchestrator",
      fromSessionId: pm.id,
    });
    expect(t3.turnNo).toBe(3);
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).turnNo === 3);

    const startTurn3 = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Turn 3 start",
        purpose: "Turn 3",
        card: "c-turn-3",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(startTurn3.text).status).toBe("requested");

    await waitUntil(() => h.server.services.queue.list(pm.id).length === 0);
    const t4 = await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "relay",
      provenance: "user",
      input: { text: "Relay turn 4", attachments: [] },
      from: "orchestrator",
      fromSessionId: pm.id,
    });
    expect(t4.turnNo).toBe(4);
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).turnNo === 4);

    const startCountBefore4 = h.calls.filter((c) => c.argv[0] === "start").length;
    const startTurn4 = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Turn 4 blocked",
        purpose: "Turn 4",
        card: "c-turn-4",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(startTurn4.text).status).toBe("needs_human");
    expect(h.calls.filter((c) => c.argv[0] === "start")).toHaveLength(startCountBefore4);

    process.env.AFDESK_B_OFF = "1";
    const startTurn4Unbounded = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Turn 4 allowed under AFDESK_B_OFF",
        purpose: "Turn 4 unbounded",
        card: "c-turn-4-off",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(startTurn4Unbounded.text).status).toBe("requested");
    delete process.env.AFDESK_B_OFF;

    await waitUntil(() => h.server.services.sessionRepo.get(orchestrator.id).status === "idle");
    await h.server.services.orchestration.wakeRole("orchestrator", null, {
      kind: "user_message",
      provenance: "user",
      input: { text: "MessagePm cap test", attachments: [] },
      userTurnId: "u-msgpm-1",
      turnNo: 3,
    });
    await waitUntil(
      () =>
        h.server.services.queue.list(orchestrator.id).length === 0 &&
        h.server.services.orchestration.wakeRecorder.getTurn(orchestrator.id)?.userTurnId ===
          "u-msgpm-1",
    );
    const orchRow = h.server.services.sessionRepo.get(orchestrator.id);
    h.server.services.orchestration.loops.turnStarted(orchRow, "user");
    const msgPmRes = await h.server.services.orchestration.messagePm(
      h.projectId,
      "Over cap via messagePm",
      { caller: "mcp", sessionId: orchestrator.id },
    );
    expect(msgPmRes.status).not.toBe("held");
    await waitUntil(
      () =>
        h.server.services.queue.list(pm.id).length === 0 &&
        h.server.services.orchestration.canPmStartCard(pm.id).userTurnId === "u-msgpm-1",
    );
    const capCheck = h.server.services.orchestration.canPmStartCard(pm.id);
    expect(capCheck.ok).toBe(false);
    expect(capCheck.reason).toBe("turn_cap_exceeded");
    expect(capCheck.userTurnId).toBe("u-msgpm-1");
    expect(capCheck.turnNo).toBe(4);
  });

  it("pm-wake-carries-provenance: deduplicates ledger transition wakes per (project, origin, card_state) and blocks start_session", async () => {
    const h = await setupHarness();
    await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const sentInputs: Array<{ provenance: string; text: string }> = [];

    const first = await wakeRole(
      {
        ensureRole: () => h.server.services.orchestration.roles.ensure("pm", h.projectId),
        sendRoleInput: async (_id, req) => {
          sentInputs.push({ provenance: "ledger", text: req.input.text });
          return { status: "sent" };
        },
        recorder: h.server.services.orchestration.wakeRecorder,
      },
      "pm",
      h.projectId,
      {
        kind: "card_transition",
        provenance: "ledger",
        origin: "card:c-trans",
        cardState: "DONE",
        text: "Card c-trans transitioned to DONE",
      },
    );
    expect(first.status).not.toBe("deduped");

    const duplicate = await wakeRole(
      {
        ensureRole: () => h.server.services.orchestration.roles.ensure("pm", h.projectId),
        sendRoleInput: async (_id, req) => {
          sentInputs.push({ provenance: "ledger", text: req.input.text });
          return { status: "sent" };
        },
        recorder: h.server.services.orchestration.wakeRecorder,
      },
      "pm",
      h.projectId,
      {
        kind: "card_transition",
        provenance: "ledger",
        origin: "card:c-trans",
        cardState: "DONE",
        text: "Card c-trans transitioned to DONE",
      },
    );
    expect(duplicate.status).toBe("deduped");
    expect(sentInputs).toHaveLength(1);

    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: {
            runs: [],
            cards: [
              {
                key: "c-live-trans",
                origin: "card:c-live-trans",
                title: "Live transition card",
                provider: "claude",
                host: "test-host",
                request_id: "req-live",
                run: "run-live",
                card_state: "DONE",
              },
            ],
            requests: [],
            prs: [],
            roles: [],
          },
        },
      ],
    });

    const pm = await waitUntil(() => h.server.services.orchestration.roles.find("pm", h.projectId));
    const startAttempt = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "React to ledger transition",
        purpose: "Retry work",
        card: "c-after-ledger",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(startAttempt.text).status).toBe("needs_human");
  });
});
