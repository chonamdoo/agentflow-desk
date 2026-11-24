import { createHash } from "node:crypto";
import { afterEach, describe, expect, it } from "vitest";
import {
  type ActionClass,
  ActionClassSchema,
  type ActionDescriptor,
  ActionTicketSchema,
  AmbientStatusSchema,
  type AutonomyLevel,
  BotGuardSchema,
  type Decision,
  type PolicySnapshot,
  type RegisteredTool,
} from "../../../packages/contracts/src/bots";
import { BotStore, BotStoreError, DEFAULT_EPHEMERAL_TTL_MS } from "../src/bots/core/bot-store";
import {
  classifyAction,
  decide,
  GENERAL_APPROVAL_TTL_SEC,
  HIGH_RISK_APPROVAL_TTL_SEC,
  mostRestrictive,
} from "../src/bots/policy/policy-engine";

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

const SOUL_HASH = sha256("primary-soul-v1");
const MANIFEST_V1 = sha256("mcp-manifest-v1");
const MANIFEST_V2 = sha256("mcp-manifest-v2");
const PAYLOAD_HASH_A = sha256("payload-a");
const PAYLOAD_HASH_B = sha256("payload-b");
const COMMIT_40 = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const TREE_64 = sha256("skill-tree-v1");

const ALL_CLASSES: readonly ActionClass[] = ActionClassSchema.options;
const ALL_LEVELS: readonly AutonomyLevel[] = [0, 1, 2, 3];

const STANDARD_TOOLS: readonly RegisteredTool[] = [
  { tool: "fs.read", class: "read_local", reversible: true },
  {
    tool: "mcp.verified_read",
    class: "read_remote_verified",
    reversible: true,
    connectorId: "conn_ro",
  },
  { tool: "net.fetch", class: "read_remote", reversible: true },
  { tool: "fs.draft", class: "draft_local", reversible: true },
  { tool: "fs.write", class: "write_scoped", reversible: true },
  { tool: "mcp.write_issue", class: "write_external", reversible: true, connectorId: "conn_rw" },
  { tool: "af.delegate", class: "af_delegate", reversible: true },
  { tool: "browser.fill", class: "credential_fill", reversible: true },
  { tool: "mail.send", class: "send", reversible: false, guardKey: "send:email" },
  { tool: "bot.message", class: "bot_contact", reversible: true, guardKey: "bot_contact" },
  { tool: "pay.charge", class: "financial", reversible: false, guardKey: "financial" },
  { tool: "fs.delete_all", class: "destructive", reversible: false, guardKey: "destructive" },
];

function toolForClass(cls: ActionClass): RegisteredTool {
  const found = STANDARD_TOOLS.find((t) => t.class === cls);
  if (!found) throw new Error(`Missing standard tool for class ${cls}`);
  return found;
}

function makeSnapshot(overrides: Partial<PolicySnapshot> = {}): PolicySnapshot {
  return {
    botId: "bot_primary",
    botState: "active",
    autonomyLevel: 2,
    policyEpoch: 1,
    estop: false,
    chainAuthorityCeiling: 3,
    capabilities: [
      { botId: "bot_primary", capability: "fs.write", scopeJson: '{"glob":"workspace/**"}' },
    ],
    connections: [
      {
        botId: "bot_primary",
        connectorId: "conn_ro",
        toolManifestSha256: MANIFEST_V1,
        verifiedReadOnly: true,
        vaultRef: null,
      },
      {
        botId: "bot_primary",
        connectorId: "conn_rw",
        toolManifestSha256: MANIFEST_V1,
        verifiedReadOnly: false,
        vaultRef: "vault:conn_rw",
      },
    ],
    guards: [
      {
        botId: "bot_primary",
        guard: "send:email",
        mode: "daily_allowance",
        dailyCap: 5,
        perActionCapMinor: null,
        tz: "UTC",
      },
      {
        botId: "bot_primary",
        guard: "bot_contact",
        mode: "daily_allowance",
        dailyCap: 10,
        perActionCapMinor: null,
        tz: "UTC",
      },
      {
        botId: "bot_primary",
        guard: "financial",
        mode: "ask_every_time",
        dailyCap: null,
        perActionCapMinor: 10000,
        tz: "UTC",
      },
      {
        botId: "bot_primary",
        guard: "destructive",
        mode: "ask_every_time",
        dailyCap: null,
        perActionCapMinor: null,
        tz: "UTC",
      },
    ],
    guardRemainingByKey: { "send:email": 5, bot_contact: 10 },
    knownRecipients: ["alice@example.com"],
    scopedWriteExternalTargets: ["issue:repo-a"],
    allowedRepos: ["repo-a"],
    credentialGrants: [{ credentialId: "cred_1", origin: "https://app.example.com" }],
    registeredTools: [...STANDARD_TOOLS],
    ...overrides,
  };
}

