import { basename } from "node:path";
import {
  ArchiveSessionRequest,
  type CompactSessionResponse,
  EditQueuedMessageRequest,
  ForkSessionRequest,
  type ForkSessionResponse,
  HandoffSessionRequest,
  type HandoffSessionResponse,
  ListSessionsQuery,
  Project,
  type QueuedMessageList,
  RespondRequest,
  ReviewSessionRequest,
  type ReviewSessionResponse,
  SendMessageRequest,
  type SessionTranscriptExport,
  StartSessionRequest,
  SteerRequest,
  ThreadItemsQuery,
  type ToolOutputResponse,
  UpdateSessionRequest,
} from "@codeden/contracts";
import { eq } from "drizzle-orm";
import { Hono } from "hono";
import {
  type AfLegacyRouteGuard,
  canonicalPath,
  DEFAULT_AF_LEGACY_GUARD,
  isPureSlashCommand,
  isSessionTurnActive,
} from "../af/legacy-guard";
import { projects } from "../db/schema";
import type { AppServices } from "../services/container";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import { slugify } from "../services/projects/project-service";
import { clientItemRecord } from "../services/sessions/client-items";
import { exportSessionTranscript } from "../services/sessions/transcript-export";
import { jsonBody, queryOf } from "./validate";

/**
 * `/api/sessions`: start (with conflict handling), message, steer, interrupt, compact, respond, stop,
 * fork, handoff, review, export as Markdown, archive (removes the worktree, §9), unarchive and the
 * queued-message tray. `installToken` is hidden from exports wherever it appears.
 */
