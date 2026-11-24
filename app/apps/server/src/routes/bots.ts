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
import { consumeApprovalRecord } from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import { ActionTicketSchema } from "../bots/omnichannel/omnichannel-tickets";
import type { BotPlatformWiring } from "../bots/p45-wiring/adapters";
import type { P45RunDriver } from "../bots/p45-wiring/run-driver";
import { ProgressiveSkillLoader } from "../bots/scenarios/progressive-skill-loader";
import { ScenarioImporter } from "../bots/scenarios/scenario-importer";
import { ScenarioStore } from "../bots/scenarios/scenario-store";
import { SkillCatalogStore } from "../bots/scenarios/skill-catalog-store";
import { WorktreeStore, WorktreeStoreError } from "../bots/worktrees/worktree-store";

export interface BotRouteActor {
  readonly kind: "desktop_owner" | "mobile_owner";
  readonly id: string;
}

export interface BotsRoutesDeps {
  readonly db?: DatabaseSync;
  readonly runDriver?: P45RunDriver;
  readonly botPlatform?: BotPlatformWiring;
  readonly resolveActor: (c: Context) => BotRouteActor | undefined;
}

const PreviewInstallBodySchema = z.object({
  format: ImportFormatSchema,
  files: z.array(ImportBundleFileSchema).min(1),
  gitCommit: z.string().optional(),
});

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

  const buildImporter = (db: DatabaseSync): ScenarioImporter => {
    const scenarioStore = new ScenarioStore(db, { skipSchemaInit: true });
    const botStore = new BotStore(db);
    return new ScenarioImporter({
      db,
      store: scenarioStore,
      approvals: deps.botPlatform?.ports.approvals ?? {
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
          const existingBinding = db
            .prepare("SELECT binding_id FROM provider_bindings ORDER BY binding_id ASC LIMIT 1")
            .get() as { binding_id?: string } | undefined;
          let bindingId = existingBinding?.binding_id;
          if (!bindingId) {
            bindingId = `bind_${botId}`;
            botStore.upsertProviderBinding({
              bindingId,
              harness: "claude-code",
              model: "claude-sonnet-4-6",
              authMode: "host_cli_login",
              vaultRef: null,
              endpoint: null,
            });
          }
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
      const importer = buildImporter(deps.db);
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

      const consumed = deps.botPlatform.ticketStore.consumeTicket(parsed.data.ticket, {
        channel: actor.kind === "desktop_owner" ? "desktop" : "mobile",
        deviceBinding: actor.id,
        paired: true,
        biometricVerified: false,
      });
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
