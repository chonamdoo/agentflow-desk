import { describe, expect, it } from "vitest";
import {
  BotGuardSchema,
  BotSkillSchema,
  ProviderBindingSchema,
} from "../../../../../packages/contracts/src/bots";
import { decide, type PolicyFaults } from "../policy/policy-engine";
import {
  COMMIT_40,
  EVIL_ENDPOINT,
  LOOPBACK_LMSTUDIO,
  LOOPBACK_OLLAMA,
  MANIFEST_V1,
  MANIFEST_V2,
  makeAction,
  makeSnapshot,
  PAYLOAD_HASH_A,
  SOUL_HASH,
  TREE_HASH_64,
} from "../policy/test-fixtures";
import { BotStore, BotStoreError, DEFAULT_EPHEMERAL_TTL_MS } from "./bot-store";

function createTestStore(
  now = () => 1_700_000_000_000,
  allowedEndpointHosts: string[] = [],
): BotStore {
  const store = new BotStore(":memory:", { now, allowedEndpointHosts });
  store.upsertProviderBinding({
    bindingId: "bind_cli",
    harness: "claude-code",
    model: "claude-sonnet-4-6",
    authMode: "host_cli_login",
    vaultRef: null,
    endpoint: null,
  });
  return store;
}

describe("P4-1 Bot Core invariants, ProviderBinding security, DDL CHECKs & F.0 6-probe alwaysAllow", () => {
  it("H4: enforces ProviderBinding endpoint restrictions, loopback/allowlist, userinfo/query ban, and vaultRef format", () => {
    const store = createTestStore();

    expect(
      store.upsertProviderBinding({
        bindingId: "bind_ollama",
        harness: "ollama",
        model: "qwen3:14b",
        authMode: "none",
        vaultRef: null,
        endpoint: LOOPBACK_OLLAMA,
      }).endpoint,
    ).toBe(LOOPBACK_OLLAMA);

    expect(() =>
      store.upsertProviderBinding({
        bindingId: "bind_cli_bad_ep",
        harness: "claude-code",
        model: "claude-sonnet-4-6",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: LOOPBACK_OLLAMA,
      }),
    ).toThrow();

    expect(() =>
      store.upsertProviderBinding({
        bindingId: "bind_ollama_evil",
        harness: "ollama",
        model: "qwen3",
        authMode: "none",
        vaultRef: null,
        endpoint: EVIL_ENDPOINT,
      }),
    ).toThrow(/loopback or owner-allowlisted/);

    const userInfoUrl = ["https:", "", "user:secret@127.0.0.1:11434"].join("/");
    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "bind_ui",
        harness: "ollama",
        model: "qwen3",
        authMode: "none",
        vaultRef: null,
        endpoint: userInfoUrl,
      }).success,
    ).toBe(false);

    const queryUrl = `${LOOPBACK_LMSTUDIO}?api_key=sk-live-secret`;
    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "bind_q",
        harness: "lmstudio",
        model: "qwen3",
        authMode: "none",
        vaultRef: null,
        endpoint: queryUrl,
      }).success,
    ).toBe(false);

    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "bind_file",
        harness: "acp",
        model: "m",
        authMode: "none",
        vaultRef: null,
        endpoint: ["file:", "", "", "etc", "passwd"].join("/"),
      }).success,
    ).toBe(false);

    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "bind_bad_vault",
        harness: "codex",
        model: "gpt-5",
        authMode: "vault_ref",
        vaultRef: "sk-raw-secret-token",
        endpoint: null,
      }).success,
    ).toBe(false);

    const allowlistedStore = createTestStore(undefined, ["evil.example.com"]);
    expect(
      allowlistedStore.upsertProviderBinding({
        bindingId: "bind_acp_ok",
        harness: "acp",
        model: "custom",
        authMode: "vault_ref",
        vaultRef: "vault:acp-key",
        endpoint: EVIL_ENDPOINT,
      }).endpoint,
    ).toBe(EVIL_ENDPOINT);

    allowlistedStore.close();
    store.close();
  });

  it("enforces single primary error code, exact 7th specialist soft-cap, 12 hard-cap, >=80% and <80% overlap, skill pins & manifest reset", () => {
    let nowMs = 1_700_000_000_000;
    const store = createTestStore(() => nowMs);

    const primary = store.createBot({
      botId: "bot_p1",
      slug: "chief",
      displayName: "Chief",
      kind: "primary",
      role: "Primary",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "cap.a", scopeJson: "{}" },
        { capability: "cap.b", scopeJson: "{}" },
        { capability: "cap.c", scopeJson: "{}" },
        { capability: "cap.d", scopeJson: "{}" },
        { capability: "cap.e", scopeJson: "{}" },
      ],
    });
    expect(primary.bot.kind).toBe("primary");

    let primaryErr: unknown;
    try {
      store.createBot({
        slug: "chief-2",
        displayName: "Chief 2",
        kind: "primary",
        role: "Duplicate",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      });
    } catch (err) {
      primaryErr = err;
    }
    expect(primaryErr).toBeInstanceOf(BotStoreError);
    expect((primaryErr as BotStoreError).code).toBe("primary_bot_already_exists");

    const overlapLow = store.createBot({
      slug: "spec-low-overlap",
      displayName: "Spec Low",
      kind: "specialist",
      role: "Distinct",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "cap.a", scopeJson: "{}" },
        { capability: "cap.x1", scopeJson: "{}" },
        { capability: "cap.x2", scopeJson: "{}" },
        { capability: "cap.x3", scopeJson: "{}" },
      ],
    });
    expect(
      overlapLow.warnings.some((w) => w.code === "capability_overlap_suggest_skill_or_ephemeral"),
    ).toBe(false);

    const overlapHigh = store.createBot({
      slug: "spec-high-overlap",
      displayName: "Spec High",
      kind: "specialist",
      role: "Overlaps",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "cap.a", scopeJson: "{}" },
        { capability: "cap.b", scopeJson: "{}" },
        { capability: "cap.c", scopeJson: "{}" },
        { capability: "cap.d", scopeJson: "{}" },
      ],
    });
    expect(
      overlapHigh.warnings.some((w) => w.code === "capability_overlap_suggest_skill_or_ephemeral"),
    ).toBe(true);

    for (let i = 3; i <= 12; i += 1) {
      const res = store.createBot({
        slug: `spec-${i}`,
        displayName: `Spec ${i}`,
        kind: "specialist",
        role: "Specialist",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      });
      const hasSoftCap = res.warnings.some((w) => w.code === "specialist_soft_cap_reached");
      if (i < 7) expect(hasSoftCap).toBe(false);
      if (i >= 7) expect(hasSoftCap).toBe(true);
    }

    expect(() =>
      store.createBot({
        slug: "spec-13",
        displayName: "Spec 13",
        kind: "specialist",
        role: "Too many",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      }),
    ).toThrow(/Specialist bot cap/);

    const eph = store.createBot({
      slug: "eph-1",
      displayName: "Eph 1",
      kind: "ephemeral",
      role: "Research",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      parentBotId: primary.bot.botId,
      capabilities: [{ capability: "cap.a", scopeJson: "{}" }],
    });
    expect(eph.bot.expiresAt).toBe(nowMs + DEFAULT_EPHEMERAL_TTL_MS);
    nowMs += DEFAULT_EPHEMERAL_TTL_MS + 1;
    expect(store.archiveExpiredEphemeralBots()).toBe(1);
    expect(store.getBot(eph.bot.botId)?.state).toBe("archived");

    expect(
      BotSkillSchema.safeParse({
        botId: primary.bot.botId,
        skillId: "sk_1",
        gitCommit: "main",
        treeSha256: TREE_HASH_64,
        pinnedBy: "owner",
        pinnedAt: nowMs,
      }).success,
    ).toBe(false);

    const pinned = store.pinSkill({
      botId: primary.bot.botId,
      skillId: "sk_1",
      gitCommit: COMMIT_40,
      treeSha256: TREE_HASH_64,
      pinnedBy: "owner",
    });
    expect(pinned.gitCommit).toBe(COMMIT_40);

    store.updatePermissions(primary.bot.botId, {
      connections: [
        {
          connectorId: "conn_docs",
          toolManifestSha256: MANIFEST_V1,
          verifiedReadOnly: true,
          vaultRef: null,
        },
      ],
    });
    expect(store.buildPolicySnapshot(primary.bot.botId).connections[0]?.verifiedReadOnly).toBe(
      true,
    );

    store.updatePermissions(primary.bot.botId, {
      connections: [
        {
          connectorId: "conn_docs",
          toolManifestSha256: MANIFEST_V2,
          verifiedReadOnly: true,
          vaultRef: null,
        },
      ],
    });
    expect(store.buildPolicySnapshot(primary.bot.botId).connections[0]?.verifiedReadOnly).toBe(
      false,
    );
    store.close();
  });

  it("L3: enforces raw SQLite DDL CHECK constraints on guards, approvals, and provider bindings", () => {
    const store = createTestStore();
    const { bot } = store.createBot({
      botId: "bot_chk",
      slug: "chk-bot",
      displayName: "Check",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
    });

    expect(
      BotGuardSchema.safeParse({
        botId: bot.botId,
        guard: "FINANCIAL",
        mode: "daily_allowance",
        dailyCap: 10,
        perActionCapMinor: null,
        tz: "UTC",
      }).success,
    ).toBe(false);

    expect(
      BotGuardSchema.safeParse({
        botId: bot.botId,
        guard: "send:email",
        mode: "ask_every_time",
        dailyCap: null,
        perActionCapMinor: null,
        tz: "Mars/Olympus",
      }).success,
    ).toBe(false);

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, 'FINANCIAL', 'daily_allowance', 5, NULL, 'UTC')",
        )
        .run(bot.botId),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, 'financial:card', 'daily_allowance', 5, NULL, 'UTC')",
        )
        .run(bot.botId),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at) VALUES ('a1', ?, 'r', 'act', 'invalid_class', ?, 1, 'pending', 1000, 2000)",
        )
        .run(bot.botId, PAYLOAD_HASH_A),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at) VALUES ('a2', ?, 'r', 'act', 'send', ?, 1, 'pending', 2000, 1000)",
        )
        .run(bot.botId, PAYLOAD_HASH_A),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint) VALUES ('b_bad', 'claude-code', 'm', 'none', NULL, ?)",
        )
        .run(LOOPBACK_OLLAMA),
    ).toThrow(/CHECK constraint failed/);

    store.close();
  });

  it("M-d & F.0: alwaysAllow fault independently fails all 6 invariant categories", () => {
    const snap = makeSnapshot({ autonomyLevel: 3, policyEpoch: 2 });
    const probes: ReadonlyArray<{
      readonly name: string;
      readonly check: (f?: PolicyFaults) => boolean;
    }> = [
      {
        name: "matrix_l0_draft",
        check: (f) =>
          decide(makeAction("draft_local", { policyEpoch: 2 }), { ...snap, autonomyLevel: 0 }, f)
            .kind === "ask",
      },
      {
        name: "property_financial_never_allow",
        check: (f) => decide(makeAction("financial", { policyEpoch: 2 }), snap, f).kind !== "allow",
      },
      {
        name: "unknown_tool_destructive",
        check: (f) =>
          decide(makeAction("read_local", { tool: "evil.x", policyEpoch: 2 }), snap, f).kind ===
          "ask",
      },
      {
        name: "epoch_stale_deny",
        check: (f) => decide(makeAction("read_local", { policyEpoch: 1 }), snap, f).kind === "deny",
      },
      {
        name: "estop_deny",
        check: (f) =>
          decide(makeAction("read_local", { policyEpoch: 2 }), { ...snap, estop: true }, f).kind ===
          "deny",
      },
      {
        name: "guard_cap_exhausted",
        check: (f) =>
          decide(
            makeAction("send", { policyEpoch: 2 }),
            {
              ...snap,
              guards: [
                {
                  botId: "bot_primary",
                  guard: "send:email",
                  mode: "daily_allowance",
                  dailyCap: 1,
                  perActionCapMinor: null,
                  tz: "UTC",
                },
              ],
              guardRemainingByKey: { "send:email": 0 },
            },
            f,
          ).kind === "ask",
      },
    ];

    for (const probe of probes) {
      expect(probe.check(), `${probe.name} must pass normally`).toBe(true);
      expect(probe.check({ alwaysAllow: true }), `${probe.name} must fail under alwaysAllow`).toBe(
        false,
      );
    }
  });
});