export function sessionRoutes(s: AppServices, installToken: string, guard?: AfLegacyRouteGuard) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  return (
    new Hono()
      .get("/", queryOf(ListSessionsQuery), (c) => {
        const query = c.req.valid("query");
        let list = s.sessionRepo.list(query);
        const pdb = typeof s.projectionDb === "function" ? s.projectionDb() : s.projectionDb;
        if (pdb) {
          const afProjects = pdb.getProjects();
          const sqliteProjects = s.db.select().from(projects).all();
          const sqliteToAf = new Map<string, string>();
          for (const af of afProjects) {
            const canonAf = canonicalPath(af.path);
            const foundSqlite = sqliteProjects.find((p) =>
              Boolean(p.path && canonicalPath(p.path) === canonAf),
            );
            if (foundSqlite) {
              sqliteToAf.set(foundSqlite.id, af.id);
            }
          }
          if (query.projectId && list.length === 0) {
            for (const [sqId, afId] of sqliteToAf.entries()) {
              if (afId === query.projectId || sqId === query.projectId) {
                list = s.sessionRepo.list({ ...query, projectId: sqId });
                break;
              }
            }
          }
          list = list.map((sess) => {
            if (sess.projectId) {
              const mappedId = sqliteToAf.get(sess.projectId);
              if (mappedId) {
                return { ...sess, projectId: mappedId };
              }
            }
            return sess;
          });
        }
        return c.json(list);
      })
      .post("/", jsonBody(StartSessionRequest), async (c) => {
        const req = c.req.valid("json");
        let projectPath: string | null = null;
        let projectToMaterialize: Project | null = null;
        if (req.projectId) {
          const pdb = typeof s.projectionDb === "function" ? s.projectionDb() : s.projectionDb;
          const afProj = pdb ? pdb.getProjects().find((p) => p.id === req.projectId) : undefined;
          if (afProj) {
            projectPath = afProj.path;
          } else {
            try {
              projectPath = s.projects.get(req.projectId).path;
            } catch (err) {
              if (!(err instanceof ServiceError && err.status === 404)) throw err;
              projectPath = null;
            }
          }
          if (pdb) {
            const row = s.db.select().from(projects).where(eq(projects.id, req.projectId)).get();
            if (!row) {
              const sqliteProjects = s.db.select().from(projects).all();
              const targetPath = projectPath;
              const existingRowByPath = targetPath
                ? sqliteProjects.find((r) =>
                    Boolean(r.path && canonicalPath(r.path) === canonicalPath(targetPath)),
                  )
                : null;
              if (existingRowByPath) {
                req.projectId = existingRowByPath.id;
              } else if (afProj) {
                const name = basename(afProj.path) || afProj.id;
                const now = new Date().toISOString();
                const existingSlugs = new Set(
                  s.db
                    .select({ slug: projects.slug })
                    .from(projects)
                    .all()
                    .map((r) => r.slug),
                );
                let slug = slugify(name);
                if (existingSlugs.has(slug)) {
                  for (let n = 2; ; n++) {
                    const candidate = `${slug.slice(0, 36)}-${n}`;
                    if (!existingSlugs.has(candidate)) {
                      slug = candidate;
                      break;
                    }
                  }
                }
                projectToMaterialize = Project.parse({
                  kind: "local",
                  id: afProj.id,
                  name,
                  slug,
                  path: afProj.path,
                  isGitRepo: true,
                  defaultBranch: "main",
                  defaultProvider: null,
                  defaultModel: null,
                  defaultEffort: null,
                  autonomy: null,
                  timezone: null,
                  archivedAt: null,
                  createdAt: now,
                  updatedAt: now,
                });
                req.projectId = afProj.id;
              }
            }
          }
        }
        afGuard.assertCreateSessionAllowed(req, projectPath);
        if (req.conflict?.resolution === "join") {
          const joinTarget = s.sessionRepo.find(req.conflict.sessionId)?.session;
          if (joinTarget) afGuard.assertAfSessionLive(joinTarget, "messages");
        }
        if (projectToMaterialize) {
          s.store.append([
            {
              type: "project.created",
              sessionId: null,
              payload: { project: projectToMaterialize },
            },
          ]);
        }
        const result = await s.sessions.start(req);
        if (result.status !== "conflict") {
          // A new version of a request that had an open conflict: that conflict is done.
          s.orchestration.conflicts.closeReplaced(req, result);
          return c.json(result, 200);
        }
        // Persist the conflict (inbox item) so it can be resolved later (§8.4); it replaces the
        // open conflict of an earlier version of the same request.
        const record = s.orchestration.conflicts.record(req, result.existing);
        return c.json({ ...result, conflictId: record.id }, 409);
      })
      .get("/:id", (c) => c.json(s.sessions.detail(c.req.param("id"))))
      .patch("/:id", jsonBody(UpdateSessionRequest), async (c) =>
        c.json(await s.sessions.update(c.req.param("id"), c.req.valid("json"))),
      )
      .post("/:id/messages", jsonBody(SendMessageRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        afGuard.assertAfSessionLive(session, "messages");
        const req = c.req.valid("json");
        const effectiveReq =
          afGuard.sessionRun(session) !== null &&
          req.whenBusy === "steer" &&
          isPureSlashCommand(req.input.text)
            ? { ...req, whenBusy: "queue" as const }
            : req;
        return c.json(await s.sessions.send(id, effectiveReq));
      })
      .post("/:id/steer", jsonBody(SteerRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        afGuard.assertAfSessionLive(session, "steer");
        const { input } = c.req.valid("json");
        if (
          afGuard.sessionRun(session) !== null &&
          isPureSlashCommand(input.text) &&
          isSessionTurnActive(session, s.sessions.isDelivering(id))
        ) {
          const sent = await s.sessions.send(id, { input, whenBusy: "queue" });
          return c.json({ ok: true as const, status: sent.status });
        }
        await s.sessions.steer(id, input);
        return c.json({ ok: true as const });
      })
      .post("/:id/interrupt", async (c) => {
        await s.sessions.interrupt(c.req.param("id"));
        return c.json({ ok: true as const });
      })
      // "Compact now": the provider compacts the conversation as a turn of its own; 409 when it can't.
      .post("/:id/compact", async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        afGuard.assertAfSessionLive(session, "compact");
        const body: CompactSessionResponse = await s.sessions.compact(id);
        return c.json(body);
      })
      .post("/:id/respond", jsonBody(RespondRequest), async (c) => {
        await s.sessions.respond(c.req.param("id"), c.req.valid("json"));
        return c.json({ ok: true as const });
      })
      .post("/:id/stop", async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        const afRun = afGuard.sessionRun(session);
        if (afRun) {
          await afGuard.abortRun(afRun, session);
          return c.json(s.sessionRepo.get(id));
        }
        return c.json(await s.sessions.stop(id));
      })
      // A new session continuing this one's conversation and code (§9); 409 when it can't.
      .post("/:id/fork", jsonBody(ForkSessionRequest), async (c) => {
        const id = c.req.param("id");
        afGuard.assertNotAfSession(s.sessionRepo.get(id), "fork");
        const body: ForkSessionResponse = await s.sessions.fork(id, c.req.valid("json"));
        return c.json(body);
      })
      // A new session, on any provider, with this one's code and a brief of its work (§9).
      .post("/:id/handoff", jsonBody(HandoffSessionRequest), async (c) => {
        const id = c.req.param("id");
        afGuard.assertNotAfSession(s.sessionRepo.get(id), "handoff");
        const body: HandoffSessionResponse = await s.sessions.handoff(id, c.req.valid("json"));
        return c.json(body);
      })
      // A read-only session, on any provider, that reviews this one's changes (§9).
      .post("/:id/review", jsonBody(ReviewSessionRequest), async (c) => {
        const id = c.req.param("id");
        afGuard.assertNotAfSession(s.sessionRepo.get(id), "review");
        const body: ReviewSessionResponse = await s.sessions.review(id, c.req.valid("json"));
        return c.json(body);
      })
      // The transcript as Markdown, secrets redacted, to copy or download and share (§13).
      .get("/:id/export", async (c) => {
        const body: SessionTranscriptExport = await exportSessionTranscript(s, c.req.param("id"), {
          knownSecrets: [installToken],
        });
        return c.json(body);
      })
      .post("/:id/archive", jsonBody(ArchiveSessionRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        const afRun = afGuard.assertAfArchiveAllowed(session);
        if (afRun) {
          await afGuard.closeRun(afRun, session);
          const updated = s.sessionRepo.update(id, (curr) =>
            curr.archivedAt ? curr : { ...curr, archivedAt: new Date().toISOString() },
          );
          return c.json({
            session: updated,
            worktree: { status: "none" as const, message: null },
          });
        }
        return c.json(await s.worktreeCleanup.archive(id, c.req.valid("json")));
      })
      .post("/:id/unarchive", (c) => c.json(s.worktreeCleanup.unarchive(c.req.param("id"))))
      // The queued-message tray. Each answers 409 `already_sent` once delivery took the message.
      .get("/:id/queue", (c) => {
        const body: QueuedMessageList = { messages: s.queue.list(c.req.param("id")) };
        return c.json(body);
      })
      .patch("/:id/queue/:messageId", jsonBody(EditQueuedMessageRequest), (c) =>
        c.json(s.queue.edit(c.req.param("id"), c.req.param("messageId"), c.req.valid("json").text)),
      )
      .delete("/:id/queue/:messageId", (c) => {
        s.queue.delete(c.req.param("id"), c.req.param("messageId"));
        return c.json({ ok: true as const });
      })
      .post("/:id/queue/:messageId/send-now", async (c) => {
        const id = c.req.param("id");
        const messageId = c.req.param("messageId");
        const session = s.sessionRepo.get(id);
        afGuard.assertAfSendNowAllowed(session);
        const queued = s.queue.list(id).find((m) => m.id === messageId);
        if (
          afGuard.sessionRun(session) !== null &&
          queued &&
          isPureSlashCommand(queued.input.text) &&
          isSessionTurnActive(session, s.sessions.isDelivering(id))
        ) {
          throw conflict(
            "Pure slash commands stay queued until the active turn finishes",
            "af_slash_command_queued",
          );
        }
        return c.json(await s.queue.sendNow(id, messageId));
      })
      .get("/:id/threads/:threadId/items", queryOf(ThreadItemsQuery), (c) => {
        const id = c.req.param("id");
        s.sessionRepo.get(id);
        const page = s.sessionRepo.threadPage(id, c.req.param("threadId"), c.req.valid("query"));
        return c.json({ ...page, items: page.items.map((r) => clientItemRecord(r, s.artifacts)) });
      })
      .get("/:id/items/:itemId/output", (c) => {
        const record = s.sessionRepo.item(c.req.param("id"), c.req.param("itemId"));
        if (!record) throw notFound("No such item", "item_not_found");
        const { item } = record;
        if (item.kind !== "tool_call") throw badRequest("Only tool calls have output", "no_output");
        const text = item.output?.text ?? "";
        const totalBytes = Buffer.byteLength(text, "utf8");
        const body: ToolOutputResponse = {
          itemId: item.id,
          text,
          totalBytes,
          truncated: item.output?.truncated ?? false,
          outputBytes: Math.max(totalBytes, item.output?.totalBytes ?? totalBytes),
        };
        return c.json(body);
      })
  );
}
