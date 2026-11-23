import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { AfScope, type Role, SessionOptions } from "@codeden/contracts";
import { wrapCommand, wrapperScript } from "@codeden/providers";
import { SessionHost } from "@codeden/runner";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { afterEach, describe, expect, it } from "vitest";
import { markLoginShellPathApplied, resetLoginShellPathApplied } from "../../src/af/tools";
import { rowToSession, sessionToRow } from "../../src/db/rows";
import { rolePrompt } from "../../src/services/orchestration/prompts";
import {
  type AfPmHarness,
  makeRunRow,
  startAfPmHarness,
  writeLockedFakeAf,
} from "./pm-test-harness";

function sha256(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

describe("M2 C16 PM role scope and lifecycle", () => {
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

  it("pm-has-no-stop-tool: removes stop_session from PM registry, MCP tools/list, and role prompt", async () => {
    const h = await setupHarness();
    const listed = h.server.services.tools.list("pm").map((t) => t.name);
    expect(listed).not.toContain("stop_session");

    const token = h.server.services.mcpTokens.mint({
      role: "pm",
      sessionId: "pm-sess",
      projectId: h.projectId,
    });
    const proxyUrl = h.server.runner?.mcpProxyUrl ?? `${h.server.url}/mcp`;
    const client = new Client({ name: "test", version: "0.0.0" });
    await client.connect(
      new StreamableHTTPClientTransport(new URL(proxyUrl), {
        requestInit: { headers: { Authorization: `Bearer ${token}` } },
      }),
    );
    try {
      const mcpTools = (await client.listTools()).tools.map((t) => t.name);
      expect(mcpTools).not.toContain("stop_session");
    } finally {
      await client.close();
    }

    const called = await h.callTool("pm", "stop_session", { sessionId: "any-session" }, "pm-sess");
    expect(called).toMatchObject({ isError: true, text: "Unknown tool: stop_session" });
    expect(rolePrompt("pm")).not.toContain("stop_session");
  });

  it("pm-cannot-revive: returns 409 on message_session to cancelled worker and needs_human on start_session with same origin", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Check card c-cancelled", attachments: [] },
    });

    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: {
            runs: [
              makeRunRow({
                run: "run-cancelled-1",
                origin: "card:c-cancelled",
                title: "Cancelled card",
                provider: "fake",
                card_state: "ABORTED",
                desired: "aborted",
                worktree: h.repo,
                actions: [],
              }),
            ],
            cards: [
              {
                key: "c-cancelled",
                origin: "card:c-cancelled",
                title: "Cancelled card",
                provider: "fake",
                host: "test-host",
                request_id: "req-cancelled-1",
                run: "run-cancelled-1",
                card_state: "ABORTED",
              },
            ],
            requests: [
              {
                request_id: "req-cancelled-1",
                origin: "card:c-cancelled",
                run: "run-cancelled-1",
                key: "c-cancelled",
                title: "Cancelled card",
                provider: "fake",
                state: "cancelled",
                cleanup: { pending: [], recovery: [] },
              },
            ],
            prs: [],
            roles: [],
          },
        },
      ],
    });

    const workerId = "worker-cancelled-1";
    h.server.services.sessionRepo.create(
      {
        id: workerId,
        projectId: h.projectId,
        role: "agent",
        parentSessionId: null,
        startedBy: { kind: "pm", id: pm.id },
        purpose: "Cancelled card worker",
        workKey: "card:c-cancelled",
        scope: { projectId: h.projectId },
        progress: null,
        title: "Cancelled card",
        provider: "fake",
        model: null,
        effort: null,
        autonomy: "full",
        planMode: false,
        checks: null,
        status: "idle",
        cwd: h.repo,
        worktreePath: h.repo,
        branch: null,
        baseBranch: null,
        issue: null,
        pr: null,
        resumeToken: null,
        runnerId: null,
        automationRunId: null,
        rootThreadId: null,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        endedAt: null,
        af_run: "run-cancelled-1",
      },
      { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
    );

    const apiMsg = await h.api("POST", `/sessions/${workerId}/messages`, {
      input: { text: "Keep going", attachments: [] },
      whenBusy: "queue",
    });
    expect(apiMsg.status).toBe(409);

    const toolMsg = await h.callTool(
      "pm",
      "message_session",
      { sessionId: workerId, text: "Revive please" },
      pm.id,
    );
    expect(toolMsg.isError).toBe(true);
    expect(toolMsg.text).toMatch(/409|cancelled|aborted|not live/i);

    h.calls.length = 0;
    const reviveStart = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Revive cancelled card",
        purpose: "Revive",
        card: "c-cancelled",
        origin: "card:c-cancelled",
        composition: "default",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(reviveStart.text).status).toBe("needs_human");
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(false);
  });

  it("pm-runs-in-role-scope: attaches role AfScope, wraps with af scope exec --role pm --project, omits repo_root from afWorktrees, and round-trips DB", async () => {
    const h = await setupHarness();
    const { afPath } = writeLockedFakeAf(h.stateRoot, "#!/bin/sh\nexit 0\n");
    writeFileSync(
      join(h.stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: afPath, sha256: sha256(afPath), version: "0.0.0" },
        providers: { claude: { path: join(h.home, "claude"), sha256: "a".repeat(64) } },
      }),
    );

    resetLoginShellPathApplied();
    await expect(
      h.server.services.orchestration.roles.ensure("pm", h.projectId),
    ).rejects.toMatchObject({ code: "login_shell_path_required" });
    markLoginShellPathApplied();

    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const pmScope = pm.afScope;
    expect(pmScope).toBeDefined();
    if (!pmScope) throw new Error("expected pm.afScope");
    expect(pmScope).toMatchObject({
      role: "pm",
      project: h.afProjectId,
      afPath,
    });
    expect(pmScope.run).toBeUndefined();
    expect(pmScope.attempt).toBeUndefined();
    expect(AfScope.parse(pmScope)).toMatchObject({ role: "pm", project: h.afProjectId });

    const wrapped = wrapCommand(pmScope, "/usr/bin/codex", ["app-server"], afPath);
    expect(wrapped.command).toBe(afPath);
    expect(wrapped.args.slice(0, 8)).toEqual([
      "scope",
      "exec",
      "--role",
      "pm",
      "--project",
      h.afProjectId,
      "--status-file",
      pmScope.statusFile,
    ]);
    expect(wrapped.args).not.toContain("--run");
    expect(wrapped.args).not.toContain("--attempt");
    const script = wrapperScript(pmScope, "/usr/bin/claude", afPath);
    expect(script).toContain("--role");
    expect(script).toContain("--project");
    expect(script).not.toContain("--run");

    const row = sessionToRow(pm);
    const restored = rowToSession({
      ...(row as unknown as Parameters<typeof rowToSession>[0]),
      usage: null,
      startMeta: {
        workspaceMode: "repo_root",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
        afScope: pmScope,
      },
    });
    expect(restored.afScope).toEqual(pmScope);

    const host = new SessionHost(
      {
        get: () => ({
          id: "fake",
          displayName: "Fake",
          capabilities: { steer: false, reasoningEffort: false, fork: false, readOnly: true },
          openSession: async () => ({
            resumeToken: () => "tok-1",
            send: async () => {},
            steer: async () => {},
            interrupt: async () => {},
            respond: async () => {},
            close: async () => {},
            events: (async function* () {})(),
          }),
        }),
        list: () => [],
      } as never,
      () => {},
    );
    await host.start({
      name: "session.start",
      sessionId: "pm-host-check",
      providerId: "fake",
      options: SessionOptions.parse({
        sessionId: "pm-host-check",
        role: "pm" as Role,
        cwd: h.repo,
        autonomy: "read_only",
        readOnly: true,
        mcpServers: [],
        afScope: pmScope,
      }),
    });
    expect(host.isAfWorktree(h.repo)).toBe(false);
    await host.closeAll();
  });
});
