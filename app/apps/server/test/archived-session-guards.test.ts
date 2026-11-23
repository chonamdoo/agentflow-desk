import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { type Harness, startHarness } from "./support/harness";

let h: Harness;

beforeAll(async () => {
  h = await startHarness();
});

afterAll(async () => {
  await h?.close();
});

describe("archived session mutation guards", () => {
  it("rejects send on an archived AF session with 409 archived_session", async () => {
    const id = await h.startFakeSession();
    h.server.services.sessionRepo.update(id, (s) => ({
      ...s,
      af_run: "run-archived-1",
      archivedAt: new Date().toISOString(),
    }));

    const res = await h.api("POST", `/sessions/${id}/messages`, {
      input: { text: "do not revive af session" },
    });
    expect(res.status).toBe(409);
    expect(JSON.stringify(res.body)).toContain("archived_session");
  });

  it("rejects steer and respond on archived agent sessions with 409 archived_session", async () => {
    const id = await h.startFakeSession();
    h.server.services.sessionRepo.update(id, (s) => ({
      ...s,
      status: "running",
      archivedAt: new Date().toISOString(),
    }));

    const steerRes = await h.api("POST", `/sessions/${id}/steer`, {
      input: { text: "steer archived agent" },
    });
    expect(steerRes.status).toBe(409);
    expect(JSON.stringify(steerRes.body)).toContain("archived_session");

    const respondRes = await h.api("POST", `/sessions/${id}/respond`, {
      requestId: "req-1",
      response: { kind: "cancel" },
    });
    expect(respondRes.status).toBe(409);
    expect(JSON.stringify(respondRes.body)).toContain("archived_session");
  });

  it("rejects messages, steer, and respond on archived role sessions with 409 role_session_archived", async () => {
    const id = await h.startFakeSession();
    h.server.services.sessionRepo.update(id, (s) => ({
      ...s,
      role: "pm",
      status: "running",
      archivedAt: new Date().toISOString(),
    }));

    const msgRes = await h.api("POST", `/sessions/${id}/messages`, {
      input: { text: "message archived role" },
    });
    expect(msgRes.status).toBe(409);
    expect(JSON.stringify(msgRes.body)).toContain("role_session_archived");

    const steerRes = await h.api("POST", `/sessions/${id}/steer`, {
      input: { text: "steer archived role" },
    });
    expect(steerRes.status).toBe(409);
    expect(JSON.stringify(steerRes.body)).toContain("role_session_archived");

    const respondRes = await h.api("POST", `/sessions/${id}/respond`, {
      requestId: "req-2",
      response: { kind: "cancel" },
    });
    expect(respondRes.status).toBe(409);
    expect(JSON.stringify(respondRes.body)).toContain("role_session_archived");
  });
});
