import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type ProviderInfo, type Session, Settings, StartSessionRequest } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { HttpListener } from "../src/network/listener";
import { RemoteAccessStore } from "../src/network/store";
import { startServer } from "../src/server";
import type { RunnerPort } from "../src/services/runner-port";
import { SessionLauncher } from "../src/services/sessions/launcher";
import {
  autoAutonomyUnsupported,
  clampAutonomyForProvider,
} from "../src/services/sessions/permissions";
import { applyPendingConfig, updateSession } from "../src/services/sessions/reconfigure";
import { SessionRepo, type StoredStartMeta } from "../src/services/sessions/repo";
import { SessionService, type SessionServiceDeps } from "../src/services/sessions/session-service";
import { cliEntry, packageRoot, writePointer } from "../src/services/updates/app-dir";
import { DesktopUpdateService } from "../src/services/updates/desktop";
import { UpdateService } from "../src/services/updates/service";
import { sampleSession } from "./helpers";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of dirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

const caps: ProviderInfo["capabilities"] = {
  resume: true,
  steer: true,
  interrupt: true,
  approvals: true,
  userQuestions: true,
  subagents: false,
  rollback: false,
  fork: false,
  images: false,
  planMode: true,
  reasoningEffort: true,
  mcp: true,
  skills: false,
};

const info = (id: string): ProviderInfo => ({
  id,
  displayName: id,
  models: [],
  capabilities: caps,
});

function setupSessionDeps(dir: string) {
  const database = openDatabase(join(dir, "codeden.db"));
  const repo = new SessionRepo(database.db, new EventStore(database.db));
  const commands: unknown[] = [];
  const runner: RunnerPort = {
    request: vi.fn(async (cmd: unknown) => {
      commands.push(cmd);
      return {};
    }),
    providers: () => [info("claude"), info("codex"), info("opencode")],
    isConnected: () => true,
  } as unknown as RunnerPort;
  const projectDir = join(dir, "proj");
  mkdirSync(projectDir, { recursive: true });
  let projectAutonomy: Session["autonomy"] | null = null;
  let defaultAutonomy: Session["autonomy"] = "supervised";
  const sessions = new SessionService({
    repo,
    projects: {
      get: () => ({
        id: "p1",
        path: projectDir,
        defaultProvider: null,
        archivedAt: null,
        autonomy: projectAutonomy,
      }),
    },
    runner,
    settings: {
      get: () => ({
        ...Settings.parse({}),
        autonomy: { default: defaultAutonomy },
      }),
    },
    launcher: { launch: vi.fn(async () => {}) },
  } as unknown as SessionServiceDeps);
  return {
    database,
    repo,
    runner,
    commands,
    sessions,
    projectDir,
    setProjectAutonomy: (value: Session["autonomy"] | null) => {
      projectAutonomy = value;
    },
    setDefaultAutonomy: (value: Session["autonomy"]) => {
      defaultAutonomy = value;
    },
  };
}

