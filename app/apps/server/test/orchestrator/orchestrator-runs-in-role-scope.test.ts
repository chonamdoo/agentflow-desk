import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AfScope, type Role, SessionOptions } from "@codeden/contracts";
import { wrapCommand, wrapperScript } from "@codeden/providers";
import { SessionHost } from "@codeden/runner";
import { afterEach, describe, expect, it } from "vitest";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { rowToSession, sessionToRow } from "../../src/db/rows";
import { startServer } from "../../src/server";
import { type AfPmHarness, startAfPmHarness, writeLockedFakeAf } from "../pm/pm-test-harness";
import {
  createEmptyAfInvoker,
  RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
  TOKEN,
  waitForAfProjectionReady,
} from "../support/harness";
import { removeTree } from "../support/remove-tree";

function sha256(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

describe("M3 C21 orchestrator-runs-in-role-scope", () => {
  const harnesses: AfPmHarness[] = [];
  const cleanupFns: Array<() => Promise<void>> = [];

  afterEach(async () => {
    while (cleanupFns.length > 0) {
      await cleanupFns.pop()?.();
    }
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
  });

  it("wraps orchestrator in af scope exec --role orchestrator --project global, enforces login-shell PATH, round-trips DB, and keeps orchestrator cwd out of afWorktrees", async () => {
    const h = await startAfPmHarness();
    harnesses.push(h);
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
      h.server.services.orchestration.roles.ensure("orchestrator", null),
    ).rejects.toMatchObject({ code: "login_shell_path_required" });
    markLoginShellPathApplied();

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    const scope = orchestrator.afScope;
    expect(scope).toBeDefined();
    if (!scope) throw new Error("expected orchestrator.afScope");
    expect(scope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath,
    });
    expect(scope.statusFile).toContain(join("scopes", "role-orchestrator-global"));
    expect(scope.run).toBeUndefined();
    expect(scope.task).toBeUndefined();
    expect(scope.attempt).toBeUndefined();
    expect(AfScope.parse(scope)).toMatchObject({ role: "orchestrator", project: "global" });

    const wrapped = wrapCommand(scope, "/usr/bin/codex", ["app-server"], afPath);
    expect(wrapped.command).toBe(afPath);
    expect(wrapped.args.slice(0, 8)).toEqual([
      "scope",
      "exec",
      "--role",
      "orchestrator",
      "--project",
      "global",
      "--status-file",
      scope.statusFile,
    ]);
    expect(wrapped.args).not.toContain("--run");
    expect(wrapped.args).not.toContain("--attempt");

    const script = wrapperScript(scope, "/usr/bin/claude", afPath);
    expect(script).toContain("'--role' 'orchestrator' '--project' 'global'");
    expect(script).not.toContain("--run");
    expect(script).not.toContain("--attempt");

    const row = sessionToRow(orchestrator);
    const restored = rowToSession({
      ...(row as unknown as Parameters<typeof rowToSession>[0]),
      usage: null,
      startMeta: {
        workspaceMode: "repo_root",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
        afScope: scope,
      },
    });
    expect(restored.afScope).toEqual(scope);

    const orchDir = join(h.home, "data", "orchestrator");
    const host = new SessionHost(
      {
        get: () => ({
          id: "fake",
          displayName: "Fake",
          capabilities: { steer: false, reasoningEffort: false, fork: false, readOnly: true },
          openSession: async () => ({
            resumeToken: () => "tok-orch",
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
      sessionId: "orch-host-check",
      providerId: "fake",
      options: SessionOptions.parse({
        sessionId: "orch-host-check",
        role: "orchestrator" as Role,
        cwd: h.repo,
        autonomy: "read_only",
        readOnly: true,
        mcpServers: [],
        afScope: scope,
      }),
    });
    expect(host.isAfSession("orch-host-check")).toBe(true);
    expect(host.isAfWorktree(h.repo)).toBe(false);
    expect(host.isAfWorktree(orchDir)).toBe(false);
    await host.closeAll();
  });

  it("attaches role-orchestrator-global afScope even when zero AF projects are projected", async () => {
    const prevLoginShellApplied = isLoginShellPathApplied();
    const home = mkdtempSync(join(tmpdir(), "codeden-af-orch-empty-"));
    const stateRoot = join(home, "af-state");
    mkdirSync(stateRoot, { recursive: true });
    const { afPath } = writeLockedFakeAf(stateRoot, "#!/bin/sh\nexit 0\n");
    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: afPath, sha256: sha256(afPath), version: "0.0.0" },
        providers: { claude: { path: join(home, "claude"), sha256: "a".repeat(64) } },
      }),
    );

    const server = await startServer({
      port: 0,
      dataDir: join(home, "data"),
      token: TOKEN,
      enableFakeProvider: true,
      waitForRunner: true,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: home,
      realtimeFlushMs: 10,
      runnerRequestTimeoutFloorMs: RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
      afInvoker: createEmptyAfInvoker(stateRoot),
    });
    cleanupFns.push(async () => {
      try {
        await server.close({ stopRunner: true });
      } finally {
        if (!prevLoginShellApplied) resetLoginShellPathApplied();
      }
      await removeTree(home);
    });
    await waitForAfProjectionReady(server);
    expect(server.projectionDb?.getProjects()).toEqual([]);

    resetLoginShellPathApplied();
    await expect(
      server.services.orchestration.roles.ensure("orchestrator", null),
    ).rejects.toMatchObject({ code: "login_shell_path_required" });
    markLoginShellPathApplied();

    const orchestrator = await server.services.orchestration.roles.ensure("orchestrator", null);
    expect(orchestrator.afScope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath,
    });
    expect(orchestrator.afScope?.statusFile).toContain(join("scopes", "role-orchestrator-global"));
  });
});
