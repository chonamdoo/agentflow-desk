import type { DatabaseSync } from "node:sqlite";
import { type Context, Hono } from "hono";
import type { P45RunDriver } from "../bots/p45-wiring/run-driver";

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

  return new Hono()
    .get("/status", (c) => {
      const actor = requireActor(c);
      if (!actor) {
        return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
      }
      let estop = false;
      if (deps.db) {
        try {
          const row = deps.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
            | { value?: string }
            | undefined;
          estop = row?.value === "1";
        } catch {
          estop = true;
        }
      }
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
      const body = (await c.req.json().catch(() => null)) as { intentId?: string } | null;
      if (!body || typeof body.intentId !== "string" || !body.intentId.trim()) {
        return c.json({ error: { code: "invalid_intent", message: "intentId is required" } }, 400);
      }
      return c.json({ accepted: true as const, intentId: body.intentId.trim(), actor: actor.id });
    })
    .post("/:botId/skills/:skillId/approve-script", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const body = (await c.req.json().catch(() => null)) as { relPath?: string } | null;
      if (!body || typeof body.relPath !== "string" || !body.relPath.startsWith("scripts/")) {
        return c.json(
          { error: { code: "invalid_script_path", message: "relPath must start with scripts/" } },
          400,
        );
      }
      return c.json({
        accepted: true as const,
        botId: c.req.param("botId"),
        skillId: c.req.param("skillId"),
        relPath: body.relPath,
      });
    })
    .post("/:botId/worktrees/:worktreeId/force-delete", (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      return c.json({
        accepted: true as const,
        botId: c.req.param("botId"),
        worktreeId: c.req.param("worktreeId"),
      });
    });
}