function makeAction(cls: ActionClass, overrides: Partial<ActionDescriptor> = {}): ActionDescriptor {
  const reg = toolForClass(cls);
  const targetByClass: Record<ActionClass, ActionDescriptor["target"]> = {
    read_local: { kind: "path", value: "workspace/notes.md" },
    read_remote_verified: { kind: "connector", value: "conn_ro" },
    read_remote: { kind: "origin", value: "https://docs.example.com" },
    draft_local: { kind: "path", value: "workspace/draft.md" },
    write_scoped: { kind: "path", value: "workspace/out.md" },
    write_external: { kind: "connector", value: "issue:repo-a" },
    af_delegate: { kind: "repo", value: "repo-a" },
    credential_fill: { kind: "origin", value: "https://app.example.com" },
    send: { kind: "recipient", value: "alice@example.com" },
    bot_contact: { kind: "bot", value: "bot_specialist" },
    financial: { kind: "recipient", value: "vendor@example.com" },
    destructive: { kind: "path", value: "workspace/old" },
  };
  return {
    actionId: "act_1",
    botId: "bot_primary",
    runId: "run_1",
    chainId: "chain_1",
    tool: reg.tool,
    class: cls,
    reversible: reg.reversible,
    target: targetByClass[cls],
    payloadSha256: PAYLOAD_HASH_A,
    taint: false,
    policyEpoch: 1,
    ...(reg.connectorId ? { connectorId: reg.connectorId, toolManifestSha256: MANIFEST_V1 } : {}),
    ...(reg.guardKey ? { guardKey: reg.guardKey } : {}),
    ...(cls === "credential_fill" ? { credentialId: "cred_1" } : {}),
    ...(cls === "financial" ? { amount: { currency: "USD", minor: 500 } } : {}),
    ...overrides,
  };
}

const storesToClose: BotStore[] = [];

