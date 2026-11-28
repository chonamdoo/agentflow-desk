import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type AfPostSettleFailure, startAfPmCard } from "../../src/af/pm-af";
import { startSession } from "../../src/mcp/tools/pm/sessions";
import { rolePrompt } from "../../src/services/orchestration/prompts";
import { type AfPmHarness, startAfPmHarness } from "../pm/pm-test-harness";
import { waitUntil } from "../support/harness";

describe("PM af coding-only gate, post-settle failure capture, and prompts", () => {
  const harnesses: AfPmHarness[] = [];
  const tempDirs: string[] = [];

  afterEach(async () => {
    vi.restoreAllMocks();
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
    while (tempDirs.length > 0) {
      rmSync(tempDirs.pop()!, { recursive: true, force: true });
    }
  });

  async function setupAfPmUserTurn() {
    const h = await startAfPmHarness();
    harnesses.push(h);
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");
    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Investigate or code based on workKind", attachments: [] },
    });
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).ok);
    return { h, pm };
  }

  it("skips af workflow and local session creation when workKind is 'research' on an af project", async () => {
    const { h, pm } = await setupAfPmUserTurn();
    h.calls.length = 0;

    const beforeSessions = h.server.services.sessionRepo.list({
      projectId: h.projectId,
      role: "agent",
    });

    const res = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Check feasibility of caching layout probes",
        purpose: "Feasibility research",
        workKey: "request:layout-feasibility",
        workKind: "research",
      },
      pm.id,
    );

    expect(res.isError).toBe(false);
    expect(JSON.parse(res.text)).toEqual({
      status: "skipped_non_coding",
      workKind: "research",
      reason: "af_coding_only",
      message:
        "Non-coding research/investigation does not start an af coding workflow; inspect read-only directly or delegate via list_bots / dispatch_bot.",
    });
    expect(h.calls).toHaveLength(0);
    const afterSessions = h.server.services.sessionRepo.list({
      projectId: h.projectId,
      role: "agent",
    });
    expect(afterSessions).toHaveLength(beforeSessions.length);
  });

  it("routes workKind 'coding' (and default omitted workKind) to af start on an af project", async () => {
    const { h, pm } = await setupAfPmUserTurn();
    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-coding";
      const line = JSON.stringify({ requested: reqId, origin, card: "c-coding" });
      call.onLine?.(line);
      return { code: 0, stdout: `${line}\n`, stderr: "", timedOut: false };
    });

    const res = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Implement feature X",
        purpose: "Implement feature X",
        card: "c-coding",
        workKind: "coding",
        provider: "claude",
      },
      pm.id,
    );

    expect(res.isError).toBe(false);
    expect(JSON.parse(res.text)).toMatchObject({
      status: "requested",
      card: "c-coding",
    });
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(true);
  });

  it("accepts optional workKind on non-af projects normally", async () => {
    const repoDir = mkdtempSync(join(tmpdir(), "non-af-proj-"));
    tempDirs.push(repoDir);
    const startMock = vi.fn(async () => ({ status: "started" as const, sessionId: "sess-non-af" }));
    const result = await startSession.handler(
      {
        prompt: "Investigate module boundaries",
        purpose: "Research boundaries",
        workKind: "research",
        provider: "claude",
      },
      {
        role: "pm",
        projectId: "proj-non-af",
        sessionId: "pm-non-af",
        caller: "mcp",
        signal: new AbortController().signal,
        services: {
          projects: {
            get: () => ({
              id: "proj-non-af",
              name: "Non-AF",
              path: repoDir,
              kind: "local",
              defaultProvider: "claude",
              autonomy: "auto",
              archivedAt: null,
              createdAt: "2026-01-01T00:00:00.000Z",
              updatedAt: "2026-01-01T00:00:00.000Z",
            }),
          },
          projectionDb: { isInitialized: () => false },
          sessions: { start: startMock },
          settings: { get: () => ({ providers: { disabled: [] } }) },
          factory: { providerChoices: async () => [] },
          runner: { providers: () => [{ id: "claude", name: "Claude", capabilities: {} }] },
        } as unknown as Parameters<typeof startSession.handler>[1]["services"],
      },
    );

    expect(result).toEqual({ status: "started", sessionId: "sess-non-af" });
    expect(startMock).toHaveBeenCalledOnce();
  });

  it("captures post-settlement non-zero exit stderr and refusal diagnostics instead of swallowing them", async () => {
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const captured: AfPostSettleFailure[] = [];

    let releaseExit: ((value: { code: number; stdout: string; stderr: string; timedOut: boolean }) => void) | null =
      null;

    const res = await startAfPmCard({
      projectionDb: {
        isInitialized: () => false,
      } as unknown as Parameters<typeof startAfPmCard>[0]["projectionDb"],
      afInvoker: (call) => {
        const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
        const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-post-fail";
        call.onLine?.(JSON.stringify({ requested: reqId, origin, card: "c-post-fail" }));
        return new Promise((resolve) => {
          releaseExit = resolve;
        });
      },
      afHostId: async () => "host-1",
      homeDir: "/tmp/pm-af-home",
      canPmStartCard: () => ({
        ok: true,
        provenance: "user" as const,
        userTurnId: "u-1",
        turnNo: 1,
      }),
      afProject: { id: "af-proj-1", path: "/tmp/af-repo", kit: null },
      project: {
        id: "af-proj-1",
        name: "AF Repo",
        path: "/tmp/af-repo",
        defaultProvider: "claude",
        autonomy: "ask",
        archivedAt: null,
        createdAt: "2026-01-01T00:00:00.000Z",
        updatedAt: "2026-01-01T00:00:00.000Z",
      } as unknown as Parameters<typeof startAfPmCard>[0]["project"],
      sessionId: "pm-sess-1",
      onPostSettleFailure: (failure) => {
        captured.push(failure);
      },
      input: {
        prompt: "Implement feature",
        purpose: "Implement feature",
        card: "c-post-fail",
        provider: "claude",
      },
    });

    expect(res).toMatchObject({ status: "requested", card: "c-post-fail" });
    expect(releaseExit).not.toBeNull();

    releaseExit!({
      code: 2,
      stdout: JSON.stringify({
        refused: "composition_invalid",
        errors: [{ code: "V14", path: "nodes.review", message: "rounds_max exceeded" }],
      }),
      stderr: "af: composition_invalid: Bearer secret-tok-12345 rounds_max exceeded\n",
      timedOut: false,
    });

    await waitUntil(() => captured.length === 1);

    expect(captured[0]).toMatchObject({
      projectId: "af-proj-1",
      origin: "card:c-post-fail",
      code: 2,
      timedOut: false,
      reason: "composition_invalid",
      diagnostic: {
        code: "composition_invalid",
        exitCode: 2,
      },
    });
    expect(captured[0]?.message).toContain("composition_invalid");
    expect(captured[0]?.message).not.toContain("secret-tok-12345");
    expect(errSpy).toHaveBeenCalledTimes(1);
    expect(errSpy.mock.calls[0]?.[0]).toContain("composition_invalid");
    expect(errSpy.mock.calls[0]?.[0]).not.toContain("secret-tok-12345");
  });

  it("captures post-settlement rejection instead of swallowing it", async () => {
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const captured: AfPostSettleFailure[] = [];
    let rejectInvoke: ((err: Error) => void) | null = null;

    const res = await startAfPmCard({
      projectionDb: {
        isInitialized: () => false,
      } as unknown as Parameters<typeof startAfPmCard>[0]["projectionDb"],
      afInvoker: (call) => {
        const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
        const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-post-reject";
        call.onLine?.(JSON.stringify({ requested: reqId, origin, card: "c-post-reject" }));
        return new Promise((_resolve, reject) => {
          rejectInvoke = reject;
        });
      },
      afHostId: async () => "host-1",
      homeDir: "/tmp/pm-af-home",
      canPmStartCard: () => ({
        ok: true,
        provenance: "user" as const,
        userTurnId: "u-2",
        turnNo: 1,
      }),
      afProject: { id: "af-proj-1", path: "/tmp/af-repo", kit: null },
      project: {
        id: "af-proj-1",
        name: "AF Repo",
        path: "/tmp/af-repo",
        defaultProvider: "claude",
        autonomy: "ask",
        archivedAt: null,
        createdAt: "2026-01-01T00:00:00.000Z",
        updatedAt: "2026-01-01T00:00:00.000Z",
      } as unknown as Parameters<typeof startAfPmCard>[0]["project"],
      sessionId: "pm-sess-2",
      onPostSettleFailure: (failure) => {
        captured.push(failure);
      },
      input: {
        prompt: "Implement feature",
        purpose: "Implement feature",
        card: "c-post-reject",
        provider: "claude",
      },
    });

    expect(res).toMatchObject({ status: "requested", card: "c-post-reject" });
    rejectInvoke!(new Error("af process killed after cancellation (sk-live-secret999)"));

    await waitUntil(() => captured.length === 1);

    expect(captured[0]).toMatchObject({
      projectId: "af-proj-1",
      origin: "card:c-post-reject",
      code: null,
      timedOut: false,
      reason: "af_invoke_error",
    });
    expect(captured[0]?.message).toContain("[REDACTED]");
    expect(captured[0]?.message).not.toContain("sk-live-secret999");
    expect(errSpy).toHaveBeenCalledTimes(1);
  });

  it("documents dispatch_bot modes and coding-only start_session routing in prompts", () => {
    const orchestrator = rolePrompt("orchestrator");
    expect(orchestrator).toContain("dispatch_bot");
    expect(orchestrator).toContain("question");
    expect(orchestrator).toContain("handoff");
    expect(orchestrator).toContain("notify");

    const pm = rolePrompt("pm");
    expect(pm).toContain("list_bots");
    expect(pm).toContain("dispatch_bot");
    expect(pm).toContain("question");
    expect(pm).toContain("handoff");
    expect(pm).toContain("notify");
    expect(pm).toContain('workKind: "coding"');
    expect(pm).toContain("do not force research into `af` workflows");
  });
});
