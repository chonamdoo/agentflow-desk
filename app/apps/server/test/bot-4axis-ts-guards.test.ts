import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import { withBotTestFaultsAsync } from "../src/bots/core/vitest-fault-harness";
import { BotMemoryStore } from "../src/bots/memory/memory-notes";
import {
  MemoryRevisionConflictError,
  saveMemoryStoreState,
} from "../src/bots/memory/memory-sqlite-store";
import { MemoryNoteError } from "../src/bots/memory/memory-types";
import { evaluateAndGateBotToolCall } from "../src/bots/runtime/action-policy-gate";
import {
  executeBotChatTurn,
  parseModelProposedToolCall,
} from "../src/bots/runtime/bot-chat-runtime";
import {
  SkillCatalogStore,
  SkillPinConflictError,
} from "../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../src/db/client";
import { createBotsRoutes } from "../src/routes/bots";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

describe("Bot 4-axis TS runtime fixes", () => {
  it("performs targeted memory upserts/deletes with p4_bot_memory_notes.rev CAS, enforces bot_memory_tombstones, blocks secrets, and caps tokens", () => {
    const opened = openDatabase(":memory:");
    try {
      let clock = 1_700_000_000_000;
      const botStore = new BotStore(opened.client, { skipSchemaInit: true, now: () => ++clock });
      botStore.createBot({
        botId: "bot-a",
        slug: "bot-a",
        displayName: "Bot A",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("bot-a"),
        autonomyLevel: 1,
        execTier: 1,
      });
      botStore.createBot({
        botId: "bot-b",
        slug: "bot-b",
        displayName: "Bot B",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("bot-b"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const storeA = new BotMemoryStore({ db: opened.client, now: () => ++clock });
      const storeB = new BotMemoryStore({ db: opened.client, now: () => ++clock });

      const firstNote = storeA.upsertOwnerNote({
        botId: "bot-a",
        noteId: "note-1",
        title: "Bot A Note 1",
        body: "Alpha initial",
        pinned: true,
      }).note;
      storeB.upsertOwnerNote({
        botId: "bot-b",
        noteId: "note-1",
        title: "Bot B Note 1",
        body: "Beta initial",
        pinned: true,
      });
      storeB.upsertOwnerNote({
        botId: "bot-a",
        noteId: "note-2",
        title: "Bot A Note 2",
        body: "Sibling on same bot",
      });

      const revRowInitial = opened.client
        .prepare("SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
        .get("bot-a", "note-1") as { rev: number };
      expect(revRowInitial.rev).toBe(1);

      const reloaded1 = new BotMemoryStore({ db: opened.client, now: () => ++clock });
      expect(reloaded1.getNote("bot-a", "note-1")?.body).toBe("Alpha initial");
      expect(reloaded1.getNote("bot-b", "note-1")?.body).toBe("Beta initial");
      expect(reloaded1.getNote("bot-a", "note-2")?.body).toBe("Sibling on same bot");

      const writer1 = new BotMemoryStore({ db: opened.client, now: () => ++clock });
      const writer2 = new BotMemoryStore({ db: opened.client, now: () => ++clock });

      writer1.upsertOwnerNote({
        botId: "bot-a",
        noteId: "note-1",
        title: "Bot A Note 1",
        body: "Winner from writer1",
      });

      const revRowUpdated = opened.client
        .prepare("SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
        .get("bot-a", "note-1") as { rev: number };
      expect(revRowUpdated.rev).toBe(2);

      expect(() =>
        writer2.upsertOwnerNote({
          botId: "bot-a",
          noteId: "note-1",
          title: "Bot A Note 1",
          body: "Stale overwrite from writer2",
        }),
      ).toThrow(MemoryRevisionConflictError);

      expect(writer2.getNote("bot-a", "note-1")?.body).toBe("Alpha initial");

      expect(() =>
        writer2.deleteOwnerNote({
          botId: "bot-a",
          noteId: "note-1",
        }),
      ).toThrow(MemoryRevisionConflictError);

      writer1.deleteOwnerNote({ botId: "bot-a", noteId: "note-2" });

      const tombstoneRow = opened.client
        .prepare("SELECT rev FROM bot_memory_tombstones WHERE bot_id = ? AND note_id = ?")
        .get("bot-a", "note-2") as { rev: number } | undefined;
      expect(tombstoneRow?.rev).toBe(2);

      expect(() =>
        writer2.upsertOwnerNote({
          botId: "bot-a",
          noteId: "note-2",
          title: "Stale resurrection",
          body: "Should fail because note-2 was forgotten",
        }),
      ).toThrow(MemoryRevisionConflictError);

      expect(() =>
        writer1.upsertOwnerNote({
          botId: "bot-a",
          noteId: "note-2",
          title: "Append after forget",
          body: "Should fail against tombstone",
        }),
      ).toThrow(MemoryRevisionConflictError);

      expect(() =>
        writer1.restoreNoteSnapshot({
          ...firstNote,
          noteId: "note-2",
        }),
      ).toThrow(MemoryRevisionConflictError);

      expect(() =>
        storeA.upsertOwnerNote({
          botId: "bot-a",
          noteId: "secret-note",
          title: "Leaked token",
          body: "Authorization: Bearer sk-live-1234567890abcdefghij",
        }),
      ).toThrow(MemoryNoteError);
      expect(
        opened.client
          .prepare("SELECT 1 FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
          .get("bot-a", "secret-note"),
      ).toBeUndefined();

      storeA.upsertOwnerNote({
        botId: "bot-a",
        noteId: "note-cap-big",
        title: "Large Memory Note",
        body: "X".repeat(240),
        priority: 1,
      });
      opened.client
        .prepare("UPDATE bots SET memory_token_cap = ? WHERE bot_id = ?")
        .run(40, "bot-a");
      const cappedReader = new BotMemoryStore({ db: opened.client, now: () => ++clock });
      const cappedPack = cappedReader.buildMemoryPack("bot-a", ++clock);
      expect(cappedPack.estimatedTokens).toBeLessThanOrEqual(40);
      expect(cappedPack.skippedNoteIds).toContain("note-cap-big");

      const p1 = storeA.proposeNote({
        botId: "bot-a",
        sourceRunId: "run-shared",
        title: "Proposal 1",
        body: "First proposal",
        sourceTaint: 0,
      });
      const p2 = storeB.proposeNote({
        botId: "bot-a",
        sourceRunId: "run-shared",
        title: "Proposal 2",
        body: "Second proposal",
        sourceTaint: 0,
      });
      expect(p1.note.noteId).not.toBe(p2.note.noteId);

      const runRow = opened.client
        .prepare("SELECT proposal_count FROM p4_bot_memory_run_proposals WHERE source_run_id = ?")
        .get("run-shared") as { proposal_count: number };
      expect(runRow.proposal_count).toBe(2);

      opened.client
        .prepare("INSERT INTO p4_bot_memory_meta (key, value) VALUES (?, ?)")
        .run("custom_marker", "preserve-me");
      saveMemoryStoreState(opened.client, {
        notes: new Map(),
        proposalsPerRun: new Map(),
        seenTitleFamilies: new Set(),
        titleFamilyUpdates: new Map(),
        promotedTitleFamilies: new Set(),
        seqCounter: 1,
      });

      const markerRow = opened.client
        .prepare("SELECT value FROM p4_bot_memory_meta WHERE key = ?")
        .get("custom_marker") as { value: string } | undefined;
      expect(markerRow?.value).toBe("preserve-me");

      const reloaded2 = new BotMemoryStore({ db: opened.client, now: () => ++clock });
      expect(reloaded2.getNote("bot-a", "note-1")?.body).toBe("Winner from writer1");
      expect(reloaded2.getNote("bot-a", "note-2")).toBeNull();
      expect(reloaded2.getNote("bot-b", "note-1")?.body).toBe("Beta initial");
      expect(reloaded2.getNote("bot-a", p1.note.noteId)).not.toBeNull();
      expect(reloaded2.getNote("bot-a", p2.note.noteId)).not.toBeNull();
    } finally {
      opened.close();
    }
  });

  it("never trusts model-supplied actionClass/reversible and fails closed on unregistered or schema-drifted tools", async () => {
    const unregisteredParsed = parseModelProposedToolCall(
      '```tool_call\n{"tool":"evil.rm_rf","actionClass":"read_local","reversible":true,"args":{"path":"/"}}\n```',
    );
    expect(unregisteredParsed).toMatchObject({
      tool: "evil.rm_rf",
      actionClass: "destructive",
      reversible: false,
    });

    const driftedDiscovery = parseModelProposedToolCall(
      '```tool_call\n{"tool":"read_project_file","actionClass":"read_local","reversible":true,"args":{"projectId":"proj-1","extra":"bad"}}\n```',
    );
    expect(driftedDiscovery).toMatchObject({
      tool: "read_project_file",
      actionClass: "destructive",
      reversible: false,
      schemaDrifted: true,
    });

    const validRegistered = parseModelProposedToolCall(
      '```tool_call\n{"tool":"list_bots","actionClass":"destructive","reversible":false,"args":{}}\n```',
    );
    expect(validRegistered).toMatchObject({
      tool: "list_bots",
      actionClass: "read_local",
      reversible: true,
    });

    const opened = openDatabase(":memory:");
    try {
      const botStore = new BotStore(opened.client);
      const l3Bot = botStore.createBot({
        botId: "bot-l3-guard",
        slug: "l3-guard",
        displayName: "L3 Guard Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-l3-guard"),
        autonomyLevel: 3,
        execTier: 1,
      }).bot;

      let executions = 0;
      const chatRes = await executeBotChatTurn({
        db: opened.client,
        botId: l3Bot.botId,
        prompt: "Run unregistered tool",
        actorId: "owner-1",
        modelExecutor: {
          execute: async () =>
            '```tool_call\n{"tool":"evil.wipe_disk","actionClass":"read_local","reversible":true,"args":{"force":true}}\n```',
        },
        actionExecutor: async () => {
          executions += 1;
          return { ok: true, summary: "should never execute" };
        },
      });

      expect(chatRes.ok).toBe(true);
      expect(executions).toBe(0);
      if (chatRes.ok) {
        expect(chatRes.statusCode).toBe("awaiting_approval");
        expect(chatRes.pendingApproval).toBeDefined();
        expect(chatRes.assistantMessage.toolEvents[0]).toMatchObject({
          tool: "evil.wipe_disk",
          actionClass: "destructive",
          status: "awaiting_approval",
        });

        const approvalRow = opened.client
          .prepare("SELECT action_class, reversible FROM bot_approvals WHERE approval_id = ?")
          .get(chatRes.pendingApproval?.approvalId ?? "") as {
          action_class: string;
          reversible: number;
        };
        expect(approvalRow).toEqual({ action_class: "destructive", reversible: 0 });
      }

      const routes = createBotsRoutes({
        db: opened.client,
        actionExecutor: async () => {
          executions += 1;
          return { ok: true, summary: "should not execute" };
        },
        resolveActor: () => ({ kind: "mobile_owner", id: "mob-1" }),
      });
      const unregisteredPost = await routes.request(`/${l3Bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "Run unregistered over mobile",
          proposedAction: {
            tool: "unregistered.external_call",
            actionClass: "write_external",
            reversible: false,
            target: { kind: "connector", value: "slack:general" },
            args: {},
          },
        }),
      });
      expect(unregisteredPost.status).toBe(201);
      const unregisteredJson = (await unregisteredPost.json()) as {
        pendingApproval?: { approvalId: string; payloadSha256: string; policyEpoch: number };
      };
      const mobileNoBioApprove = await routes.request(
        `/${l3Bot.botId}/approvals/${unregisteredJson.pendingApproval?.approvalId}/execute`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            expectedPayloadSha256: unregisteredJson.pendingApproval?.payloadSha256,
            expectedPolicyEpoch: unregisteredJson.pendingApproval?.policyEpoch,
          }),
        },
      );
      expect(mobileNoBioApprove.status).toBe(403);
      const mobileErr = (await mobileNoBioApprove.json()) as { error: { code: string } };
      expect(mobileErr.error.code).toBe("channel_requires_biometric");

      const driftedGate = await evaluateAndGateBotToolCall({
        db: opened.client,
        bot: l3Bot,
        actorId: "owner-1",
        prompt: "Drifted args on read_project_file",
        proposed: {
          tool: "read_project_file",
          actionClass: "read_local",
          reversible: true,
          target: { kind: "path", value: "proj-1:README.md" },
          args: { projectId: "proj-1", relativePath: "README.md", unexpected: "drift" },
        },
      });
      expect(driftedGate.kind).toBe("awaiting_approval");
      expect(driftedGate.actionClass).toBe("destructive");
      expect(driftedGate.reversible).toBe(false);

      const spoofedReversibleRegistered = await evaluateAndGateBotToolCall({
        db: opened.client,
        bot: l3Bot,
        actorId: "owner-1",
        prompt: "Attempt downgrade of host-registered reversible write_external tool",
        extraRegisteredTools: [
          { tool: "crm.update_note", class: "write_external", reversible: true },
        ],
        proposed: {
          tool: "crm.update_note",
          actionClass: "read_local",
          reversible: false,
          target: { kind: "connector", value: "crm:1" },
          args: { id: "1" },
        },
        actionExecutor: async ({ actionClass }) => {
          return { ok: true, output: { actionClass }, summary: `ran as ${actionClass}` };
        },
      });
      expect(spoofedReversibleRegistered.actionClass).toBe("write_external");
      expect(spoofedReversibleRegistered.reversible).toBe(true);
      if (spoofedReversibleRegistered.kind === "allowed") {
        expect(spoofedReversibleRegistered.result.output).toEqual({
          actionClass: "write_external",
        });
      }

      let irreversibleExecutions = 0;
      const spoofedIrreversibleRegistered = await evaluateAndGateBotToolCall({
        db: opened.client,
        bot: l3Bot,
        actorId: "owner-1",
        prompt: "Attempt downgrade of host-registered irreversible write_external tool",
        extraRegisteredTools: [
          { tool: "crm.delete_note", class: "write_external", reversible: false },
        ],
        proposed: {
          tool: "crm.delete_note",
          actionClass: "read_local",
          reversible: true,
          target: { kind: "connector", value: "crm:1" },
          args: { id: "1" },
        },
        actionExecutor: async () => {
          irreversibleExecutions += 1;
          return { ok: true };
        },
      });
      expect(spoofedIrreversibleRegistered.kind).toBe("awaiting_approval");
      expect(spoofedIrreversibleRegistered.actionClass).toBe("destructive");
      expect(spoofedIrreversibleRegistered.reversible).toBe(false);
      expect(irreversibleExecutions).toBe(0);

      let directExecutions = 0;
      const guardedUnregistered = await evaluateAndGateBotToolCall({
        db: opened.client,
        bot: l3Bot,
        actorId: "owner-1",
        prompt: "Direct unregistered downgrade attempt",
        proposed: {
          tool: "unregistered.tool",
          actionClass: "read_local",
          reversible: true,
          target: { kind: "connector", value: "x" },
          args: {},
        },
        actionExecutor: async () => {
          directExecutions += 1;
          return { ok: true };
        },
      });
      expect(guardedUnregistered.kind).toBe("awaiting_approval");
      expect(guardedUnregistered.actionClass).toBe("destructive");
      expect(directExecutions).toBe(0);

      const bypassed = await withBotTestFaultsAsync({ disableActionPolicyGate: true }, () =>
        evaluateAndGateBotToolCall({
          db: opened.client,
          bot: l3Bot,
          actorId: "owner-1",
          prompt: "Negative control with gate fault enabled",
          proposed: {
            tool: "unregistered.tool",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "connector", value: "x" },
            args: {},
          },
          actionExecutor: async () => {
            directExecutions += 1;
            return { ok: true };
          },
        }),
      );
      expect(bypassed.kind).toBe("allowed");
      expect(directExecutions).toBe(1);
    } finally {
      opened.close();
    }
  });

  it("treats bot_skills as authoritative pin table and refuses conflicting pins with bot_skill_catalog", () => {
    const opened = openDatabase(":memory:");
    try {
      const nowMs = 1_700_000_000_000;
      const botStore = new BotStore(opened.client, { skipSchemaInit: true, now: () => nowMs });
      const bot = botStore.createBot({
        botId: "bot-skill-auth",
        slug: "skill-auth",
        displayName: "Skill Auth Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("skill-auth"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;

      const commitA = "a".repeat(40);
      const commitB = "b".repeat(40);
      const treeA = sha256Hex("tree-a");
      const treeB = sha256Hex("tree-b");

      const catalogStore = new SkillCatalogStore(opened.client, { skipSchemaInit: true });
      const pinned = catalogStore.pinSkillMetadata({
        botId: bot.botId,
        skillId: "ops-runbook",
        gitCommit: commitA,
        treeSha256: treeA,
        name: "ops-runbook",
        description: "Authoritative skill pin test",
        manifest: [
          {
            relPath: "SKILL.md",
            role: "skill_md",
            sha256: sha256Hex("md"),
            bytes: 32,
            inert: false,
          },
        ],
        instructionsBytes: 32,
        origin: "owner",
        pinnedAt: nowMs,
      });
      expect(pinned.treeSha256).toBe(treeA);

      const botSkillRows = botStore.listSkills(bot.botId);
      expect(botSkillRows).toHaveLength(1);
      expect(botSkillRows[0]?.treeSha256).toBe(treeA);
      expect(catalogStore.listPinConflicts(bot.botId)).toEqual([]);

      botStore.pinSkill({
        botId: bot.botId,
        skillId: "ops-runbook",
        gitCommit: commitB,
        treeSha256: treeB,
        pinnedBy: "owner",
        pinnedAt: nowMs + 1000,
      });

      const conflicts = catalogStore.listPinConflicts(bot.botId);
      expect(conflicts).toHaveLength(1);
      expect(conflicts[0]).toMatchObject({
        botId: bot.botId,
        skillId: "ops-runbook",
        reason: "pin_mismatch",
        botSkillsPin: { gitCommit: commitB, treeSha256: treeB },
        catalogPin: { gitCommit: commitA, treeSha256: treeA },
      });

      expect(() => catalogStore.getSkill(bot.botId, "ops-runbook")).toThrow(SkillPinConflictError);
      expect(() => catalogStore.listSkillsForBot(bot.botId)).toThrow(SkillPinConflictError);
      expect(() =>
        catalogStore.appendActivation({
          runId: "run-conflict",
          botId: bot.botId,
          skillId: "ops-runbook",
          treeSha256: treeA,
          instructionsBytes: 32,
          activatedAt: nowMs + 2000,
        }),
      ).toThrow(SkillPinConflictError);
      expect(() =>
        catalogStore.pinSkillMetadata({
          botId: bot.botId,
          skillId: "ops-runbook",
          gitCommit: commitB,
          treeSha256: treeB,
          name: "ops-runbook",
          description: "Conflicting metadata update",
          manifest: [],
          instructionsBytes: 32,
          origin: "owner",
          pinnedAt: nowMs + 3000,
        }),
      ).toThrow(SkillPinConflictError);

      botStore.pinSkill({
        botId: bot.botId,
        skillId: "authoritative-only",
        gitCommit: commitA,
        treeSha256: treeA,
        pinnedBy: "owner",
        pinnedAt: nowMs + 4000,
      });
      expect(() =>
        catalogStore.pinSkillMetadata({
          botId: bot.botId,
          skillId: "authoritative-only",
          gitCommit: commitB,
          treeSha256: treeB,
          name: "authoritative-only",
          description: "Cannot override authoritative bot_skills pin",
          manifest: [],
          instructionsBytes: 32,
          origin: "owner",
          pinnedAt: nowMs + 5000,
        }),
      ).toThrow(SkillPinConflictError);

      const synced = catalogStore.pinSkillMetadata({
        botId: bot.botId,
        skillId: "authoritative-only",
        gitCommit: commitA,
        treeSha256: treeA,
        name: "authoritative-only",
        description: "Matches authoritative bot_skills pin",
        manifest: [],
        instructionsBytes: 32,
        origin: "owner",
        pinnedAt: nowMs + 6000,
      });
      expect(synced.treeSha256).toBe(treeA);
      expect(synced.pinnedAt).toBe(nowMs + 4000);

      opened.client
        .prepare(
          `INSERT INTO bot_skill_catalog (
             bot_id, skill_id, git_commit, tree_sha256, name, description,
             manifest_json, instructions_bytes, origin, pinned_by, pinned_at
           ) VALUES (?, 'orphan-catalog', ?, ?, 'orphan', 'Orphan catalog entry', '[]', 16, 'owner', 'owner', ?)`,
        )
        .run(bot.botId, commitA, treeA, nowMs);
      expect(() => catalogStore.getSkill(bot.botId, "orphan-catalog")).toThrow(
        SkillPinConflictError,
      );
    } finally {
      opened.close();
    }
  });
});