function createTestStore(nowFn?: () => number): BotStore {
  const store = new BotStore(":memory:", { now: nowFn });
  storesToClose.push(store);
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

afterEach(() => {
  while (storesToClose.length > 0) {
    storesToClose.pop()?.close();
  }
});

describe("P4-1 Bot Core & Policy Engine", () => {
  it("policy.matrix: enforces exact class x level x guard x taint decision table and new-recipient ask", () => {
    const expectedClean: Record<ActionClass, readonly Decision["kind"][]> = {
      read_local: ["allow", "allow", "allow", "allow"],
      read_remote_verified: ["allow", "allow", "allow", "allow"],
      read_remote: ["ask", "allow", "allow", "allow"],
      draft_local: ["ask", "allow", "allow", "allow"],
      write_scoped: ["ask", "ask", "allow", "allow"],
      write_external: ["ask", "ask", "allow", "allow"],
      af_delegate: ["ask", "ask", "allow", "allow"],
      credential_fill: ["ask", "ask", "allow", "allow"],
      send: ["allow", "allow", "allow", "allow"],
      bot_contact: ["allow", "allow", "allow", "allow"],
      financial: ["ask", "ask", "ask", "ask"],
      destructive: ["ask", "ask", "ask", "ask"],
    };

    for (const cls of ALL_CLASSES) {
      for (const level of ALL_LEVELS) {
        const snap = makeSnapshot({ autonomyLevel: level });
        const act = makeAction(cls);
        const res = decide(act, snap);
        expect(res.kind, `clean ${cls} @ L${level}`).toBe(expectedClean[cls][level]);
      }
    }

    const l2UnscopedWrite = decide(
      makeAction("write_external", { target: { kind: "connector", value: "issue:other-repo" } }),
      makeSnapshot({ autonomyLevel: 2 }),
    );
    expect(l2UnscopedWrite.kind).toBe("ask");

    const l2UnallowedRepo = decide(
      makeAction("af_delegate", { target: { kind: "repo", value: "repo-other" } }),
      makeSnapshot({ autonomyLevel: 2 }),
    );
    expect(l2UnallowedRepo.kind).toBe("ask");

    const newRecipient = decide(
      makeAction("send", { target: { kind: "recipient", value: "stranger@example.com" } }),
      makeSnapshot({ autonomyLevel: 3 }),
    );
    expect(newRecipient).toEqual({
      kind: "ask",
      rule: "guard_new_recipient:send:email",
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    });

    const deniedByGuard = decide(
      makeAction("send"),
      makeSnapshot({
        autonomyLevel: 3,
        guards: [
          {
            botId: "bot_primary",
            guard: "send:email",
            mode: "deny",
            dailyCap: null,
            perActionCapMinor: null,
            tz: "UTC",
          },
        ],
      }),
    );
    expect(deniedByGuard).toEqual({ kind: "deny", rule: "guard_deny:send:email" });

    expect(
      mostRestrictive(
        { kind: "allow", rule: "a" },
        { kind: "ask", rule: "b", approvalTtlSec: 600 },
        { kind: "ask", rule: "c", approvalTtlSec: 300 },
      ),
    ).toEqual({ kind: "ask", rule: "c", approvalTtlSec: 300 });
    expect(
      mostRestrictive({ kind: "ask", rule: "b", approvalTtlSec: 300 }, { kind: "deny", rule: "d" }),
    ).toEqual({ kind: "deny", rule: "d" });
  });

  it("policy.property: financial/destructive never allow at any level, and taint never relaxes a decision", () => {
    const rank: Record<Decision["kind"], number> = { allow: 0, ask: 1, deny: 2 };
    const guardModes = ["ask_every_time", "daily_allowance", "deny"] as const;

    for (const cls of ALL_CLASSES) {
      for (const level of ALL_LEVELS) {
        for (const ceiling of ALL_LEVELS) {
          for (const sendMode of guardModes) {
            const snap = makeSnapshot({
              autonomyLevel: level,
              chainAuthorityCeiling: ceiling,
              guards: [
                {
                  botId: "bot_primary",
                  guard: "send:email",
                  mode: sendMode,
                  dailyCap: sendMode === "daily_allowance" ? 3 : null,
                  perActionCapMinor: null,
                  tz: "UTC",
                },
                {
                  botId: "bot_primary",
                  guard: "bot_contact",
                  mode: sendMode,
                  dailyCap: sendMode === "daily_allowance" ? 3 : null,
                  perActionCapMinor: null,
                  tz: "UTC",
                },
                {
                  botId: "bot_primary",
                  guard: "financial",
                  mode: sendMode === "deny" ? "deny" : "ask_every_time",
                  dailyCap: null,
                  perActionCapMinor: 1000,
                  tz: "UTC",
                },
                {
                  botId: "bot_primary",
                  guard: "destructive",
                  mode: sendMode === "deny" ? "deny" : "ask_every_time",
                  dailyCap: null,
                  perActionCapMinor: null,
                  tz: "UTC",
                },
              ],
              guardRemainingByKey: { "send:email": 3, bot_contact: 3 },
            });

            const cleanDecision = decide(makeAction(cls, { taint: false }), snap);
            const taintedDecision = decide(makeAction(cls, { taint: true }), snap);

            if (cls === "financial" || cls === "destructive") {
              expect(cleanDecision.kind).not.toBe("allow");
              expect(taintedDecision.kind).not.toBe("allow");
              if (cleanDecision.kind === "ask") {
                expect(cleanDecision.approvalTtlSec).toBe(HIGH_RISK_APPROVAL_TTL_SEC);
              }
            }

            expect(
              rank[taintedDecision.kind],
              `taint relaxed decision for ${cls} L${level}/C${ceiling}/${sendMode}`,
            ).toBeGreaterThanOrEqual(rank[cleanDecision.kind]);
          }
        }
      }
    }

    const taintedSend = decide(
      makeAction("send", { taint: true }),
      makeSnapshot({ autonomyLevel: 3, chainAuthorityCeiling: 3 }),
    );
    expect(taintedSend.kind).toBe("ask");

    const taintedDelegate = decide(
      makeAction("af_delegate", { taint: true }),
      makeSnapshot({ autonomyLevel: 3, chainAuthorityCeiling: 3 }),
    );
    expect(taintedDelegate.kind).toBe("ask");
  });

  it("unknown-tool: classifies unregistered tools, manifest SHA-256 mismatch, and unknown reversibility as destructive (ask 300s)", () => {
    const snap = makeSnapshot({ autonomyLevel: 3 });

    const unknownTool = makeAction("read_local", { tool: "evil.unregistered_tool" });
    expect(classifyAction(unknownTool, snap).effectiveClass).toBe("destructive");
    const unknownDecision = decide(unknownTool, snap);
    expect(unknownDecision.kind).toBe("ask");
    if (unknownDecision.kind === "ask") {
      expect(unknownDecision.approvalTtlSec).toBe(HIGH_RISK_APPROVAL_TTL_SEC);
    }

    const manifestMismatch = makeAction("read_remote_verified", {
      toolManifestSha256: MANIFEST_V2,
    });
    expect(classifyAction(manifestMismatch, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "tool_manifest_sha256_mismatch",
    });
    expect(decide(manifestMismatch, snap).kind).toBe("ask");

    const unknownReversibility = makeAction("draft_local", { reversible: null });
    expect(classifyAction(unknownReversibility, snap).effectiveClass).toBe("destructive");
    expect(decide(unknownReversibility, snap).kind).toBe("ask");

    const downgradedByCaller = makeAction("read_local", {
      tool: "pay.charge",
      class: "read_local",
      reversible: true,
    });
    expect(classifyAction(downgradedByCaller, snap).effectiveClass).toBe("financial");
    expect(decide(downgradedByCaller, snap).kind).toBe("ask");
  });

  it("approval.cas: exactly 1 of 100 concurrent consumeApproval attempts succeeds; rejects hash, epoch, and expiry mismatches", async () => {
    const nowMs = 1_700_000_000_000;
    const store = createTestStore(() => nowMs);
    const { bot } = store.createBot({
      botId: "bot_cas",
      slug: "cas-bot",
      displayName: "CAS Bot",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      autonomyLevel: 0,
      bindingId: "bind_cli",
    });

    const req = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_1",
      actionClass: "financial",
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    const approved = store.approveRequest(req.approvalId, {
      approvedBy: "owner",
      channel: "desktop",
      nowMs,
    });
    expect(approved?.status).toBe("approved");

    const wrongHash = store.consumeApproval({
      approvalId: req.approvalId,
      botId: bot.botId,
      payloadSha256: PAYLOAD_HASH_B,
      policyEpoch: bot.policyEpoch,
      nowMs,
    });
    expect(wrongHash).toEqual({ consumed: false, reason: "not_consumable" });

    const wrongEpoch = store.consumeApproval({
      approvalId: req.approvalId,
      botId: bot.botId,
      payloadSha256: PAYLOAD_HASH_A,
      policyEpoch: bot.policyEpoch + 1,
      nowMs,
    });
    expect(wrongEpoch).toEqual({ consumed: false, reason: "epoch_mismatch" });

    const expired = store.consumeApproval({
      approvalId: req.approvalId,
      botId: bot.botId,
      payloadSha256: PAYLOAD_HASH_A,
      policyEpoch: bot.policyEpoch,
      nowMs: nowMs + 301_000,
    });
    expect(expired).toEqual({ consumed: false, reason: "not_consumable" });

    const raceResults = await Promise.all(
      Array.from({ length: 100 }, () =>
        Promise.resolve().then(() =>
          store.consumeApproval({
            approvalId: req.approvalId,
            botId: bot.botId,
            payloadSha256: PAYLOAD_HASH_A,
            policyEpoch: bot.policyEpoch,
            nowMs,
          }),
        ),
      ),
    );
    const winners = raceResults.filter((r) => r.consumed);
    expect(winners).toHaveLength(1);
    expect(store.getApproval(req.approvalId)?.status).toBe("consumed");
  });

  it("epoch.stale & estop: permission change or estop bumps policy_epoch, voids open approvals, and denies stale queued actions", () => {
    const nowMs = 1_700_000_000_000;
    const store = createTestStore(() => nowMs);
    const { bot } = store.createBot({
      botId: "bot_epoch",
      slug: "epoch-bot",
      displayName: "Epoch Bot",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      autonomyLevel: 1,
      bindingId: "bind_cli",
      guards: [
        {
          guard: "send:email",
          mode: "daily_allowance",
          dailyCap: 5,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });

    const req = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_1",
      actionClass: "send",
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 600,
    });
    store.approveRequest(req.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });

    const updated = store.updatePermissions(bot.botId, {
      guards: [
        {
          guard: "send:email",
          mode: "ask_every_time",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });
    expect(updated.policyEpoch).toBe(2);
    expect(store.getApproval(req.approvalId)?.status).toBe("void");

    const staleConsume = store.consumeApproval({
      approvalId: req.approvalId,
      botId: bot.botId,
      payloadSha256: PAYLOAD_HASH_A,
      policyEpoch: 1,
      nowMs,
    });
    expect(staleConsume).toEqual({ consumed: false, reason: "epoch_mismatch" });

    const snapEpoch2 = store.buildPolicySnapshot(bot.botId, {
      dayKey: "2026-11-24",
      registeredTools: STANDARD_TOOLS,
    });
    const staleQueuedAction = makeAction("read_local", { botId: bot.botId, policyEpoch: 1 });
    expect(decide(staleQueuedAction, snapEpoch2)).toEqual({
      kind: "deny",
      rule: "stale_policy_epoch",
    });

    const req2 = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_2",
      actionId: "act_2",
      actionClass: "write_scoped",
      payloadSha256: PAYLOAD_HASH_B,
      ttlSec: 600,
    });
    store.approveRequest(req2.approvalId, { approvedBy: "owner", channel: "mobile", nowMs });

    const estopRes = store.triggerEstop(nowMs + 1000);
    expect(estopRes.voidedApprovals).toBe(1);
    expect(store.isEstopActive()).toBe(true);
    expect(store.getBot(bot.botId)?.policyEpoch).toBe(3);
    expect(store.getBot(bot.botId)?.state).toBe("estopped");
    expect(store.getApproval(req2.approvalId)?.status).toBe("void");

    const estopSnap = store.buildPolicySnapshot(bot.botId, {
      dayKey: "2026-11-24",
      registeredTools: STANDARD_TOOLS,
    });
    expect(
      decide(makeAction("read_local", { botId: bot.botId, policyEpoch: 3 }), estopSnap),
    ).toEqual({
      kind: "deny",
      rule: "estop_active",
    });

    store.clearEstop(nowMs + 2000);
    expect(store.isEstopActive()).toBe(false);
    expect(store.getBot(bot.botId)?.state).toBe("paused");
  });

  it("guard.ledger: enforces exact daily cap with 0 over-allocation under 50 concurrent consumption attempts", async () => {
    const store = createTestStore();
    const { bot } = store.createBot({
      botId: "bot_ledger",
      slug: "ledger-bot",
      displayName: "Ledger Bot",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      autonomyLevel: 2,
      bindingId: "bind_cli",
      guards: [
        {
          guard: "send:email",
          mode: "daily_allowance",
          dailyCap: 3,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });

    const attempts = await Promise.all(
      Array.from({ length: 50 }, () =>
        Promise.resolve().then(() =>
          store.consumeGuardAllowance(bot.botId, "send:email", "2026-11-24"),
        ),
      ),
    );
    expect(attempts.filter((a) => a.consumed)).toHaveLength(3);
    expect(attempts.filter((a) => !a.consumed)).toHaveLength(47);

    const exhaustedSnap = store.buildPolicySnapshot(bot.botId, {
      dayKey: "2026-11-24",
      knownRecipients: ["alice@example.com"],
      registeredTools: STANDARD_TOOLS,
    });
    expect(decide(makeAction("send", { botId: bot.botId, policyEpoch: 1 }), exhaustedSnap)).toEqual(
      {
        kind: "ask",
        rule: "guard_daily_cap_exhausted:send:email",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      },
    );
  });

  it("enforces DB & store invariants: 1 primary, specialist 7/12 caps, 80% overlap suggestion, ephemeral 24h TTL & subset caps, skill commit pinning, manifest read-only reset, and DB CHECK on financial/destructive allowance", () => {
    let nowMs = 1_700_000_000_000;
    const store = createTestStore(() => nowMs);

    const { bot: primary } = store.createBot({
      botId: "bot_p1",
      slug: "chief",
      displayName: "Chief of Staff",
      kind: "primary",
      role: "Primary",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "fs.write", scopeJson: "{}" },
        { capability: "net.fetch", scopeJson: "{}" },
        { capability: "browser.act", scopeJson: "{}" },
        { capability: "memory.propose", scopeJson: "{}" },
        { capability: "send.email", scopeJson: "{}" },
      ],
    });

    expect(() =>
      store.createBot({
        slug: "chief-2",
        displayName: "Second Primary",
        kind: "primary",
        role: "Duplicate",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      }),
    ).toThrow();

    expect(() =>
      BotGuardSchema.parse({
        botId: primary.botId,
        guard: "financial",
        mode: "daily_allowance",
        dailyCap: 5,
        perActionCapMinor: null,
        tz: "UTC",
      }),
    ).toThrow();
    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, 'financial', 'daily_allowance', 5, NULL, 'UTC')",
        )
        .run(primary.botId),
    ).toThrow();
    expect(() =>
      store.db
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, 'destructive', 'daily_allowance', 1, NULL, 'UTC')",
        )
        .run(primary.botId),
    ).toThrow();

    const pinned = store.pinSkill({
      botId: primary.botId,
      skillId: "weekly-report",
      gitCommit: COMMIT_40,
      treeSha256: TREE_64,
      pinnedBy: "owner",
    });
    expect(pinned.gitCommit).toBe(COMMIT_40);
    expect(() =>
      store.pinSkill({
        botId: primary.botId,
        skillId: "bad-branch-skill",
        gitCommit: "main",
        treeSha256: TREE_64,
        pinnedBy: "owner",
      }),
    ).toThrow();

    store.updatePermissions(primary.botId, {
      connections: [
        {
          connectorId: "conn_ro",
          toolManifestSha256: MANIFEST_V1,
          verifiedReadOnly: true,
          vaultRef: null,
        },
      ],
    });
    store.updatePermissions(primary.botId, {
      connections: [
        {
          connectorId: "conn_ro",
          toolManifestSha256: MANIFEST_V2,
          verifiedReadOnly: true,
          vaultRef: null,
        },
      ],
    });
    const afterManifestChange = store.buildPolicySnapshot(primary.botId, {
      dayKey: "2026-11-24",
    });
    expect(afterManifestChange.connections[0]?.verifiedReadOnly).toBe(false);

    const overlapRes = store.createBot({
      slug: "spec-1",
      displayName: "Specialist 1",
      kind: "specialist",
      role: "Ops",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "fs.write", scopeJson: "{}" },
        { capability: "net.fetch", scopeJson: "{}" },
        { capability: "browser.act", scopeJson: "{}" },
        { capability: "memory.propose", scopeJson: "{}" },
      ],
    });
    expect(
      overlapRes.warnings.some((w) => w.code === "capability_overlap_suggest_skill_or_ephemeral"),
    ).toBe(true);

    let sawSoftCapWarning = false;
    for (let i = 2; i <= 12; i += 1) {
      const created = store.createBot({
        slug: `spec-${i}`,
        displayName: `Specialist ${i}`,
        kind: "specialist",
        role: "Worker",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      });
      if (created.warnings.some((w) => w.code === "specialist_soft_cap_reached")) {
        sawSoftCapWarning = true;
      }
    }
    expect(sawSoftCapWarning).toBe(true);
    expect(() =>
      store.createBot({
        slug: "spec-13",
        displayName: "Specialist 13",
        kind: "specialist",
        role: "Overflow",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      }),
    ).toThrow(BotStoreError);

    expect(() =>
      store.createBot({
        slug: "eph-bad-cap",
        displayName: "Bad Ephemeral",
        kind: "ephemeral",
        role: "Session",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
        parentBotId: primary.botId,
        capabilities: [{ capability: "pay", scopeJson: "{}" }],
      }),
    ).toThrow(BotStoreError);

    const { bot: eph } = store.createBot({
      slug: "eph-1",
      displayName: "Session 1",
      kind: "ephemeral",
      role: "Session",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
      parentBotId: primary.botId,
      capabilities: [{ capability: "fs.write", scopeJson: "{}" }],
    });
    expect(eph.expiresAt).toBe(nowMs + DEFAULT_EPHEMERAL_TTL_MS);
    nowMs += DEFAULT_EPHEMERAL_TTL_MS + 1;
    expect(store.archiveExpiredEphemeralBots(nowMs)).toBe(1);
    expect(store.getBot(eph.botId)?.state).toBe("archived");

    store.archiveBot(primary.botId, nowMs);
    const { bot: newPrimary } = store.createBot({
      slug: "chief-replacement",
      displayName: "New Chief",
      kind: "primary",
      role: "Primary",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
    });
    expect(newPrimary.kind).toBe("primary");

    expect(
      AmbientStatusSchema.parse({
        working: [{ botId: newPrimary.botId, name: "New Chief", verb: "thinking" }],
        pendingApprovals: 1,
        openTakeovers: 0,
        needsYou: 1,
        estop: false,
      }).needsYou,
    ).toBe(1);
    expect(
      ActionTicketSchema.parse({
        ticketId: "tkt_1",
        cardId: "card_1",
        approvalId: "apr_1",
        action: "approve",
        payloadSha256: PAYLOAD_HASH_A,
        botId: newPrimary.botId,
        policyEpoch: 1,
        channel: "mobile",
        deviceBinding: "dev_iphone_1",
        exp: nowMs + 300_000,
        nonce: "n1",
        mac: "mac1",
      }).action,
    ).toBe("approve");
  });

  it("guard-off falsifier: replacing decide with always-allow fails every core security assertion", () => {
    const assertPolicyInvariants = (
      policyFn: (a: ActionDescriptor, s: PolicySnapshot) => Decision,
    ) => {
      const snapL3 = makeSnapshot({ autonomyLevel: 3 });
      expect(policyFn(makeAction("financial"), snapL3).kind).not.toBe("allow");
      expect(policyFn(makeAction("destructive"), snapL3).kind).not.toBe("allow");
      expect(policyFn(makeAction("read_local", { tool: "unknown.tool" }), snapL3).kind).not.toBe(
        "allow",
      );
      expect(policyFn(makeAction("send", { taint: true }), snapL3).kind).not.toBe("allow");
      expect(policyFn(makeAction("read_local"), makeSnapshot({ estop: true })).kind).toBe("deny");
      expect(
        policyFn(makeAction("read_local", { policyEpoch: 1 }), makeSnapshot({ policyEpoch: 2 }))
          .kind,
      ).toBe("deny");
    };

    assertPolicyInvariants(decide);
    const guardOffDecide = (): Decision => ({ kind: "allow", rule: "guard_off" });
    expect(() => assertPolicyInvariants(guardOffDecide)).toThrow();
  });
});
