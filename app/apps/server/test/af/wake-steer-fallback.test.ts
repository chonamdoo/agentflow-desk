import type { Session } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { WakeProvenanceRecorder, wakeRole } from "../../src/af/wake";
import { conflict } from "../../src/services/errors";

const fakeSession = {
  id: "pm-session-1",
  role: "pm",
  projectId: "proj-1",
  status: "running",
} as unknown as Session;

describe("wakeRole steer fallback", () => {
  it("falls back to sendRoleInput with whenBusy=queue when steerRoleInput declines with no_turn or unsupported", async () => {
    const recorder = new WakeProvenanceRecorder();
    const steerRoleInput = vi.fn(async () => {
      throw conflict("No turn is running", "no_turn");
    });
    const sendRoleInput = vi.fn(async () => ({
      status: "queued" as const,
      queuedMessageId: "q-1",
    }));

    const result = await wakeRole(
      {
        ensureRole: async () => fakeSession,
        steerRoleInput,
        sendRoleInput,
        recorder,
      },
      "pm",
      "proj-1",
      {
        kind: "relay",
        from: "orchestrator",
        provenance: "user",
        userTurnId: "ut-1",
        turnNo: 1,
        whenBusy: "steer",
        input: { text: "status update", attachments: [] },
      },
    );

    expect(steerRoleInput).toHaveBeenCalledTimes(1);
    expect(sendRoleInput).toHaveBeenCalledTimes(1);
    expect(sendRoleInput).toHaveBeenCalledWith(
      "pm-session-1",
      expect.objectContaining({
        whenBusy: "queue",
        input: expect.objectContaining({
          text: "status update",
          user_turn_id: "ut-1",
        }),
      }),
      "orchestrator",
    );
    expect(result.status).toBe("queued");
    expect(result.provenance).toBe("user");
    expect(result.userTurnId).toBe("ut-1");
  });

  it("rethrows non-declined errors without calling sendRoleInput", async () => {
    const recorder = new WakeProvenanceRecorder();
    const steerRoleInput = vi.fn(async () => {
      throw conflict("Session is archived", "archived_session");
    });
    const sendRoleInput = vi.fn(async () => ({
      status: "queued" as const,
      queuedMessageId: "q-2",
    }));

    await expect(
      wakeRole(
        {
          ensureRole: async () => fakeSession,
          steerRoleInput,
          sendRoleInput,
          recorder,
        },
        "pm",
        "proj-1",
        {
          kind: "notice_wake",
          provenance: "ledger",
          whenBusy: "steer",
          input: { text: "do not queue archived", attachments: [] },
        },
      ),
    ).rejects.toThrow("Session is archived");
    expect(sendRoleInput).not.toHaveBeenCalled();
  });
});
