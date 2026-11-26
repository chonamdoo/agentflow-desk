import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { HostMode } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  isAllowedBackupDirectoryPrefix,
  isAllowedBackupPath,
} from "../src/bots/backup/backup-path-guards";
import { openDatabase } from "../src/db/client";
import { providerAccounts } from "../src/db/schema";
import { providerAccountRoutes } from "../src/routes/provider-accounts";
import { HostEncryptedVaultSecretStore } from "../src/security/host-vault-store";
import type { AppServices } from "../src/services/container";
import { ProviderAccountService } from "../src/services/providers/account-service";
import { ensureIsolatedProfileDir } from "../src/services/providers/profile-isolation";
import type { RunnerPort } from "../src/services/runner-port";
import { MemorySecretStore } from "../src/services/secrets";
import { removeTree } from "./support/remove-tree";

const temps: string[] = [];

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "codeden-pa2-"));
  temps.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of temps.splice(0)) removeTree(dir);
});

describe("PA-2 multi-account isolation, host vault & backup security guards", () => {
  it("isolates subscription_cli accounts into 0700 dirs without touching host CLI logins & blocks symlinks", async () => {
    const dir = tempDir();
    const fakeUserHome = join(dir, "user-home");
    const realClaudeDir = join(fakeUserHome, ".claude");
    mkdirSync(realClaudeDir, { recursive: true });
    writeFileSync(join(realClaudeDir, ".credentials.json"), '{"token":"DO_NOT_COPY"}');

    const codedenHome = join(dir, "codeden-home");
    mkdirSync(codedenHome, { recursive: true });
    const db = openDatabase(join(dir, "db.sqlite"));
    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "r-1",
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      providers: () => [],
      request: vi.fn(async () => ({
        statuses: [
          {
            providerId: "claude",
            installed: true,
            version: "2.1.300",
            executablePath: "/usr/bin/claude",
            loggedIn: true,
            authMethod: "claude.ai",
            account: "work@example.com",
            loginExpiresAt: null,
            supported: true,
            issues: [],
            checkedAt: "2026-11-27T00:00:00.000Z",
          },
        ],
      })) as unknown as RunnerPort["request"],
    };

    try {
      const svc = new ProviderAccountService({
        db: db.db,
        home: codedenHome,
        secrets: new MemorySecretStore({ allowRemoteForTests: true }),
        runner,
        usage: { rateLimitWindows: () => [] },
        env: { HOME: fakeUserHome, AFDESK_HOST_KIND: "local_mac" },
        platform: "darwin",
      });

      const created = await svc.createAccount({
        providerKind: "claude",
        label: "Claude 회사",
        authMode: "subscription_cli",
      });
      expect(created.account.profileIsolation).toBe("isolated_dir");
      expect(created.account.profileDir).toBe(
        join(codedenHome, "provider-profiles", created.account.id),
      );
      expect(existsSync(created.account.profileDir as string)).toBe(true);
      expect(statSync(created.account.profileDir as string).mode & 0o777).toBe(0o700);
      expect(existsSync(join(created.account.profileDir as string, ".credentials.json"))).toBe(
        false,
      );
      expect(readFileSync(join(realClaudeDir, ".credentials.json"), "utf8")).toBe(
        '{"token":"DO_NOT_COPY"}',
      );

      const symlinkTarget = join(dir, "escape-target");
      mkdirSync(symlinkTarget, { recursive: true });
      const evilLink = join(codedenHome, "provider-profiles", "acct_evil");
      symlinkSync(symlinkTarget, evilLink);
      expect(() => ensureIsolatedProfileDir(codedenHome, "acct_evil")).toThrow(/symlink/i);
    } finally {
      db.close();
    }
  });

  it("encrypts API keys in HostEncryptedVaultSecretStore (0600, O_NOFOLLOW) and redacts from DB/API/logs", async () => {
    const dir = tempDir();
    const codedenHome = join(dir, "codeden-home");
    mkdirSync(codedenHome, { recursive: true });
    const db = openDatabase(join(dir, "db.sqlite"));
    const apiSecret = "sk-ant-api03-very-secret-test-value-987654";

    try {
      const svc = new ProviderAccountService({
        db: db.db,
        home: codedenHome,
        secrets: new MemorySecretStore({ allowRemoteForTests: true }),
        runner: {
          isConnected: () => true,
          runnerId: () => "r-1",
          mcpProxyUrl: () => null,
          waitForConnection: async () => true,
          providers: () => [],
          request: vi.fn(async () => ({ statuses: [] })) as unknown as RunnerPort["request"],
        },
        usage: { rateLimitWindows: () => [] },
        env: { AFDESK_HOST_KIND: "cloud_vm" },
        platform: "linux",
      });

      const created = await svc.createAccount({
        providerKind: "claude",
        label: "Cloud API Key",
        authMode: "api_key",
        apiKey: apiSecret,
      });

      expect(created.account.vaultSecretRef).toBe(
        `vault:provider-account.${created.account.id}.apiKey`,
      );
      expect(JSON.stringify(created)).not.toContain(apiSecret);

      const dbRow = db.db
        .select()
        .from(providerAccounts)
        .all()
        .find((r) => r.id === created.account.id);
      expect(JSON.stringify(dbRow)).not.toContain(apiSecret);

      const encFile = join(codedenHome, "vault", "provider-accounts.enc.json");
      expect(existsSync(encFile)).toBe(true);
      expect(statSync(encFile).mode & 0o777).toBe(0o600);
      expect(readFileSync(encFile, "utf8")).not.toContain(apiSecret);

      const resolved = await svc.resolveAccountEnvForExecution(created.account.id);
      expect(resolved?.secretEnv.ANTHROPIC_API_KEY).toBe(apiSecret);
      expect(await svc.redactText(`failed with ${apiSecret}`)).not.toContain(apiSecret);

      const vault = new HostEncryptedVaultSecretStore({ home: codedenHome });
      expect(await vault.get(`provider-account.${created.account.id}.apiKey`)).toBe(apiSecret);
    } finally {
      db.close();
    }
  });

  it("blocks provider-profiles/ from backups even with includeVault=true and gates boot-hold/quarantine routes", async () => {
    expect(isAllowedBackupPath("provider-profiles/acct_1/.credentials.json", true)).toBe(false);
    expect(isAllowedBackupPath("provider-profiles/acct_1/auth.json", false)).toBe(false);
    expect(isAllowedBackupDirectoryPrefix("provider-profiles", true)).toBe(false);
    expect(isAllowedBackupPath("vault/.host-master.key", true)).toBe(false);

    const dir = tempDir();
    const codedenHome = join(dir, "codeden-home");
    mkdirSync(codedenHome, { recursive: true });
    const db = openDatabase(join(dir, "db.sqlite"));
    let hostMode: HostMode = "boot-hold";

    try {
      const svc = new ProviderAccountService({
        db: db.db,
        home: codedenHome,
        secrets: new MemorySecretStore({ allowRemoteForTests: true }),
        runner: {
          isConnected: () => true,
          runnerId: () => "r-1",
          mcpProxyUrl: () => null,
          waitForConnection: async () => true,
          providers: () => [],
          request: vi.fn(async () => ({ statuses: [] })) as unknown as RunnerPort["request"],
        },
        usage: { rateLimitWindows: () => [] },
        getHostMode: () => hostMode,
      });

      const app = providerAccountRoutes({ providerAccounts: svc } as unknown as AppServices);
      const blockedProbe = await app.request("/default:claude/probe", { method: "POST" });
      expect(blockedProbe.status).toBe(423);

      hostMode = "quarantine";
      const blockedLogin = await app.request("/default:claude/login-command", { method: "POST" });
      expect(blockedLogin.status).toBe(423);

      hostMode = "normal";
      const listRes = await app.request("/");
      expect(listRes.status).toBe(200);
    } finally {
      db.close();
    }
  });
});
