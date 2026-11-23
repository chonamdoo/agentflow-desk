import { afterEach, describe, expect, it } from "vitest";
import { type AfPmHarness, startAfPmHarness } from "../pm/pm-test-harness";
import { waitUntil } from "../support/harness";

describe("M3 C21 turn-cap-is-shared", () => {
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

  it("shares the 3-turn cap across orchestrator and PM, refuses PM start_session after 1 orchestrator + 2 PM turns, lifts with AFDESK_B_OFF, and resets on a new user turn", async () => {
    const h = await setupHarness();
    const { orchestration, sessionRepo, queue } = h.server.services;
    const orchestrator = await orchestration.roles.ensure("orchestrator", null);
    const pm = await orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(
      () =>
        sessionRepo.get(orchestrator.id).status !== "starting" &&
        sessionRepo.get(pm.id).status !== "starting",
    );

    await orchestration.wakeRole("orchestrator", null, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Coordinate release work", attachments: [] },
      userTurnId: "shared-turn-1",
      turnNo: 1,
    });
    await waitUntil(
      () =>
        queue.list(orchestrator.id).length === 0 &&
        orchestration.wakeRecorder.getTurn(orchestrator.id)?.turnNo === 1,
    );

    const msg1 = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.projectId, text: "Step 1" },
      orchestrator.id,
      null,
    );
    expect(msg1.isError).toBe(false);
    await waitUntil(
      () => queue.list(pm.id).length === 0 && orchestration.canPmStartCard(pm.id).turnNo === 2,
    );
    const start1 = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Step 1 task",
        purpose: "Step 1",
        card: "c-step-1",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(start1.text).status).toBe("requested");

    const msg2 = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.projectId, text: "Step 2" },
      orchestrator.id,
      null,
    );
    expect(msg2.isError).toBe(false);
    await waitUntil(
      () => queue.list(pm.id).length === 0 && orchestration.canPmStartCard(pm.id).turnNo === 3,
    );
    const start2 = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Step 2 task",
        purpose: "Step 2",
        card: "c-step-2",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(start2.text).status).toBe("requested");

    const msg3 = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.projectId, text: "Step 3 exceeds shared cap" },
      orchestrator.id,
      null,
    );
    expect(msg3.isError).toBe(false);
    await waitUntil(
      () => queue.list(pm.id).length === 0 && orchestration.canPmStartCard(pm.id).turnNo === 4,
    );
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "turn_cap_exceeded",
      provenance: "user",
      userTurnId: "shared-turn-1",
      turnNo: 4,
    });

    const startsBeforeCap = h.calls.filter((c) => c.argv[0] === "start").length;
    const start3Blocked = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Step 3 blocked",
        purpose: "Step 3",
        card: "c-step-3",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(start3Blocked.text)).toMatchObject({
      status: "needs_human",
      reason: "turn_cap_exceeded",
    });
    expect(h.calls.filter((c) => c.argv[0] === "start")).toHaveLength(startsBeforeCap);

    process.env.AFDESK_B_OFF = "1";
    const start3Bypassed = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Step 3 with B off",
        purpose: "Step 3 B off",
        card: "c-step-3-boff",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(start3Bypassed.text).status).toBe("requested");
    delete process.env.AFDESK_B_OFF;

    await orchestration.wakeRole("orchestrator", null, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Fresh user request", attachments: [] },
      userTurnId: "shared-turn-2",
      turnNo: 1,
    });
    await waitUntil(
      () =>
        queue.list(orchestrator.id).length === 0 &&
        orchestration.wakeRecorder.getTurn(orchestrator.id)?.userTurnId === "shared-turn-2",
    );
    const freshMsg = await h.callTool(
      "orchestrator",
      "message_pm",
      { projectId: h.projectId, text: "Fresh request step 1" },
      orchestrator.id,
      null,
    );
    expect(freshMsg.isError).toBe(false);
    await waitUntil(
      () =>
        queue.list(pm.id).length === 0 &&
        orchestration.canPmStartCard(pm.id).userTurnId === "shared-turn-2",
    );
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: true,
      provenance: "user",
      userTurnId: "shared-turn-2",
      turnNo: 2,
    });
  }, 30_000);
});