describe("C14 security hardening", () => {
  it("locks default server binding to 127.0.0.1 even if remote-access.json is enabled", async () => {
    const dir = tempDir("c14-bind-");
    const store = new RemoteAccessStore(join(dir, "remote-access.json"));
    await store.setPassword("alpha-bravo-charlie-delta-echo");
    store.setEnabled(true);

    const server = await startServer({
      port: 0,
      dataDir: dir,
      token: "a".repeat(64),
      secrets: "memory",
      checkSetupOnStart: false,
      waitForRunner: false,
      userHome: dir,
    });
    try {
      expect(new URL(server.url).hostname).toBe("127.0.0.1");
    } finally {
      await server.close();
    }
  });

  it("fails closed when HttpListener attempts non-loopback bind or rebind with remoteAccess disabled", async () => {
    const listener = new HttpListener(createServer());
    await expect(listener.listen(0, "0.0.0.0")).rejects.toThrow(/127\.0\.0\.1|loopback|disabled/i);

    await listener.listen(0, "127.0.0.1");
    try {
      await expect(listener.rebind("0.0.0.0")).rejects.toThrow(/127\.0\.0\.1|loopback|disabled/i);
      expect(listener.host).toBe("127.0.0.1");
    } finally {
      await listener.close();
    }
  });

  it("keeps UpdateService and DesktopUpdateService restart/rollback disabled by default", async () => {
    const dir = tempDir("c14-update-");
    const root = packageRoot(dir, "0.9.0");
    mkdirSync(join(root, "dist", "web"), { recursive: true });
    writeFileSync(join(root, "package.json"), JSON.stringify({ version: "0.9.0" }));
    writeFileSync(cliEntry(dir, "0.9.0"), "");
    writeFileSync(join(root, "dist", "runner.js"), "");
    writeFileSync(join(root, "dist", "web", "index.html"), "");
    writePointer(dir, "0.9.0", "0.7.7");

    const service = new UpdateService({
      home: dir,
      mode: () => "auto",
      registry: "http://127.0.0.1:0/updates",
      host: {
        source: "packaged",
        restart: () => {},
        restartCommand: "codeden",
        launcherVersion: "0.7.7",
      },
    });
    const desktop = new DesktopUpdateService({
      desktop: {
        state: () => ({
          phase: "downloaded",
          current: "0.7.7",
          latest: "0.8.0",
          checkedAt: "2026-11-21T00:00:00.000Z",
          percent: 100,
          error: null,
          unsupported: null,
        }),
        onChange: () => () => {},
        run: async () => {},
      },
      mode: () => "auto",
    });

    expect(service.snapshot()).toMatchObject({
      enabled: false,
      mode: "off",
      state: "idle",
      target: null,
      installed: [],
      rollbackTo: null,
      canRestart: false,
      canRollback: false,
    });
    expect(desktop.snapshot()).toMatchObject({
      enabled: false,
      mode: "off",
      state: "idle",
      target: null,
      latest: null,
      checkedAt: null,
      progress: null,
      canRestart: false,
      canRollback: false,
    });
    expect(() => service.install({ version: "0.8.0" })).toThrow(/disabled/i);
    expect(() => service.rollback()).toThrow(/disabled/i);
    expect(() => service.restartNow()).toThrow(/disabled/i);
    expect(() => desktop.install()).toThrow(/disabled/i);
    expect(() => desktop.rollback()).toThrow(/disabled/i);
    expect(() => desktop.restartNow()).toThrow(/disabled/i);
  });

  it("defaults settings and sessions to supervised and clamps/rejects non-Codex auto escalation", async () => {
    const settings = Settings.parse({});
    expect(settings.autonomy.default).toBe("supervised");

    const dir = tempDir("c14-autonomy-");
    const ctx = setupSessionDeps(dir);
    try {
      const started = await ctx.sessions.start(
        StartSessionRequest.parse({
          projectId: "p1",
          purpose: "Default supervised",
          provider: "claude",
        }),
      );
      if (started.status !== "started") throw new Error(started.status);
      expect(ctx.repo.get(started.sessionId).autonomy).toBe("supervised");

      ctx.setProjectAutonomy("full");
      ctx.setDefaultAutonomy("auto");
      const fallbackClamped = await ctx.sessions.start(
        StartSessionRequest.parse({
          projectId: "p1",
          purpose: "Clamp fallback",
          provider: "claude",
        }),
      );
      if (fallbackClamped.status !== "started") throw new Error(fallbackClamped.status);
      expect(ctx.repo.get(fallbackClamped.sessionId).autonomy).toBe("supervised");

      await expect(
        ctx.sessions.start(
          StartSessionRequest.parse({
            projectId: "p1",
            purpose: "Reject claude auto",
            provider: "claude",
            autonomy: "auto",
          }),
        ),
      ).rejects.toMatchObject({ status: 409, code: "unsupported" });

      await expect(
        ctx.sessions.start(
          StartSessionRequest.parse({
            projectId: "p1",
            purpose: "Reject claude full",
            provider: "claude",
            autonomy: "full",
          }),
        ),
      ).rejects.toMatchObject({ status: 409, code: "unsupported" });

      await expect(
        ctx.sessions.update(started.sessionId, { autonomy: "auto" }),
      ).rejects.toMatchObject({ status: 409, code: "unsupported" });

      await expect(
        updateSession(ctx.repo, ctx.runner, started.sessionId, { autonomy: "full" }),
      ).rejects.toMatchObject({ status: 409, code: "unsupported" });

      const codexAuto = await ctx.sessions.start(
        StartSessionRequest.parse({
          projectId: "p1",
          purpose: "Allow codex auto",
          provider: "codex",
          autonomy: "auto",
        }),
      );
      if (codexAuto.status !== "started") throw new Error(codexAuto.status);
      expect(ctx.repo.get(codexAuto.sessionId).autonomy).toBe("auto");

      const launcher = new SessionLauncher({
        repo: ctx.repo,
        home: dir,
        runner: { ...ctx.runner, mcpProxyUrl: () => null },
        artifacts: { sessionDir: (id: string) => join(dir, "artifacts", id) },
        mcp: { registrationFor: () => ({ url: "http://127.0.0.1:1", token: "t" }) },
        projects: { get: () => undefined },
        settings: { get: () => Settings.parse({}) },
      } as unknown as ConstructorParameters<typeof SessionLauncher>[0]);
      const unsafeClaude: Session = { ...sampleSession, provider: "claude", autonomy: "full" };
      expect(launcher.sessionOptions(unsafeClaude).autonomy).toBe("supervised");
      const safeCodex: Session = { ...sampleSession, provider: "codex", autonomy: "full" };
      expect(launcher.sessionOptions(safeCodex).autonomy).toBe("full");

      ctx.repo.setStartMeta(
        started.sessionId,
        (m) =>
          ({
            ...(m ?? {
              workspaceMode: "worktree",
              workspaceFallback: null,
              forced: null,
              queuedBehind: [],
            }),
            pendingConfig: { autonomy: "full" },
          }) as StoredStartMeta,
      );
      const claudeSession = ctx.repo.get(started.sessionId);
      const warning = await applyPendingConfig(ctx.repo, ctx.runner, claudeSession);
      expect(warning).toBeUndefined();
      expect(ctx.commands.at(-1)).toEqual({
        name: "session.configure",
        sessionId: started.sessionId,
        autonomy: "supervised",
      });

      const savedVitest = process.env.VITEST;
      try {
        delete process.env.VITEST;
        expect(autoAutonomyUnsupported("fake", "full")).toMatch(/Codex/);
        expect(clampAutonomyForProvider("fake", "auto")).toBe("supervised");
      } finally {
        if (savedVitest === undefined) delete process.env.VITEST;
        else process.env.VITEST = savedVitest;
      }
    } finally {
      ctx.database.close();
    }
  });
});
