import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ProviderCapabilities, ProviderInfo, ProviderStatus } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openDatabase } from "../src/db/client";
import { ProviderAccountService } from "../src/services/providers/account-service";
import type { RunnerPort } from "../src/services/runner-port";
import { MemorySecretStore } from "../src/services/secrets";
import { removeTree } from "./support/remove-tree";

const temps: string[] = [];

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "codeden-acct-svc-"));
  temps.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of temps.splice(0)) removeTree(dir);
});

const CAPS: ProviderCapabilities = {
  resume: true,
  steer: false,
  interrupt: true,
  approvals: true,
  userQuestions: false,
  subagents: false,
  rollback: false,
  fork: false,
  images: false,
  planMode: false,
  reasoningEffort: false,
  mcp: true,
  skills: false,
  oneShot: true,
};

function makeProviderInfo(id: string): ProviderInfo {
  return {
    id,
    displayName: id,
    capabilities: CAPS,
    models: [],
  };
}

function makeStatus(overrides: Partial<ProviderStatus> & { providerId: string }): ProviderStatus {
  return {
    installed: true,
    version: "1.0.0",
    executablePath: `/usr/local/bin/${overrides.providerId}`,
    loggedIn: true,
    authMethod: null,
    account: null,
    loginExpiresAt: null,
    supported: true,
    issues: [],
    checkedAt: "2026-11-28T00:00:00.000Z",
    ...overrides,
  };
}

describe("ProviderAccountService auth state classification", () => {
  it("reports uninstalled default providers as not_connected instead of error", async () => {
    const dir = tempDir();
    const home = join(dir, "home");
    mkdirSync(home, { recursive: true });
    const db = openDatabase(join(dir, "db.sqlite"));

    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "r-1",
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      providers: () =>
        ["claude", "codex", "agy", "opencode", "cursor", "grok"].map(makeProviderInfo),
      request: vi.fn(async (cmd) => {
        if (cmd.name !== "provider.detect") return {};
        switch (cmd.providerId) {
          case "claude":
            return {
              statuses: [
                makeStatus({
                  providerId: "claude",
                  loggedIn: true,
                  account: "user@example.com",
                }),
              ],
            };
          case "codex":
            return {
              statuses: [
                makeStatus({
                  providerId: "codex",
                  installed: true,
                  loggedIn: false,
                  issues: [{ code: "not_logged_in", message: "Not logged in" }],
                }),
              ],
            };
          case "opencode":
          case "cursor":
          case "grok":
            return {
              statuses: [
                makeStatus({
                  providerId: cmd.providerId,
                  installed: false,
                  version: null,
                  executablePath: null,
                  loggedIn: null,
                  supported: false,
                  issues: [{ code: "not_installed", message: `${cmd.providerId} not installed` }],
                }),
              ],
            };
          default:
            return {
              statuses: [
                makeStatus({
                  providerId: cmd.providerId ?? "agy",
                  installed: true,
                  loggedIn: null,
                  issues: [{ code: "detect_failed", message: "Probe timeout" }],
                }),
              ],
            };
        }
      }) as unknown as RunnerPort["request"],
    };

    try {
      const svc = new ProviderAccountService({
        db: db.db,
        home,
        secrets: new MemorySecretStore({ allowRemoteForTests: true }),
        runner,
        usage: { rateLimitWindows: () => [] },
      });

      const initial = await svc.listWithStatus();
      const initialById = new Map(initial.accounts.map((a) => [a.account.id, a.status.authState]));
      expect(initialById.get("default:opencode")).toBe("unknown");
      expect(initialById.get("default:claude")).toBe("unknown");

      const custom = await svc.createAccount({
        providerKind: "codex",
        label: "Codex 회사",
        authMode: "subscription_cli",
      });

      const probed = await svc.probeAllEnabledAccounts();
      const probedById = new Map(probed.accounts.map((a) => [a.account.id, a.status.authState]));

      expect(probedById.get("default:claude")).toBe("ready");
      expect(probedById.get("default:codex")).toBe("not_connected");
      expect(probedById.get("default:opencode")).toBe("not_connected");
      expect(probedById.get("default:cursor")).toBe("not_connected");
      expect(probedById.get("default:grok")).toBe("not_connected");
      expect(probedById.get("default:agy")).toBe("error");
      expect(probedById.get(custom.account.id)).toBe("needs_login");
    } finally {
      db.close();
    }
  });

  it("maps uninstalled probe exceptions and missing runner providers cleanly", async () => {
    const dir = tempDir();
    const home = join(dir, "home");
    mkdirSync(home, { recursive: true });
    const db = openDatabase(join(dir, "db.sqlite"));

    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "r-1",
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      providers: () => [makeProviderInfo("claude")],
      request: vi.fn(async (cmd) => {
        if (cmd.name !== "provider.detect") return {};
        if (cmd.providerId === "grok") {
          throw new Error("unknown_provider: grok");
        }
        if (cmd.providerId === "claude") {
          return {
            statuses: [
              makeStatus({
                providerId: "claude",
                loggedIn: true,
                issues: [{ code: "login_expiring", message: "Expiring soon" }],
              }),
            ],
          };
        }
        throw new Error("spawn ECONNREFUSED");
      }) as unknown as RunnerPort["request"],
    };

    try {
      const svc = new ProviderAccountService({
        db: db.db,
        home,
        secrets: new MemorySecretStore({ allowRemoteForTests: true }),
        runner,
        usage: { rateLimitWindows: () => [] },
      });

      const initial = await svc.listWithStatus();
      const initialById = new Map(initial.accounts.map((a) => [a.account.id, a.status.authState]));
      expect(initialById.get("default:claude")).toBe("unknown");
      expect(initialById.get("default:opencode")).toBe("not_connected");

      const grokRes = await svc.probeAccount("default:grok");
      expect(grokRes.status.authState).toBe("not_connected");

      const claudeRes = await svc.probeAccount("default:claude");
      expect(claudeRes.status.authState).toBe("expiring");

      const cursorRes = await svc.probeAccount("default:cursor");
      expect(cursorRes.status.authState).toBe("error");
    } finally {
      db.close();
    }
  });
});
