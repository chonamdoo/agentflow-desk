import { afterEach, describe, expect, it } from "vitest";
import { wakeRole } from "../../src/af/wake";
import { WakeProvenanceRecorder } from "../../src/af/wake-provenance";
import { waitUntil } from "../support/harness";
import { type AfPmHarness, startAfPmHarness } from "./pm-test-harness";

describe("M2 C16 wake provenance concurrency, outbox promotion, and baseline transitions", () => {
  const harnesses: AfPmHarness[] = [];

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
  });

  async function setupHarness(): Promise<AfPmHarness> {
    const h = await startAfPmHarness();
    harnesses.push(h);
    return h;
  }

  it("queued user wake during active ledger turn preserves ledger until queued turn actually starts", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const { orchestration, sessionRepo, queue } = h.server.services;
    await waitUntil(() => sessionRepo.get(pm.id).status !== "starting");

    await orchestration.wakeRole("pm", h.projectId, {
      kind: "notice_wake",
      provenance: "ledger",
      input: { text: "Active ledger wake", attachments: [] },
      from: "codeden",
    });
    await waitUntil(() => queue.list(pm.id).length === 0);
    expect(orchestration.canPmStartCard(pm.id).ok).toBe(false);

    sessionRepo.update(pm.id, (s) => ({ ...s, status: "running" }));
    const queuedUser = await orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "User request queued behind ledger turn", attachments: [] },
      whenBusy: "queue",
    });
    expect(queuedUser.status).toBe("queued");

    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "non_user_turn",
      provenance: "ledger",
    });
    const blockedStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Must stay blocked during running ledger turn",
        purpose: "Guard test",
        card: "c-during-ledger",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(blockedStart.text).status).toBe("needs_human");

    expect(queue.list(pm.id)).toHaveLength(1);
    sessionRepo.update(pm.id, (s) => ({ ...s, status: "idle" }));
    await waitUntil(() => queue.list(pm.id).length === 0);

    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: true,
      provenance: "user",
      turnNo: 1,
    });
  });

  it("queued ledger wake during active user turn does not clobber user authority until promoted", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const { orchestration, sessionRepo, queue } = h.server.services;
    await waitUntil(() => sessionRepo.get(pm.id).status !== "starting");

    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-user";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-user-active";
      return {
        code: 0,
        stdout: `${JSON.stringify({ requested: reqId, origin, card: "c-user-active" })}\n`,
        stderr: "",
        timedOut: false,
      };
    });

    await orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Active user turn", attachments: [] },
    });
    await waitUntil(() => orchestration.canPmStartCard(pm.id).ok);
    sessionRepo.update(pm.id, (s) => ({ ...s, status: "running" }));

    const queuedLedger = await orchestration.wakeRole("pm", h.projectId, {
      kind: "card_transition",
      provenance: "ledger",
      origin: "card:c-other",
      cardState: "DONE",
      text: "Card c-other transitioned to DONE",
      whenBusy: "queue",
    });
    expect(queuedLedger.status).toBe("queued");

    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: true,
      provenance: "user",
      turnNo: 1,
    });
    const allowedStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Allowed while user turn still active",
        purpose: "Active user turn start",
        card: "c-user-active",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(allowedStart.text).status).toBe("requested");

    expect(queue.list(pm.id)).toHaveLength(1);
    sessionRepo.update(pm.id, (s) => ({ ...s, status: "idle" }));
    await waitUntil(() => queue.list(pm.id).length === 0);

    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "non_user_turn",
      provenance: "ledger",
    });
  });

  it("rejected sends, failed steers, and deleted outbox items do not corrupt active or subsequent queued provenance", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const { orchestration, sessionRepo, queue } = h.server.services;
    const recorder = new WakeProvenanceRecorder();

    await wakeRole(
      {
        ensureRole: async () => pm,
        sendRoleInput: async () => ({ status: "sent" }),
        recorder,
      },
      "pm",
      h.projectId,
      {
        kind: "user_message",
        provenance: "user",
        input: { text: "Turn 1", attachments: [] },
      },
    );

    await expect(
      wakeRole(
        {
          ensureRole: async () => pm,
          sendRoleInput: async () => {
            throw new Error("turn_running");
          },
          recorder,
        },
        "pm",
        h.projectId,
        {
          kind: "card_transition",
          provenance: "ledger",
          origin: "card:c-reject",
          cardState: "DONE",
          text: "Rejected",
          whenBusy: "reject",
        },
      ),
    ).rejects.toThrow("turn_running");
    expect(recorder.canStartCard(pm.id).ok).toBe(true);

    await expect(
      wakeRole(
        {
          ensureRole: async () => pm,
          sendRoleInput: async () => ({ status: "sent" }),
          steerRoleInput: async () => {
            throw new Error("compacting");
          },
          recorder,
        },
        "pm",
        h.projectId,
        {
          kind: "notice_wake",
          provenance: "ledger",
          input: { text: "Failed steer", attachments: [] },
          whenBusy: "steer",
        },
      ),
    ).rejects.toThrow("compacting");
    expect(recorder.canStartCard(pm.id).ok).toBe(true);

    await orchestration.wakeRole("pm", h.projectId, {
      kind: "notice_wake",
      provenance: "ledger",
      input: { text: "Ledger turn", attachments: [] },
    });
    await waitUntil(
      () => sessionRepo.get(pm.id).status !== "starting" && queue.list(pm.id).length === 0,
    );
    sessionRepo.update(pm.id, (s) => ({ ...s, status: "running" }));
    await orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Queued 1 (will delete)", attachments: [] },
    });
    await orchestration.wakeRole("pm", h.projectId, {
      kind: "card_transition",
      provenance: "ledger",
      origin: "card:c-q2",
      cardState: "DONE",
      text: "Queued 2 (stays ledger)",
    });

    const items = queue.list(pm.id);
    expect(items).toHaveLength(2);
    const firstItem = items[0];
    if (!firstItem) throw new Error("expected queued item");
    queue.delete(pm.id, firstItem.id);

    sessionRepo.update(pm.id, (s) => ({ ...s, status: "idle" }));
    await waitUntil(() => queue.list(pm.id).length === 0);
    expect(orchestration.canPmStartCard(pm.id)).toMatchObject({
      ok: false,
      reason: "non_user_turn",
      provenance: "ledger",
    });
  });

  it("collectSnapshotTransitions seeds baseline without startup wakes and emits only real post-baseline changes", () => {
    const recorder = new WakeProvenanceRecorder();
    const baseline = recorder.collectSnapshotTransitions(
      {
        schema: "af-board/1",
        projects: [
          {
            id: "af_p1",
            path: "/tmp/repo1",
            board: {
              runs: [],
              cards: [
                {
                  key: "old-done",
                  origin: "card:old-done",
                  title: "Old Done",
                  provider: "claude",
                  host: "h1",
                  request_id: "r1",
                  run: "run-1",
                  card_state: "DONE",
                },
                {
                  key: "live-work",
                  origin: "card:live-work",
                  title: "Live Work",
                  provider: "claude",
                  host: "h1",
                  request_id: "r2",
                  run: "run-2",
                  card_state: "WORKING",
                },
              ],
            },
          },
        ],
      },
      () => "proj-1",
    );
    expect(baseline).toHaveLength(0);

    const next = recorder.collectSnapshotTransitions(
      {
        schema: "af-board/1",
        projects: [
          {
            id: "af_p1",
            path: "/tmp/repo1",
            board: {
              runs: [],
              cards: [
                {
                  key: "old-done",
                  origin: "card:old-done",
                  title: "Old Done",
                  provider: "claude",
                  host: "h1",
                  request_id: "r1",
                  run: "run-1",
                  card_state: "DONE",
                },
                {
                  key: "live-work",
                  origin: "card:live-work",
                  title: "Live Work",
                  provider: "claude",
                  host: "h1",
                  request_id: "r2",
                  run: "run-2",
                  card_state: "DONE",
                },
              ],
            },
          },
        ],
      },
      () => "proj-1",
    );
    expect(next).toEqual([
      {
        projectId: "proj-1",
        origin: "card:live-work",
        cardState: "DONE",
        title: "Live Work",
      },
    ]);
  });
});
