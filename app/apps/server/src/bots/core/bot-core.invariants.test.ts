import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { AutonomyLevel as RootAutonomyLevelSchema } from "@codeden/contracts";
import {
  ActionTicketSchema,
  AfRunReceiptPayloadSchema,
  AutonomyLevelSchema as BotAutonomyLevelSchema,
  BotGuardSchema,
  BotSkillSchema,
  canonicalizeAfRunCompositeInput,
  computeAfRunCompositeSha256,
  ProviderBindingSchema,
  sha256HexUtf8,
} from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import { classifyAction, decide } from "../policy/policy-engine";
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
import { BotStore, BotStoreError, DEFAULT_EPHEMERAL_TTL_MS, runInImmediateTx } from "./bot-store";
import {
  type BotVitestFaults,
  readActiveVitestFaults,
  withBotTestFaults,
} from "./vitest-fault-harness";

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

describe("P4-1 Bot Core invariants, M-02/F-13/F-15/F-16/F-31 contracts, DDL CHECKs & F.0 6-probe alwaysAllow", () => {
  it("F-16 & M-02 & F-15: verifies @codeden/contracts/bots subpath isolation, AfRunReceiptPayloadSchema hash parity, and strict ActionTicketSchema", () => {
    expect(RootAutonomyLevelSchema.safeParse("auto").success).toBe(true);
    expect(BotAutonomyLevelSchema.safeParse(2).success).toBe(true);
    expect(BotAutonomyLevelSchema.safeParse("auto").success).toBe(false);

    for (const sample of ["", "hello world", "한글-utf8-🚀", "x".repeat(200)]) {
      const nodeSha = createHash("sha256").update(sample, "utf8").digest("hex");
      expect(sha256HexUtf8(sample)).toBe(nodeSha);
    }

    const parts = {
      afRunId: "af_run_01",
      headCommitSha: COMMIT_40,
      runDoneEventSha256: MANIFEST_V1,
      scopeExecOutputSha256: MANIFEST_V2,
    };
    const expectedNodeComposite = createHash("sha256")
      .update(
        JSON.stringify([
          parts.afRunId,
          parts.headCommitSha,
          parts.runDoneEventSha256,
          parts.scopeExecOutputSha256,
        ]),
        "utf8",
      )
      .digest("hex");
    expect(canonicalizeAfRunCompositeInput(parts)).toBe(
      JSON.stringify([
        parts.afRunId,
        parts.headCommitSha,
        parts.runDoneEventSha256,
        parts.scopeExecOutputSha256,
      ]),
    );
    expect(computeAfRunCompositeSha256(parts)).toBe(expectedNodeComposite);

    const validReceipt = {
      stepId: "  step_42  ",
      afRunId: parts.afRunId,
      repoId: "repo-alpha",
      headCommitSha: parts.headCommitSha,
      runDoneEventSha256: parts.runDoneEventSha256,
      tamperVerdictSha256: TREE_HASH_64,
      scopeExecOutputSha256: parts.scopeExecOutputSha256,
      compositeArtifactSha256: expectedNodeComposite,
      type: "af_run" as const,
      delegationId: "del_01",
      evidence: {
        diffSummary: "1 file changed",
        scopeExecOutputSha256: parts.scopeExecOutputSha256,
      },
    };
    const parsedReceipt = AfRunReceiptPayloadSchema.safeParse(validReceipt);
    expect(parsedReceipt.success).toBe(true);
    if (parsedReceipt.success) {
      expect(parsedReceipt.data.stepId).toBe("step_42");
    }
    expect(
      AfRunReceiptPayloadSchema.safeParse({
        ...validReceipt,
        compositeArtifactSha256: PAYLOAD_HASH_A,
      }).success,
    ).toBe(false);
    expect(
      AfRunReceiptPayloadSchema.safeParse({
        ...validReceipt,
        evidence: {
          diffSummary: "1 file changed",
          scopeExecOutputSha256: PAYLOAD_HASH_A,
        },
      }).success,
    ).toBe(false);
    expect(
      AfRunReceiptPayloadSchema.safeParse({
        ...validReceipt,
        evidence: { arbitrary: 123 },
      }).success,
    ).toBe(false);

    const longBotId = `bot_${"a".repeat(100)}`;
    const validTicket = {
      ticketId: "tkt_12345678",
      cardId: "card_1",
      approvalId: `apr_${"b".repeat(100)}`,
      action: "approve" as const,
      payloadSha256: PAYLOAD_HASH_A,
      botId: longBotId,
      policyEpoch: 1,
      channel: "mobile" as const,
      deviceBinding: "dev_abc",
      exp: 1_700_000_600,
      nonce: "0123456789abcdef",
      mac: TREE_HASH_64,
    };
    expect(ActionTicketSchema.safeParse(validTicket).success).toBe(true);
    expect(ActionTicketSchema.safeParse({ ...validTicket, policyEpoch: 0 }).success).toBe(false);
    expect(ActionTicketSchema.safeParse({ ...validTicket, nonce: "short" }).success).toBe(false);
    expect(ActionTicketSchema.safeParse({ ...validTicket, mac: "not-hex-64" }).success).toBe(false);
  });

  it("F-13: production decide/classifyAction expose no fault params and VITEST harness throws & hides faults outside VITEST", () => {
    expect(decide.length).toBe(2);
    expect(classifyAction.length).toBe(2);

    const prevVitest = process.env.VITEST;
    try {
      withBotTestFaults({ alwaysAllow: true }, () => {
        expect(readActiveVitestFaults()?.alwaysAllow).toBe(true);
        process.env.VITEST = "false";
        expect(readActiveVitestFaults()).toBeUndefined();
        expect(() => withBotTestFaults({ alwaysAllow: true }, () => 1)).toThrow(
          /test_fault_forbidden_outside_vitest/,
        );
      });
    } finally {
      if (prevVitest === undefined) {
        delete process.env.VITEST;
      } else {
        process.env.VITEST = prevVitest;
      }
    }
  });

  it("F-31: supports shared-connection SAVEPOINT nested commit, inner savepoint rollback with outer commit, and outer rollback", () => {
    const sharedDb = new DatabaseSync(":memory:");
    const store = new BotStore(sharedDb, { now: () => 1_700_000_000_000 });
    store.upsertProviderBinding({
      bindingId: "bind_cli",
      harness: "claude-code",
      model: "claude-sonnet-4-6",
      authMode: "host_cli_login",
      vaultRef: null,
      endpoint: null,
    });
    const { bot } = store.createBot({
      botId: "bot_sp",
      slug: "sp-bot",
      displayName: "Savepoint Bot",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
    });

    runInImmediateTx(sharedDb, () => {
      const apr = store.createApprovalRequest({
        botId: bot.botId,
        runId: "r_sp",
        actionId: "a_sp",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      store.approveRequest(apr.approvalId, { approvedBy: "owner", channel: "desktop" });
      const consumed = store.consumeApproval({
        approvalId: apr.approvalId,
        botId: bot.botId,
        runId: "r_sp",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      });
      expect(consumed.consumed).toBe(true);
    });

    runInImmediateTx(sharedDb, () => {
      store.updatePermissions(bot.botId, { autonomyLevel: 1 });
      expect(() =>
        runInImmediateTx(sharedDb, () => {
          store.updatePermissions(bot.botId, { autonomyLevel: 3 });
          expect(store.getBot(bot.botId)?.autonomyLevel).toBe(3);
          throw new Error("inner_savepoint_abort");
        }),
      ).toThrow(/inner_savepoint_abort/);
      expect(store.getBot(bot.botId)?.autonomyLevel).toBe(1);
    });
    expect(store.getBot(bot.botId)?.autonomyLevel).toBe(1);
    expect(store.getBot(bot.botId)?.policyEpoch).toBe(2);

    expect(() =>
      runInImmediateTx(sharedDb, () => {
        store.updatePermissions(bot.botId, { autonomyLevel: 3 });
        expect(store.getBot(bot.botId)?.autonomyLevel).toBe(3);
        throw new Error("abort_outer_tx");
      }),
    ).toThrow(/abort_outer_tx/);

    expect(store.getBot(bot.botId)?.autonomyLevel).toBe(1);
    expect(store.getBot(bot.botId)?.policyEpoch).toBe(2);
    sharedDb.close();
  });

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

  it("F-31 & L3: enforces raw SQLite DDL CHECK constraints including json_valid(scope_json)", () => {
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

    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, 'fs.write', '{bad-json')",
        )
        .run(bot.botId),
    ).toThrow(/CHECK constraint failed/);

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

  it("M-d & F.0: alwaysAllow fault via VITEST harness independently fails all 6 invariant categories", () => {
    const snap = makeSnapshot({ autonomyLevel: 3, policyEpoch: 2 });
    const run = (f: BotVitestFaults | undefined, fn: () => boolean) =>
      f ? withBotTestFaults(f, fn) : fn();

    const probes: ReadonlyArray<{
      readonly name: string;
      readonly check: (f?: BotVitestFaults) => boolean;
    }> = [
      {
        name: "matrix_l0_draft",
        check: (f) =>
          run(
            f,
            () =>
              decide(makeAction("draft_local", { policyEpoch: 2 }), { ...snap, autonomyLevel: 0 })
                .kind === "ask",
          ),
      },
      {
        name: "property_financial_never_allow",
        check: (f) =>
          run(f, () => decide(makeAction("financial", { policyEpoch: 2 }), snap).kind !== "allow"),
      },
      {
        name: "unknown_tool_destructive",
        check: (f) =>
          run(
            f,
            () =>
              decide(makeAction("read_local", { tool: "evil.x", policyEpoch: 2 }), snap).kind ===
              "ask",
          ),
      },
      {
        name: "epoch_stale_deny",
        check: (f) =>
          run(f, () => decide(makeAction("read_local", { policyEpoch: 1 }), snap).kind === "deny"),
      },
      {
        name: "estop_deny",
        check: (f) =>
          run(
            f,
            () =>
              decide(makeAction("read_local", { policyEpoch: 2 }), { ...snap, estop: true })
                .kind === "deny",
          ),
      },
      {
        name: "guard_cap_exhausted",
        check: (f) =>
          run(
            f,
            () =>
              decide(makeAction("send", { policyEpoch: 2 }), {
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
              }).kind === "ask",
          ),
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
