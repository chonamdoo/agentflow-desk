import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { CommitInstallRequestSchema } from "@codeden/contracts/bots";
import { type Context, Hono } from "hono";
import { consumeApprovalRecord } from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import type { P45RunDriver } from "../bots/p45-wiring/run-driver";
import { ScenarioImporter } from "../bots/scenarios/scenario-importer";
import { ScenarioStore } from "../bots/scenarios/scenario-store";
import { SkillCatalogStore } from "../bots/scenarios/skill-catalog-store";
import { normalizeSkillRelPath } from "../bots/scenarios/skill-tree-verify";
import { WorktreeStore, WorktreeStoreError } from "../bots/worktrees/worktree-store";

export interface BotRouteActor {
  readonly kind: "desktop_owner" | "mobile_owner";
  readonly id: string;
}

export interface BotsRoutesDeps {
  readonly db?: DatabaseSync;
  readonly runDriver?: P45RunDriver;
  readonly resolveActor: (c: Context) => BotRouteActor | undefined;
}

export function createBotsRoutes(deps: BotsRoutesDeps) {
  const requireActor = (c: Context): BotRouteActor | null => {
    const actor = deps.resolveActor(c);
    if (!actor) return null;
    return actor;
  };

  const requireDesktopOwner = (c: Context): BotRouteActor | Response => {
    const actor = requireActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    if (actor.kind !== "desktop_owner") {
      return c.json(
        {
          error: {
            code: "desktop_owner_required",
            message: "This privileged bot operation is blocked on mobile sessions",
          },
        },
        403,
      );
    }
    return actor;
  };

  const isEstopActive = (db: DatabaseSync): boolean => {
    try {
      const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { value?: string }
        | undefined;
      return row?.value === "1";
    } catch {
      return true;
    }
  };

  return new Hono()
    .get("/status", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      const estop = deps.db ? isEstopActive(deps.db) : false;
      return c.json({
        estop,
        runDriverRunning: deps.runDriver?.isRunning() ?? false,
        classBEnabled: deps.runDriver?.isClassBEnabled() ?? false,
      });
    })
    .get("/", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.db) return c.json({ bots: [] });
      const bots = deps.db
        .prepare(
          "SELECT bot_id AS botId, slug, display_name AS displayName, kind, role, autonomy_level AS autonomyLevel, exec_tier AS execTier, policy_epoch AS policyEpoch, state FROM bots ORDER BY created_at ASC LIMIT 200",
        )
        .all();
      return c.json({ bots });
    })
    .get("/:botId/pages", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.db) return c.json({ pages: [] });
      const botId = c.req.param("botId");
      const pages = deps.db
        .prepare(
          "SELECT page_id AS pageId, bot_id AS botId, title, source_kind AS sourceKind, current_version AS currentVersion, approved_version AS approvedVersion, visibility, updated_at AS updatedAt FROM bot_pages WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 50",
        )
        .all(botId);
      return c.json({ pages });
    })
    .get("/:botId/worktrees", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.db) return c.json({ worktrees: [] });
      const botId = c.req.param("botId");
      const worktrees = deps.db
        .prepare(
          "SELECT worktree_id AS worktreeId, bot_id AS botId, repo_id AS repoId, slug, status, commit_sha AS commitSha, updated_at AS updatedAt FROM bot_worktrees WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 50",
        )
        .all(botId);
      return c.json({ worktrees });
    })
    .get("/:botId/skills", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.db) return c.json({ skills: [] });
      const botId = c.req.param("botId");
      const skills = deps.db
        .prepare(
          "SELECT skill_id AS skillId, name, description, git_commit AS gitCommit, tree_sha256 AS treeSha256, origin, pinned_at AS pinnedAt FROM bot_skill_catalog WHERE bot_id = ? ORDER BY skill_id ASC LIMIT 256",
        )
        .all(botId);
      return c.json({ skills });
    })
    .get("/:botId/playbooks", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.db) return c.json({ playbooks: [] });
      const botId = c.req.param("botId");
      const playbooks = deps.db
        .prepare(
          "SELECT playbook_id AS playbookId, name, revision, status, updated_at AS updatedAt FROM bot_playbooks WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 100",
        )
        .all(botId);
      return c.json({ playbooks });
    })
    .post("/packs/commit", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as Record<string, unknown> | null;
      if (!rawBody || typeof rawBody !== "object") {
        return c.json({ error: { code: "invalid_request", message: "JSON body required" } }, 400);
      }
      const parsed = CommitInstallRequestSchema.safeParse({
        ...rawBody,
        ownerId: actor.id,
      });
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_commit_request",
              message: parsed.error.issues[0]?.message ?? "Invalid pack commit payload",
            },
          },
          400,
        );
      }
      const db = deps.db;
      const scenarioStore = new ScenarioStore(db, { skipSchemaInit: true });
      const botStore = new BotStore(db);
      const importer = new ScenarioImporter({
        db,
        store: scenarioStore,
        approvals: {
          consume(req) {
            const res = consumeApprovalRecord(db, {
              approvalId: req.approvalId,
              botId: req.botId,
              payloadSha256: req.payloadSha256,
              policyEpoch: req.policyEpoch,
              nowMs: req.nowMs,
            });
            return res.consumed ? { ok: true } : { ok: false, code: res.reason };
          },
        },
        provision: {
          provisionFromPack(req) {
            const packRec = scenarioStore.getPackBySha256(req.packSha256);
            if (!packRec) {
              throw new Error(`Scenario pack not found: ${req.packSha256}`);
            }
            const botId = `bot_${randomUUID().slice(0, 12)}`;
            const bindingId = `bind_${botId}`;
            botStore.upsertProviderBinding({
              bindingId,
              harness: "claude-code",
              model: "claude-sonnet-4-6",
              authMode: "host_cli_login",
              vaultRef: null,
              endpoint: null,
            });
            const slugBase = packRec.pack.packId.slice(0, 24).replace(/[^a-z0-9-]/gi, "-");
            const uniqueSlug = `${slugBase}-${botId.slice(-6)}`.toLowerCase();
            const soulSha256 = createHash("sha256")
              .update(packRec.pack.instructionsMd || packRec.pack.title, "utf8")
              .digest("hex");
            const created = botStore.createBot({
              botId,
              slug: uniqueSlug,
              displayName: packRec.pack.title.slice(0, 64),
              kind: "specialist",
              role: packRec.pack.category,
              soulSha256,
              autonomyLevel: 0,
              execTier: 1,
              bindingId,
            });
            return { botId: created.bot.botId, replayed: false };
          },
          listConnectorSlots() {
            const rows = db
              .prepare("SELECT DISTINCT kind FROM bot_connections WHERE state = 'active'")
              .all() as unknown as Array<{ readonly kind: string }>;
            return rows.map((row) => ({ slot: row.kind, credentialed: true }));
          },
        },
        estop: { isEstopped: () => isEstopActive(db) },
        clock: { nowMs: () => Date.now() },
      });
      const result = importer.commitInstall(parsed.data);
      if (result.status === "rejected") {
        const status = result.code === "E_INTENT_NOT_FOUND" ? 404 : 409;
        return c.json(
          { error: { code: result.code, message: `Pack commit rejected: ${result.code}` } },
          status,
        );
      }
      return c.json(result);
    })
    .post("/:botId/skills/:skillId/approve-script", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const body = (await c.req.json().catch(() => null)) as {
        relPath?: string;
        approvalId?: string;
      } | null;
      if (
        !body ||
        typeof body.relPath !== "string" ||
        typeof body.approvalId !== "string" ||
        !body.approvalId.trim()
      ) {
        return c.json(
          { error: { code: "invalid_request", message: "relPath and approvalId are required" } },
          400,
        );
      }
      let normalizedRelPath: string;
      try {
        normalizedRelPath = normalizeSkillRelPath(body.relPath);
      } catch {
        return c.json(
          { error: { code: "invalid_script_path", message: "Invalid or escaping script path" } },
          400,
        );
      }
      if (!normalizedRelPath.startsWith("scripts/")) {
        return c.json(
          { error: { code: "invalid_script_path", message: "relPath must start with scripts/" } },
          400,
        );
      }
      const botId = c.req.param("botId");
      const skillId = c.req.param("skillId");
      const skillStore = new SkillCatalogStore(deps.db, { skipSchemaInit: true });
      const skill = skillStore.getSkill(botId, skillId);
      if (!skill) {
        return c.json(
          { error: { code: "skill_not_found", message: "Pinned skill not found" } },
          404,
        );
      }
      const entry = skill.manifest.find(
        (m) => m.relPath === normalizedRelPath && m.role === "script",
      );
      if (!entry) {
        return c.json(
          {
            error: {
              code: "script_not_in_manifest",
              message: "Script not found in pinned skill manifest",
            },
          },
          404,
        );
      }
      const approval = skillStore.recordScriptApproval({
        botId,
        skillId,
        relPath: normalizedRelPath,
        treeSha256: skill.treeSha256,
        scriptSha256: entry.sha256,
        approvalId: body.approvalId.trim(),
        approvedAt: Date.now(),
      });
      return c.json({ approved: true as const, approval });
    })
    .post("/:botId/worktrees/:worktreeId/force-delete", (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const worktreeId = c.req.param("worktreeId");
      const store = new WorktreeStore(deps.db);
      const existing = store.getWorktree(worktreeId);
      if (!existing || existing.botId !== botId) {
        return c.json(
          { error: { code: "worktree_not_found", message: "Worktree not found" } },
          404,
        );
      }
      if (existing.status === "RELEASED") {
        return c.json(
          { error: { code: "worktree_already_retired", message: "Worktree is already retired" } },
          409,
        );
      }
      try {
        if (existing.status !== "RELEASING") {
          store.transitionWorktreeStatus(worktreeId, [existing.status], "RELEASING");
        }
        const tombstone = store.retireWorktree(worktreeId, "owner_force_delete");
        return c.json({ retired: true as const, worktreeId, tombstone });
      } catch (err) {
        if (err instanceof WorktreeStoreError) {
          return c.json({ error: { code: err.code, message: err.message } }, 409);
        }
        throw err;
      }
    });
}
