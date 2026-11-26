import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { isAllowedBackupPath } from "../../bots/backup/backup-path-guards";
import { buildMcpVaultRef, McpVaultStore, parseMcpVaultRef } from "./vault-store";

describe("McpVaultStore", () => {
  const dirs: string[] = [];
  const makeHome = () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-mcp-vault-"));
    dirs.push(dir);
    return dir;
  };

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("seals secrets with AES-256-GCM, 0600 permissions, and zero plaintext on disk", async () => {
    const home = makeHome();
    const store = new McpVaultStore({ homeDir: home, hostId: "host-1", ownerId: "owner-1" });
    const synthSecret = "sk-synth-vault-9f8e7d6c5b4a";

    const ref = await store.setSecret("github", "GITHUB_PERSONAL_ACCESS_TOKEN", synthSecret);
    expect(ref).toBe("vault:mcp.github.GITHUB_PERSONAL_ACCESS_TOKEN");
    expect(parseMcpVaultRef(ref)).toEqual({
      installId: "github",
      secretKey: "GITHUB_PERSONAL_ACCESS_TOKEN",
    });

    const vaultFileText = readFileSync(store.vaultFilePath, "utf8");
    expect(vaultFileText).not.toContain(synthSecret);
    expect(await store.getSecret(ref)).toBe(synthSecret);

    const perms = store.verifyFilePermissions();
    expect(perms.vaultMode).toBe(0o600);
    expect(perms.masterMode).toBe(0o600);
    expect(isAllowedBackupPath("vault/mcp-secrets.v1.enc", false)).toBe(false);
  });

  it("binds AAD to hostId and installId so tampered/rebound entries fail decryption", async () => {
    const home = makeHome();
    const store = new McpVaultStore({ homeDir: home, hostId: "host-a", ownerId: "owner-1" });
    const ref = await store.setSecret("slack", "SLACK_BOT_TOKEN", "xoxb-synth-0123456789");
    expect(store.hasSecret(ref)).toBe(true);

    const wrongHost = new McpVaultStore({ homeDir: home, hostId: "host-b", ownerId: "owner-1" });
    await expect(wrongHost.getSecret(ref)).rejects.toThrow(/decrypt/i);

    const removed = store.deleteInstallSecrets("slack");
    expect(removed).toBe(1);
    expect(store.hasSecret(ref)).toBe(false);
    expect(await store.getSecret(buildMcpVaultRef("slack", "SLACK_BOT_TOKEN"))).toBeNull();
  });
});
