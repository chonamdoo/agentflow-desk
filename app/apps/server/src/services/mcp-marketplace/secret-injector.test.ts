import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { findCuratedCatalogEntry } from "./curated-catalog";
import {
  assertNoPlaintextSecretsInSpec,
  buildSafeNativeMcpSpec,
  resolveEphemeralSpecWithSecrets,
  resolveSessionMcpServerConfigs,
  resolveSpecWithoutSecrets,
  withSecretInjectorFaultsForTest,
} from "./secret-injector";
import { McpVaultStore } from "./vault-store";

describe("MCP marketplace secret injector", () => {
  const dirs: string[] = [];
  const makeVault = () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-mcp-inject-"));
    dirs.push(dir);
    return new McpVaultStore({ homeDir: dir, hostId: "host-test" });
  };

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("resolves specs without secrets for DB storage and native ${ENV_VAR} placeholders", async () => {
    const slack = findCuratedCatalogEntry("slack");
    const fsEntry = findCuratedCatalogEntry("filesystem");
    if (!slack || !fsEntry) throw new Error("missing curated entries");

    const fsSpec = resolveSpecWithoutSecrets(fsEntry, { ALLOWED_DIR: "/tmp/workspace" });
    expect(fsSpec).toEqual({
      type: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "/tmp/workspace"],
    });

    const slackSpec = resolveSpecWithoutSecrets(slack, {});
    const nativeSpec = buildSafeNativeMcpSpec(slack, slackSpec, ["xoxb-synth-secret-9999"]);
    expect(nativeSpec).toEqual({
      type: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-slack@2025.4.25"],
      env: {
        SLACK_BOT_TOKEN: "${SLACK_BOT_TOKEN}",
        SLACK_TEAM_ID: "${SLACK_TEAM_ID}",
      },
    });
    expect(JSON.stringify(nativeSpec)).not.toContain("xoxb-synth-secret-9999");
  });

  it("disable-to-fail: native plaintext guard rejects known Vault secrets and fails when disabled", async () => {
    const leakedSpec = {
      type: "http" as const,
      url: "https://api.githubcopilot.com/mcp/",
      headers: { Authorization: "Bearer ghp_syntheticTestTokenValue12345" },
    };
    expect(() =>
      assertNoPlaintextSecretsInSpec(leakedSpec, ["ghp_syntheticTestTokenValue12345"]),
    ).toThrow(/Use Vault/);

    await withSecretInjectorFaultsForTest({ disableNativePlaintextGuard: true }, async () => {
      expect(() =>
        assertNoPlaintextSecretsInSpec(leakedSpec, ["ghp_syntheticTestTokenValue12345"]),
      ).not.toThrow();
    });
  });

  it("injects ephemeral Vault secrets per provider without leaking into specWithoutSecrets", async () => {
    const vault = makeVault();
    const github = findCuratedCatalogEntry("github");
    const slack = findCuratedCatalogEntry("slack");
    if (!github || !slack) throw new Error("missing curated entries");

    const ghRef = await vault.setSecret(
      "github",
      "GITHUB_PERSONAL_ACCESS_TOKEN",
      "ghp_synthSecret9876543210",
    );
    const slackBotRef = await vault.setSecret(
      "slack",
      "SLACK_BOT_TOKEN",
      "xoxb-synth-token-123456",
    );
    const slackTeamRef = await vault.setSecret("slack", "SLACK_TEAM_ID", "T01234567");

    const ghEphemeral = await resolveEphemeralSpecWithSecrets({
      specWithoutSecrets: resolveSpecWithoutSecrets(github),
      vaultRefs: { GITHUB_PERSONAL_ACCESS_TOKEN: ghRef },
      requiredSecrets: github.requiredSecrets,
      vault,
    });
    expect(ghEphemeral.spec).toEqual({
      type: "http",
      url: "https://api.githubcopilot.com/mcp/",
      headers: { Authorization: "Bearer ghp_synthSecret9876543210" },
    });

    const claudeConfigs = await resolveSessionMcpServerConfigs({
      provider: "claude",
      vault,
      skipEndpointDnsCheck: true,
      records: [
        {
          installId: "github",
          name: "github",
          enabled: true,
          specWithoutSecrets: resolveSpecWithoutSecrets(github),
          vaultRefs: { GITHUB_PERSONAL_ACCESS_TOKEN: ghRef },
          requiredSecrets: github.requiredSecrets,
          targetProviders: ["claude", "agy"],
        },
        {
          installId: "slack",
          name: "slack",
          enabled: true,
          specWithoutSecrets: resolveSpecWithoutSecrets(slack),
          vaultRefs: { SLACK_BOT_TOKEN: slackBotRef, SLACK_TEAM_ID: slackTeamRef },
          requiredSecrets: slack.requiredSecrets,
          targetProviders: ["codex"],
        },
      ],
    });
    expect(claudeConfigs).toHaveLength(1);
    expect(claudeConfigs[0]).toMatchObject({
      transport: "http",
      name: "github",
      url: "https://api.githubcopilot.com/mcp/",
      headers: { Authorization: "Bearer ghp_synthSecret9876543210" },
    });

    const agyConfigs = await resolveSessionMcpServerConfigs({
      provider: "agy",
      vault,
      skipEndpointDnsCheck: true,
      records: [
        {
          installId: "github",
          name: "github",
          enabled: true,
          specWithoutSecrets: resolveSpecWithoutSecrets(github),
          vaultRefs: { GITHUB_PERSONAL_ACCESS_TOKEN: ghRef },
          requiredSecrets: github.requiredSecrets,
          targetProviders: ["claude", "agy"],
        },
      ],
    });
    expect(agyConfigs).toHaveLength(1);
  });
});
