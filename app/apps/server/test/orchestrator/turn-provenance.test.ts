import type { UserInput } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { type AfPmHarness, startAfPmHarness } from "../pm/pm-test-harness";
import { waitUntil } from "../support/harness";

describe("M3 C21 turn-provenance", () => {
  const harnesses: AfPmHarness[] = [];

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
  });

  async function setupHarness(): Promise<AfPmHarness> {
    const h = await startAfPmHarness();
    harnesses.push(h);
    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c1";
      return {
        code: 0,
        stdout: `${JSON.stringify({ requested: reqId, origin, card: origin })}\n`,
        stderr: "",
        timedOut: false,
      };
    });
    return h;
  }

  it("blocks PM start_session when orchestrator sends message_pm without a user turn or from a ledger wake, and allows it from a user turn with user_turn_id and turn_no", async () => {
    const h = await setupHarness();
    const { orchestration, sessionRepo, queue } = h.server.services;
    const orchestrator = await orchestration.roles.ensure("orchestrator", null);
    const pm = await orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(
      () =>
        sessionRepo.get(orchestrator.id).status !== "starting" &&
        sessionRepo.get(pm.id).status !== "starting",
    );

    h.calls.length = 0;
    const coldMsg = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.afProjectId, text: "Autonomous request with no user turn" },
      orchestrator.id,
      null,
    );
    expect(coldMsg.isError).toBe(false);
    await waitUntil(() => queue.list(pm.id).length === 0);
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "non_user_turn",
      provenance: "ledger",
      userTurnId: null,
      turnNo: 0,
    });
    const coldStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Should refuse cold orchestrator message",
        purpose: "Cold guard",
        card: "c-cold",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(coldStart.text).status).toBe("needs_human");
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(false);

    await orchestration.wakeRole("orchestrator", null, {
      kind: "card_transition",
      provenance: "ledger",
      origin: "card:c-prev",
      cardState: "DONE",
      text: "Card c-prev transitioned to DONE",
    });
    await waitUntil(
      () =>
        queue.list(orchestrator.id).length === 0 &&
        orchestration.wakeRecorder.getTurn(orchestrator.id)?.provenance === "ledger",
    );

    const ledgerMsg = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.projectId, text: "Start follow-up after card DONE" },
      orchestrator.id,
      null,
    );
    expect(ledgerMsg.isError).toBe(false);
    await waitUntil(() => queue.list(pm.id).length === 0);
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "non_user_turn",
      provenance: "ledger",
      userTurnId: null,
      turnNo: 0,
    });
    const ledgerStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Should refuse ledger-triggered orchestrator message",
        purpose: "Ledger guard",
        card: "c-ledger",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(ledgerStart.text).status).toBe("needs_human");
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(false);

    const relayedInputs: UserInput[] = [];
    const origSendRole = h.server.services.sessions.sendRoleInput.bind(h.server.services.sessions);
    h.server.services.sessions.sendRoleInput = (id, req, from) => {
      if (id === pm.id) relayedInputs.push(req.input);
      return origSendRole(id, req, from);
    };

    await orchestration.wakeRole("orchestrator", null, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Please ship feature X in repo 1", attachments: [] },
      userTurnId: "user-turn-42",
      turnNo: 1,
    });
    await waitUntil(
      () =>
        queue.list(orchestrator.id).length === 0 &&
        orchestration.wakeRecorder.getTurn(orchestrator.id)?.userTurnId === "user-turn-42",
    );

    const userMsg = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.afProjectId, text: "Please ship feature X in repo 1" },
      orchestrator.id,
      null,
    );
    expect(userMsg.isError).toBe(false);
    await waitUntil(
      () =>
        queue.list(pm.id).length === 0 &&
        orchestration.canPmStartCard(pm.id).userTurnId === "user-turn-42",
    );
    expect(relayedInputs).toHaveLength(1);
    expect(relayedInputs[0]).toMatchObject({
      from: "orchestrator",
      relayedForUser: true,
      user_turn_id: "user-turn-42",
      turn_no: 2,
    });
    expect(relayedInputs[0]?.text).toContain("Please ship feature X in repo 1");
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: true,
      provenance: "user",
      userTurnId: "user-turn-42",
      turnNo: 2,
    });

    const allowedStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Ship feature X",
        purpose: "Feature X",
        card: "c-user-ok",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(allowedStart.text).status).toBe("requested");
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(true);
  }, 30_000);
});
