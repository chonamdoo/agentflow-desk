import { afterEach, describe, expect, it, vi } from "vitest";
import { type Harness, startHarness, waitUntil } from "../support/harness";

const harnesses: Harness[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
});

describe("M3 C21 message_pm does not spawn PM", () => {
  it("returns no-PM message and never invokes roles.ensure when target PM is absent, stopped, or pending provider retirement", async () => {
    const h = await startHarness();
    harnesses.push(h);

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    expect(h.server.services.orchestration.roles.find("pm", h.projectId)).toBeUndefined();

    const ensureSpy = vi.spyOn(h.server.services.orchestration.roles, "ensure");

    const first = await h.server.services.tools.call(
      "message_pm",
      { projectId: h.projectId, text: "Run checks on this project" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(first.isError).toBe(false);
    expect(first.text).toContain("그 프로젝트의 PM이 없다");
    expect(ensureSpy).not.toHaveBeenCalled();
    expect(h.server.services.orchestration.roles.find("pm", h.projectId)).toBeUndefined();

    ensureSpy.mockRestore();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(async () =>
      (await h.detail(pm.id)).session.status === "idle" ? true : undefined,
    );

    const ensureSpyLive = vi.spyOn(h.server.services.orchestration.roles, "ensure");
    const delivered = await h.server.services.tools.call(
      "message_pm",
      { projectId: h.projectId, text: "Check active PM" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(delivered.isError).toBe(false);
    expect(ensureSpyLive).not.toHaveBeenCalled();
    await waitUntil(async () =>
      (await h.detail(pm.id)).session.status === "idle" ? true : undefined,
    );

    const origProviders = h.server.services.runner.providers.bind(h.server.services.runner);
    const altProvider = pm.provider === "claude" ? "codex" : "claude";
    const baseProviders = origProviders();
    vi.spyOn(h.server.services.runner, "providers").mockImplementation(() => [
      ...baseProviders,
      ...(baseProviders.some((p) => p.id === altProvider)
        ? []
        : [{ ...(baseProviders[0] as (typeof baseProviders)[0]), id: altProvider }]),
    ]);
    h.server.services.settings.update({
      providers: { pm: { provider: altProvider } },
    });
    const pendingMove = await h.server.services.tools.call(
      "message_pm",
      { projectId: h.projectId, text: "Must not replace retiring PM" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(pendingMove.isError).toBe(false);
    expect(pendingMove.text).toContain("그 프로젝트의 PM이 없다");
    expect(ensureSpyLive).not.toHaveBeenCalled();
    expect(h.server.services.sessionRepo.list({ projectId: h.projectId, role: "pm" })).toHaveLength(
      1,
    );

    const stopRes = await h.api("POST", `/sessions/${pm.id}/stop`, {});
    expect(stopRes.status).toBe(200);

    const afterStop = await h.server.services.tools.call(
      "message_pm",
      { projectId: h.projectId, text: "Wake up PM" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(afterStop.isError).toBe(false);
    expect(afterStop.text).toContain("그 프로젝트의 PM이 없다");
    expect(ensureSpyLive).not.toHaveBeenCalled();
    const pmSessions = h.server.services.sessionRepo.list({ projectId: h.projectId, role: "pm" });
    expect(pmSessions).toHaveLength(1);
    expect(pmSessions[0]?.status).toBe("stopped");
  });
});
