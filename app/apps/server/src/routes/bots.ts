import { createHash, randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  CommitInstallRequestSchema,
  ImportBundleFileSchema,
  ImportFormatSchema,
} from "@codeden/contracts/bots";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { TakeoverTransitionError } from "../bots/computer/takeover-fsm";
import { approveRequestRecord, consumeApprovalRecord } from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import { BotStoreError } from "../bots/core/bot-validation";
import { type ActionRiskClass, ActionTicketSchema } from "../bots/omnichannel/omnichannel-tickets";
import type { BotPlatformWiring } from "../bots/p45-wiring/adapters";
import type { P45RunDriver } from "../bots/p45-wiring/run-driver";
import { runInSavepointTx } from "../bots/runtime/run-fsm";
import { ProgressiveSkillLoader } from "../bots/scenarios/progressive-skill-loader";
import {
  approveOwnerInstallApproval,
  consumeOwnerInstallApproval,
  createOwnerInstallApproval,
  ScenarioImporter,
} from "../bots/scenarios/scenario-importer";
import { ScenarioStore } from "../bots/scenarios/scenario-store";
import { SkillCatalogStore } from "../bots/scenarios/skill-catalog-store";
import {
  type BotWorktreeManager,
  BotWorktreeManagerError,
} from "../bots/worktrees/bot-worktree-manager";
import { WorktreeStore, WorktreeStoreError } from "../bots/worktrees/worktree-store";

export interface BotRouteActor {
  readonly kind: "desktop_owner" | "mobile_owner";
  readonly id: string;
}

export interface BotsRoutesDeps {
  readonly db?: DatabaseSync;
  readonly runDriver?: P45RunDriver;
  readonly botPlatform?: BotPlatformWiring;
  readonly worktreeManager?: BotWorktreeManager;
  readonly resolveActor: (c: Context) => BotRouteActor | undefined;
}

const PreviewInstallBodySchema = z.object({
  format: ImportFormatSchema,
  files: z.array(ImportBundleFileSchema).min(1),
  gitCommit: z.string().optional(),
});

const CreateInstallApprovalBodySchema = z.object({
  intentId: z.string().trim().min(1).max(128),
  payloadSha256: z.string().regex(/^[0-9a-f]{64}$/),
  approvalId: z.string().trim().min(1).max(128).optional(),
  policyEpoch: z.number().int().min(1).optional(),
  ttlMs: z.number().int().min(1_000).max(3_600_000).optional(),
});

class TicketDispatchRollbackError extends Error {
  readonly status: 403 | 404 | 409;
  readonly code: string;

