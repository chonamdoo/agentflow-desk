import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { startServer } from "../src";
import { createAfLegacyRouteGuard } from "../src/af/legacy-guard";
import type { Exec } from "../src/services/exec";
import { removeTree } from "./support/remove-tree";
import { withRoles } from "./support/role-env";

const TOKEN = "b".repeat(64);
const emptyExec: Exec = async (command) => ({
  code: null,
  stdout: "",
  stderr: "",
  notFound: true,
  timedOut: false,
  path: command,
});

describe("disabled providers (#652)", () => {
  it("toggles provider enabled state via PATCH /api/providers/:id and PATCH /api/settings", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-provider-disable-"));
    mkdirSync(join(home, "user"), { recursive: true });
    const server = await startServer({
      port: 0,
      dataDir: join(home, "data"),
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      exec: emptyExec,
      userHome: join(home, "user"),
      afLegacyGuard: createAfLegacyRouteGuard({ registeredWorktrees: () => [] }),
    });
    const call = async (method: string, path: string, body?: unknown) => {
      const res = await fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      return { status: res.status, json: (await res.json()) as Record<string, unknown> };
    };
    try {
      const off = await call("PATCH", "/providers/opencode", { enabled: false });
      expect(off.status).toBe(200);
      expect(off.json).toEqual({ id: "opencode", enabled: false, disabled: ["opencode"] });

      const offAgain = await call("PATCH", "/providers/opencode", { enabled: false });
      expect(offAgain.status).toBe(200);
      expect(offAgain.json).toEqual({ id: "opencode", enabled: false, disabled: ["opencode"] });

      const settings = await call("GET", "/settings");
      expect((settings.json.providers as { disabled: string[] }).disabled).toEqual(["opencode"]);

      const on = await call("PATCH", "/providers/opencode", { enabled: true });
      expect(on.status).toBe(200);
      expect(on.json).toEqual({ id: "opencode", enabled: true, disabled: [] });

      const viaSettings = await call("PATCH", "/settings", {
        providers: { disabled: ["gemini", "gemini", "cursor"] },
      });
      expect(viaSettings.status).toBe(200);
      expect((viaSettings.json.providers as { disabled: string[] }).disabled).toEqual([
        "gemini",
        "cursor",
      ]);

      const invalid = await call("PATCH", "/providers/opencode", { enabled: "no" });
      expect(invalid.status).toBe(400);
    } finally {
      await server.close();
      await removeTree(home);
    }
  });

  it("deduplicates disabled provider ids in Settings schema", () => {
    const parsed = Settings.parse({ providers: { disabled: ["codex", "claude", "codex"] } });
    expect(parsed.providers.disabled).toEqual(["codex", "claude"]);
  });

  it(
    "excludes disabled providers from auto-selection, defaults, and new starts while keeping existing sessions usable",
    withRoles(async ({ sessions, repo, set, settle, projectDefault }) => {
      const existing = await sessions.start({
        projectId: "p1",
        role: "agent",
        provider: "claude",
        purpose: "existing claude session",
        workKey: "task:existing-1",
        startedBy: { kind: "user" },
        workspace: { mode: "repo_root" },
      });
      expect(existing.status).toBe("started");
      if (existing.status !== "started") return;
      settle(existing.sessionId, "idle");

      projectDefault("claude");
      await set({
        providers: {
          agent: { provider: "claude" },
          disabled: ["claude"],
        },
      });

      expect(sessions.configuredProvider("agent", "claude")).toBeNull();

      await expect(
        sessions.start({
          projectId: "p1",
          role: "agent",
          provider: "claude",
          purpose: "blocked claude session",
          workKey: "task:blocked-1",
          startedBy: { kind: "user" },
          workspace: { mode: "repo_root" },
        }),
      ).rejects.toMatchObject({ status: 400, code: "provider_disabled" });

      const autoStarted = await sessions.start({
        projectId: "p1",
        role: "agent",
        purpose: "auto routed session",
        workKey: "task:auto-1",
        startedBy: { kind: "user" },
        workspace: { mode: "repo_root" },
      });
      expect(autoStarted.status).toBe("started");
      if (autoStarted.status === "started") {
        expect(repo.get(autoStarted.sessionId).provider).toBe("codex");
      }

      expect(sessions.detail(existing.sessionId).session.provider).toBe("claude");
      const sent = await sessions.send(existing.sessionId, {
        input: { text: "continue on existing session", attachments: [] },
        whenBusy: "queue",
      });
      expect(sent.status).toBe("sent");

      await set({ providers: { disabled: ["claude", "codex"] } });
      await expect(
        sessions.start({
          projectId: "p1",
          role: "agent",
          purpose: "all disabled",
          workKey: "task:none-1",
          startedBy: { kind: "user" },
          workspace: { mode: "repo_root" },
        }),
      ).rejects.toMatchObject({ status: 400, code: "provider_disabled" });
    }),
  );

  it(
    "moves idle role sessions off a disabled provider and skips disabled providers on limit fallback",
    withRoles(async ({ roles, repo, limits, set, settle, failTurn, providers }) => {
      providers([
        { id: "claude", readOnly: true },
        { id: "codex", readOnly: true },
        { id: "opencode", readOnly: true },
      ]);
      const pm = await roles.ensure("pm", "p1");
      expect(pm.provider).toBe("claude");
      settle(pm.id, "idle");

      await set({ providers: { disabled: ["claude", "codex"] } });
      expect(repo.get(pm.id).archivedAt).not.toBeNull();

      const moved = await roles.ensure("pm", "p1");
      expect(moved.provider).toBe("opencode");
      settle(moved.id, "idle");

      failTurn(moved.id, "turn-limit", {
        code: "rate_limit",
        kind: "usage_limit",
        message: "Limit reached",
      });
      await limits.idle();
      expect(roles.find("pm", "p1")?.provider).toBe("opencode");
    }),
  );
});