  constructor(status: 403 | 404 | 409, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

function isTicketRiskCompatibleWithActionClass(
  riskClass: ActionRiskClass | undefined,
  actionClass: string,
  reversible: number,
  tainted: number,
): boolean {
  if (!riskClass) return false;
  if (riskClass === actionClass) return true;
  if (riskClass === "read") {
    return (
      actionClass === "read_local" ||
      actionClass === "read_remote_verified" ||
      actionClass === "read_remote"
    );
  }
  if (riskClass === "reversible_l2") {
    return (
      reversible === 1 &&
      tainted === 0 &&
      (actionClass === "draft_local" || actionClass === "write_scoped")
    );
  }
  if (riskClass === "signoff") return actionClass === "deliverable_signoff";
  if (riskClass === "governance") {
    return actionClass === "resume_run" || actionClass === "bot_contact";
  }
  if (riskClass === "af_delegate_tainted") return actionClass === "af_delegate";
  return false;
}

const HandbackObservationSchema = z.object({
  url: z.string().trim().min(1).max(2048),
  title: z.string().max(512).optional(),
  bodyText: z.string().max(4096).optional(),
  httpStatus: z.number().int().min(100).max(599).optional(),
});

const TicketDispatchBodySchema = z.discriminatedUnion("kind", [
  z.object({
    kind: z.literal("control"),
    action: z.enum(["take_control", "hand_back", "recover_autonomous"]),
    site: z.string().trim().min(1).max(255).optional(),
  }),
  z.object({
    kind: z.literal("verify_handback"),
    observation: HandbackObservationSchema,
    pinnedOrigins: z.array(z.string().trim().min(1).max(512)).min(1).max(32),
    requireExplicitMaskRegistration: z.boolean().optional(),
  }),
  z.object({
    kind: z.literal("ticket"),
    ticket: ActionTicketSchema,
  }),
]);

const WorkspaceScanBodySchema = z.object({
  workspaceRoot: z.string().trim().min(1).max(1024),
  forbiddenCodingRoots: z.array(z.string().trim().min(1)).optional(),
  maxDepth: z.number().int().min(1).max(32).optional(),
});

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

  const buildImporter = (
    db: DatabaseSync,
    explicitBindingId: string | null = null,
  ): ScenarioImporter => {
    const scenarioStore = new ScenarioStore(db, { skipSchemaInit: true });
    const botStore = new BotStore(db, { skipSchemaInit: true });
    return new ScenarioImporter({
      db,
      store: scenarioStore,
      approvals: {
        consume(req) {
          if (req.botId.startsWith("install:")) {
            return consumeOwnerInstallApproval(db, {
              approvalId: req.approvalId,
              ownerId: req.ownerId,
              intentId: req.runId,
              payloadSha256: req.payloadSha256,
              policyEpoch: req.policyEpoch,
              nowMs: req.nowMs,
            });
          }
          if (deps.botPlatform?.ports.approvals) {
            return deps.botPlatform.ports.approvals.consume(req);
          }
          const res = consumeApprovalRecord(db, {
            approvalId: req.approvalId,
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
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
            bindingId: explicitBindingId,
          });
          return { botId: created.bot.botId, replayed: false };
        },
        listConnectorSlots() {
          const rows = db
            .prepare("SELECT DISTINCT connector_id, vault_ref FROM bot_connections")
            .all() as unknown as Array<{
            readonly connector_id: string;
            readonly vault_ref: string | null;
          }>;
          return rows.map((row) => ({
            slot: row.connector_id,
            credentialed: row.vault_ref !== null,
          }));
        },
      },
      estop: deps.botPlatform?.ports.estop ?? { isEstopped: () => isEstopActive(db) },
      clock: { nowMs: () => Date.now() },
      secretScanner: deps.botPlatform?.ports.secrets,
    });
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
        arbiterOwner: deps.botPlatform?.arbiter.getOwner() ?? null,
        takeoverState: deps.botPlatform?.takeover.getState() ?? null,
        activeBrokerGrants: deps.botPlatform?.credentialBroker.activeGrantCount() ?? 0,
        afBridgeReady: Boolean(deps.botPlatform?.afBridge),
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
      const nowMs = Date.now();
      const rows = deps.db
        .prepare(
          "SELECT page_id AS pageId, bot_id AS botId, owner_id AS ownerId, title, source_kind AS sourceKind, current_version AS currentVersion, approved_version AS approvedVersion, visibility, allowed_readers_json AS allowedReadersJson, expires_at AS expiresAt, revoked_at AS revokedAt, updated_at AS updatedAt FROM bot_pages WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 50",
        )
        .all(botId) as unknown as Array<{
        readonly pageId: string;
        readonly botId: string;
        readonly ownerId: string;
        readonly title: string;
        readonly sourceKind: string;
        readonly currentVersion: number;
        readonly approvedVersion: number | null;
        readonly visibility: string;
        readonly allowedReadersJson: string;
        readonly expiresAt: number | null;
        readonly revokedAt: number | null;
        readonly updatedAt: number;
      }>;
      const pages = rows
        .filter((row) => {
          if (row.ownerId === actor.id) return true;
          if (row.visibility === "private") return false;
          if (row.revokedAt !== null) return false;
          if (row.expiresAt !== null && row.expiresAt <= nowMs) return false;
          if (row.visibility === "link") return true;
          if (row.visibility === "people") {
            try {
              const readers = JSON.parse(row.allowedReadersJson) as unknown;
              return Array.isArray(readers) && readers.includes(actor.id);
            } catch {
              return false;
            }
          }
          return false;
        })
        .map((row) => ({
          pageId: row.pageId,
          botId: row.botId,
          title: row.title,
          sourceKind: row.sourceKind,
          currentVersion: row.currentVersion,
          approvedVersion: row.approvedVersion,
          visibility: row.visibility,
          updatedAt: row.updatedAt,
        }));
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
    .post("/packs/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PreviewInstallBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_preview_request",
              message: parsed.error.issues[0]?.message ?? "Invalid pack preview payload",
            },
          },
          400,
        );
      }
      const importer = buildImporter(deps.db);
      const preview = importer.previewInstall({
        ownerId: actor.id,
        format: parsed.data.format,
        files: parsed.data.files,
        gitCommit: parsed.data.gitCommit,
      });
      return c.json(preview);
    })
    .post("/packs/install-approvals", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Pack install approval blocked while estop is active",
            },
          },
          409,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateInstallApprovalBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_install_approval_request",
              message: parsed.error.issues[0]?.message ?? "Invalid install approval payload",
            },
          },
          400,
        );
      }
      const approval = createOwnerInstallApproval(deps.db, {
        ownerId: actor.id,
        intentId: parsed.data.intentId,
        payloadSha256: parsed.data.payloadSha256,
        approvalId: parsed.data.approvalId,
        policyEpoch: parsed.data.policyEpoch,
        ttlMs: parsed.data.ttlMs,
        nowMs: Date.now(),
      });
      return c.json({ approval }, 201);
    })
    .post("/packs/install-approvals/:approvalId/approve", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Pack install approval blocked while estop is active",
            },
          },
          409,
        );
      }
      const approvalId = c.req.param("approvalId");
      const approved = approveOwnerInstallApproval(deps.db, {
        approvalId,
        ownerId: actor.id,
        approvedBy: actor.id,
        channel: "desktop",
        nowMs: Date.now(),
      });
      if (!approved) {
        return c.json(
          {
            error: {
              code: "approval_not_approvable",
              message: "Install approval not found, expired, or already processed",
            },
          },
          409,
        );
      }
      return c.json({ approved: true as const, approvalId });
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
      const { bindingId: rawBindingId, ...commitBody } = rawBody;
      const explicitBindingId =
        typeof rawBindingId === "string" && rawBindingId.trim().length > 0
          ? rawBindingId.trim()
          : null;
      const parsed = CommitInstallRequestSchema.safeParse({
        ...commitBody,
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
      const importer = buildImporter(deps.db, explicitBindingId);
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
        runId?: string;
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
      const botId = c.req.param("botId");
      const skillId = c.req.param("skillId");
      const db = deps.db;
      const botRow = db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as
        | { policy_epoch?: number }
        | undefined;
      if (!botRow || typeof botRow.policy_epoch !== "number") {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const skillLoader =
        deps.runDriver?.getSkillLoader() ??
        new ProgressiveSkillLoader({
          store: new SkillCatalogStore(db, { skipSchemaInit: true }),
          fs: {
            resolveSkillRoot: () => null,
            verifyTree: () => ({ ok: false, reason: "skill_fs_unconfigured" }),
            readFileNoFollow: () => ({ ok: false, code: "not_found" }),
          },
          scratchRoot: join(tmpdir(), "afdesk-skill-scratch"),
          approvals: deps.botPlatform?.ports.approvals ?? {
            consume(req) {
              const res = consumeApprovalRecord(db, {
                approvalId: req.approvalId,
                botId: req.botId,
                runId: req.runId,
                actionClass: req.actionClass,
                payloadSha256: req.payloadSha256,
                policyEpoch: req.policyEpoch,
                nowMs: req.nowMs,
              });
              return res.consumed ? { ok: true } : { ok: false, code: res.reason };
            },
          },
          policy: deps.botPlatform?.ports.policy ?? {
            decide: (req) => ({
              verdict: "deny",
              policyEpoch: req.policyEpoch,
              reason: "unconfigured",
            }),
          },
          jail: {
            run: async () => ({ exitCode: 1, stdoutRef: "", closed: true, timedOut: false }),
          },
          estop: deps.botPlatform?.ports.estop ?? { isEstopped: () => isEstopActive(db) },
          clock: { nowMs: () => Date.now() },
        });

      const res = skillLoader.approveSkillScript({
        ownerId: actor.id,
        botId,
        runId: body.runId?.trim() || `skill-approve:${botId}:${skillId}`,
        skillId,
        relPath: body.relPath,
        approvalId: body.approvalId.trim(),
        policyEpoch: botRow.policy_epoch,
      });
      if (!res.ok) {
        const status =
          res.code === "E_SCRIPT_OUTSIDE_SCRIPTS_DIR"
            ? 400
            : res.code === "E_SKILL_NOT_PINNED" || res.code === "E_SCRIPT_NOT_IN_MANIFEST"
              ? 404
              : res.code === "E_ESTOP"
                ? 409
                : 403;
        return c.json(
          { error: { code: res.code, message: `Script approval rejected: ${res.code}` } },
          status,
        );
      }
      return c.json({
        approved: true as const,
        botId,
        skillId,
        relPath: body.relPath,
        scriptSha256: res.scriptSha256,
      });
    })
    .post("/:botId/worktrees/:worktreeId/force-delete", async (c) => {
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
        if (deps.worktreeManager) {
          const outcome = await deps.worktreeManager.retireInspectionWorktree(
            worktreeId,
            "owner_force_delete",
          );
          if (!outcome.retired) {
            return c.json(
              {
                error: {
                  code: "worktree_quarantined",
                  message: "Worktree cleanup blocked and quarantined",
                },
                inspection: outcome.inspection,
              },
              409,
            );
          }
          return c.json({
            retired: true as const,
            worktreeId,
            tombstone: outcome.tombstone,
            inspection: outcome.inspection,
          });
        }
        if (existing.status !== "RELEASING") {
          store.transitionWorktreeStatus(worktreeId, [existing.status], "RELEASING");
        }
        const tombstone = store.retireWorktree(worktreeId, "owner_force_delete");
        return c.json({ retired: true as const, worktreeId, tombstone });
      } catch (err) {
        if (err instanceof WorktreeStoreError || err instanceof BotWorktreeManagerError) {
          const status = err.code === "E_WORKTREE_NOT_FOUND" ? 404 : 409;
          return c.json({ error: { code: err.code, message: err.message } }, status);
        }
        throw err;
      }
    })
    .post("/tickets/dispatch", async (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = TicketDispatchBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_ticket_dispatch",
              message: parsed.error.issues[0]?.message ?? "Invalid ticket dispatch payload",
            },
          },
          400,
        );
      }
      if (parsed.data.kind === "control" || parsed.data.kind === "verify_handback") {
        if (actor.kind !== "desktop_owner") {
          return c.json(
            {
              error: {
                code: "desktop_owner_required",
                message: "Control handoff requires desktop owner",
              },
            },
            403,
          );
        }
        if (deps.db && isEstopActive(deps.db)) {
          return c.json(
            {
              error: { code: "E_ESTOP", message: "Control handoff blocked while estop is active" },
            },
            409,
          );
        }
        try {
          if (parsed.data.kind === "verify_handback") {
            const verified = deps.botPlatform.takeover.completeHandbackVerification({
              observation: parsed.data.observation,
              pinnedOrigins: parsed.data.pinnedOrigins,
              requireExplicitMaskRegistration: parsed.data.requireExplicitMaskRegistration,
            });
            return c.json({
              dispatched: true as const,
              kind: "verify_handback" as const,
              verified,
              arbiterOwner: deps.botPlatform.arbiter.getOwner(),
              takeoverState: deps.botPlatform.takeover.getState(),
            });
          }
          if (parsed.data.action === "take_control") {
            deps.botPlatform.takeover.humanTake({
              source: "desktop_local",
              site: parsed.data.site,
            });
          } else if (parsed.data.action === "recover_autonomous") {
            deps.botPlatform.takeover.recoverToAutonomous({ persistedEstopped: false });
          } else {
            deps.botPlatform.takeover.humanHandback();
          }
          return c.json({
            dispatched: true as const,
            kind: "control" as const,
            action: parsed.data.action,
            arbiterOwner: deps.botPlatform.arbiter.getOwner(),
            takeoverState: deps.botPlatform.takeover.getState(),
          });
        } catch (err) {
          if (err instanceof TakeoverTransitionError) {
            return c.json({ error: { code: err.code, message: err.message } }, 409);
          }
          throw err;
        }
      }

      const botPlatform = deps.botPlatform;
      const ticket = parsed.data.ticket;
      const channel = actor.kind === "desktop_owner" ? "desktop" : "mobile";
      const approvalBefore = botPlatform.ticketStore.getApproval(ticket.approvalId);
      const hasTable = (db: DatabaseSync, tableName: string): boolean =>
        Boolean(
          db
            .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
            .get(tableName),
        );

      const executeTicketDispatch = () => {
        const consumed = botPlatform.ticketStore.consumeTicket(ticket, {
          channel,
          deviceBinding: actor.id,
          paired: true,
          biometricVerified: false,
        });
        if (!consumed.ok) {
          return { consumed, domainEffect: null as string | null };
        }
        const approvalId = consumed.approvalId ?? ticket.approvalId;
        const cardId = consumed.cardId ?? ticket.cardId;
        const botId = consumed.botId ?? ticket.botId;
        const nowMs = Date.now();
        let domainEffect = "none";
        if (deps.db) {
          const db = deps.db;
          const isEstopTicket =
            approvalBefore?.riskClass === "estop_engage" || cardId.startsWith("estop:");
          if (isEstopTicket) {
            if (hasTable(db, "desk_flags")) {
              db.prepare(
                `INSERT INTO desk_flags (key, value, updated_at)
                 VALUES ('estop', '1', ?)
                 ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = excluded.updated_at`,
              ).run(nowMs);
            }
            if (botPlatform.takeover.getState() !== "ESTOPPED") {
              botPlatform.takeover.estop();
            }
            botPlatform.ticketStore.voidAllPending();
            domainEffect = "estop_engaged";
          } else if (consumed.action === "approve" || consumed.action === "signoff") {
            if (hasTable(db, "bot_approvals")) {
              const approvalRow = db
                .prepare(
                  `SELECT approval_id, bot_id, action_class, payload_sha256, policy_epoch, reversible, tainted
                     FROM bot_approvals
                    WHERE approval_id = ?`,
                )
                .get(approvalId) as
                | {
                    readonly approval_id: string;
                    readonly bot_id: string;
                    readonly action_class: string;
                    readonly payload_sha256: string;
                    readonly policy_epoch: number;
                    readonly reversible: number;
                    readonly tainted: number;
                  }
                | undefined;
              if (approvalRow) {
                if (
                  approvalRow.bot_id !== botId ||
                  approvalRow.payload_sha256 !== ticket.payloadSha256 ||
                  approvalRow.policy_epoch !== ticket.policyEpoch ||
                  !isTicketRiskCompatibleWithActionClass(
                    approvalBefore?.riskClass,
                    approvalRow.action_class,
                    approvalRow.reversible,
                    approvalRow.tainted,
                  )
                ) {
                  throw new TicketDispatchRollbackError(
                    403,
                    "ticket_approval_mismatch",
                    "ActionTicket binding does not match target bot_approvals record",
                  );
                }
                let approvedRecord: ReturnType<typeof approveRequestRecord>;
                try {
                  approvedRecord = approveRequestRecord(db, approvalId, {
                    approvedBy: actor.id,
                    channel,
                    paired: true,
                    biometricVerified: false,
                    nowMs,
                  });
                } catch (err) {
                  if (err instanceof BotStoreError) {
                    const status =
                      err.code === "channel_requires_biometric" ||
                      err.code === "channel_not_authorized_for_class" ||
                      err.code === "unpaired_guest_sender" ||
                      err.code === "E_CHANNEL_FORBIDDEN" ||
                      err.code === "E_BIOMETRIC_REQUIRED"
                        ? 403
                        : 409;
                    throw new TicketDispatchRollbackError(status, err.code, err.message);
                  }
                  throw err;
                }
                if (!approvedRecord) {
                  throw new TicketDispatchRollbackError(
                    409,
                    "approval_not_approvable",
                    "Approval could not be approved due to bot state, epoch, expiration, or estop",
                  );
                }
                domainEffect = "approval_approved";
              } else {
                domainEffect = "approval_unchanged";
              }
            }
          } else if (consumed.action === "deny" || consumed.action === "skip") {
            if (hasTable(db, "bot_approvals")) {
              const upd = db
                .prepare(
                  `UPDATE bot_approvals
                      SET status = 'denied', approved_by = ?, channel = ?
                    WHERE approval_id = ? AND bot_id = ? AND status = 'pending'`,
                )
                .run(actor.id, channel, approvalId, botId);
              domainEffect = Number(upd.changes) === 1 ? "approval_denied" : "approval_unchanged";
            }
          } else if (consumed.action === "pause_routine" || consumed.action === "run_less_often") {
            let pausedCount = 0;
            if (hasTable(db, "trigger_routine_state")) {
              const upd = db
                .prepare("UPDATE trigger_routine_state SET state = 'paused' WHERE routine_id = ?")
                .run(cardId);
              pausedCount += Number(upd.changes);
            }
            if (hasTable(db, "bot_watch_cursors")) {
              const specific = db
                .prepare(
                  `UPDATE bot_watch_cursors
                      SET watch_disabled = 1, updated_at = ?
                    WHERE bot_id = ? AND (routine_id = ? OR watch_id = ? OR needs_you_card_id = ?)`,
                )
                .run(nowMs, botId, cardId, cardId, cardId);
              pausedCount += Number(specific.changes);
            }
            if (pausedCount === 0) {
              throw new TicketDispatchRollbackError(
                404,
                "routine_not_found",
                "Target routine or watch not found for pause ticket",
              );
            }
            domainEffect = "routine_paused";
          }
        }
        return { consumed, domainEffect };
      };

      let dispatchOutcome: ReturnType<typeof executeTicketDispatch>;
      try {
        dispatchOutcome = deps.db
          ? runInSavepointTx(deps.db, executeTicketDispatch)
          : executeTicketDispatch();
      } catch (err) {
        if (err instanceof TicketDispatchRollbackError) {
          return c.json({ error: { code: err.code, message: err.message } }, err.status);
        }
        throw err;
      }
      const { consumed, domainEffect } = dispatchOutcome;

      if (!consumed.ok) {
        const status =
          consumed.code === "channel_tier_denied" ||
          consumed.code === "biometric_required" ||
          consumed.code === "invalid_mac" ||
          consumed.code === "channel_mismatch" ||
          consumed.code === "device_binding_mismatch"
            ? 403
            : 409;
        return c.json({ error: { code: consumed.code, message: consumed.message } }, status);
      }
      return c.json({
        dispatched: true as const,
        kind: "ticket" as const,
        ticketId: parsed.data.ticket.ticketId,
        cardId: consumed.cardId,
        approvalId: consumed.approvalId,
        action: consumed.action,
        domainEffect,
      });
    })
    .post("/delegations/:delegationId/verify", async (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      if (!deps.botPlatform?.delegationManager) {
        return c.json(
          { error: { code: "af_bridge_unavailable", message: "AF delegation bridge unavailable" } },
          503,
        );
      }
      const delegationId = c.req.param("delegationId");
      try {
        const result = await deps.botPlatform.delegationManager.verifyCompletion(delegationId);
        return c.json(result);
      } catch (err) {
        const message = err instanceof Error ? err.message : "Delegation verification failed";
        if (/not found|unknown(?: or unsubmitted)? delegation/i.test(message)) {
          return c.json({ error: { code: "delegation_not_found", message } }, 404);
        }
        throw err;
      }
    })
    .post("/workspace/scan", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = WorkspaceScanBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_scan_request",
              message: parsed.error.issues[0]?.message ?? "Invalid workspace scan request",
            },
          },
          400,
        );
      }
      const result = await deps.botPlatform.scanWorkspaceNestedRepos(parsed.data);
      return c.json(result);
    });
}
