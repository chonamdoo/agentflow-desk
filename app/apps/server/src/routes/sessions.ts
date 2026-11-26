import {
  ACTIVE_SESSION_STATUSES,
  ArchiveSessionRequest,
  type CompactSessionResponse,
  EditQueuedMessageRequest,
  ForkSessionRequest,
  type ForkSessionResponse,
  HandoffSessionRequest,
  type HandoffSessionResponse,
  isEverydaySession,
  isSideChatSession,
  ListSessionsQuery,
  PromoteSessionRequest,
  type PromoteSessionResponse,
  type QueuedMessageList,
  RespondRequest,
  ReviewSessionRequest,
  type ReviewSessionResponse,
  SendMessageRequest,
  type SessionTranscriptExport,
  StartSessionRequest,
  StartSideChatRequest,
  type StartSideChatResponse,
  SteerRequest,
  ThreadItemsQuery,
  type ToolOutputResponse,
  UpdateSessionRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import { af } from "../af/invoke";
import {
  type AfLegacyRouteGuard,
  DEFAULT_AF_LEGACY_GUARD,
  isPureSlashCommand,
  isSessionTurnActive,
} from "../af/legacy-guard";
import type { ProjectionProjectRecord } from "../af/projection-db";
import { type AfInvokeFn, toAfInvokeFn } from "../af/routes-table";
import { isTailscaleIngress } from "../security";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import type { AppServices } from "../services/container";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import {
  assertNotEverydayGitAction,
  promoteEverydaySession,
} from "../services/everyday/everyday-studio";
import { afProjectView, type PrepareProjectGit } from "../services/projects/af-projects";
import { archivedRoleRefusal, isArchivedRoleSession } from "../services/sessions/archived-role";
import { clientItemRecord } from "../services/sessions/client-items";
import { exportSessionTranscript } from "../services/sessions/transcript-export";
import { jsonBody, queryOf } from "./validate";

/**
 * `/api/sessions`: start (with conflict handling), message, steer, interrupt, compact, respond, stop,
 * fork, handoff, review, export as Markdown, archive (removes the worktree, §9), unarchive and the
 * queued-message tray. `installToken` is hidden from exports wherever it appears.
 */
export function sessionRoutes(
  s: AppServices,
  installToken: string,
  guard?: AfLegacyRouteGuard,
  prepareProjectGit?: PrepareProjectGit,
  afInvoke?: AfInvokeFn,
) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  const invokeAf: AfInvokeFn =
    afInvoke ?? (s.afInvoker ? toAfInvokeFn(s.afInvoker) : (call) => af(call));
  const projectView = () =>
    afProjectView(s.projects.list({ includeArchived: true }), s.projectionDb, s.db, s.store);
  return (
    new Hono()
      .get("/", queryOf(ListSessionsQuery), (c) => {
        const query = c.req.valid("query");
        const view = projectView();
        const ids = query.projectId ? view.storageIds(query.projectId) : undefined;
        return c.json(s.sessionRepo.list(query, ids).map(view.publicSession));
      })
      .post("/", jsonBody(StartSessionRequest), async (c) => {
        const req = c.req.valid("json");
        if (req.input?.text) {
          assertNoPlaintextSecrets({ text: req.input.text });
        }
        let projectPath: string | null = null;
        let projectToMaterialize: ProjectionProjectRecord | undefined;
        if (req.projectId) {
          const view = projectView();
          const af = view.projected(req.projectId);
          if (af) {
            projectPath = af.path;
            const stored = view.storageProject(req.projectId) ?? view.storageProject(af.id);
            req.projectId = stored?.id ?? af.id;
            if (!stored) projectToMaterialize = af;
          } else {
            try {
              projectPath = s.projects.get(req.projectId).path;
            } catch (err) {
              if (!(err instanceof ServiceError && err.status === 404)) throw err;
              projectPath = null;
            }
          }
        }
        afGuard.assertCreateSessionAllowed(req, projectPath);
        if (req.conflict?.resolution === "join") {
          const joinTarget = s.sessionRepo.find(req.conflict.sessionId)?.session;
          if (joinTarget) afGuard.assertAfSessionLive(joinTarget, "messages");
        }
        if (projectToMaterialize) {
          const git = await prepareProjectGit?.(projectToMaterialize);
          const { project, materialize } = projectView().projectForStorage(
            projectToMaterialize.id,
            git,
            (path) => afGuard.assertCreateSessionAllowed(req, path),
          );
          req.projectId = project.id;
          if (materialize) {
            s.store.append([{ type: "project.created", sessionId: null, payload: { project } }]);
          }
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
      .get("/:id", (c) => {
        const detail = s.sessions.detail(c.req.param("id"));
        return c.json({ ...detail, session: projectView().publicSession(detail.session) });
      })
      .patch("/:id", jsonBody(UpdateSessionRequest), async (c) => {
        const session = await s.sessions.update(c.req.param("id"), c.req.valid("json"));
        return c.json(projectView().publicSession(session));
      })
      .post("/:id/messages", jsonBody(SendMessageRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        if (isArchivedRoleSession(session)) throw archivedRoleRefusal(session);
        if (session.archivedAt && s.sessions.isAfSession(session)) {
          throw conflict("Session is archived", "archived_session");
        }
        afGuard.assertAfSessionLive(session, "messages");
        const req = c.req.valid("json");
        assertNoPlaintextSecrets({ text: req.input.text });
        if (session.role === "pm" || session.role === "orchestrator") {
          const woke = await s.orchestration.wakeRole(session.role, session.projectId, {
            kind: "user_message",
            provenance: "user",
            input: req.input,
            whenBusy: req.whenBusy,
          });
          return c.json({
            status:
              woke.status === "steered" ? "steered" : woke.status === "queued" ? "queued" : "sent",
          });
        }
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
        if (isArchivedRoleSession(session)) throw archivedRoleRefusal(session);
        if (session.archivedAt) throw conflict("Session is archived", "archived_session");
        afGuard.assertAfSessionLive(session, "steer");
        const { input } = c.req.valid("json");
        assertNoPlaintextSecrets({ text: input.text });
        if (session.role === "pm" || session.role === "orchestrator") {
          await s.orchestration.wakeRole(session.role, session.projectId, {
            kind: "user_message",
            provenance: "user",
            input,
            whenBusy: "steer",
          });
          return c.json({ ok: true as const });
        }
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
          const completed = await afGuard.abortRun(afRun, session);
          return c.json(projectView().publicSession(s.sessionRepo.get(id)), completed ? 200 : 202);
        }
        const stopped = await s.sessions.stop(id);
        return c.json(projectView().publicSession(stopped));
      })
      // A new session continuing this one's conversation and code (§9); 409 when it can't.
      .post("/:id/fork", jsonBody(ForkSessionRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        assertNotEverydayGitAction(session, "fork");
        afGuard.assertNotAfSession(session, "fork");
        const body: ForkSessionResponse = await s.sessions.fork(id, c.req.valid("json"));
        return c.json(body);
      })
      // A new session, on any provider, with this one's code and a brief of its work (§9).
      .post("/:id/handoff", jsonBody(HandoffSessionRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        assertNotEverydayGitAction(session, "handoff");
        afGuard.assertNotAfSession(session, "handoff");
        const body: HandoffSessionResponse = await s.sessions.handoff(id, c.req.valid("json"));
        return c.json(body);
      })
      // A read-only session, on any provider, that reviews this one's changes (§9).
      .post("/:id/review", jsonBody(ReviewSessionRequest), async (c) => {
        const id = c.req.param("id");
        const session = s.sessionRepo.get(id);
        assertNotEverydayGitAction(session, "review");
        afGuard.assertNotAfSession(session, "review");
        const body: ReviewSessionResponse = await s.sessions.review(id, c.req.valid("json"));
        return c.json(body);
      })
      .post("/:id/side-chat", jsonBody(StartSideChatRequest), async (c) => {
        const id = c.req.param("id");
        const req = c.req.valid("json");
        if (req.question) {
          assertNoPlaintextSecrets({ text: req.question });
        }
        const body: StartSideChatResponse = await s.sessions.sideChat(id, req);
        return c.json(body);
      })
      .post("/:id/promote", jsonBody(PromoteSessionRequest), async (c) => {
        const id = c.req.param("id");
        const req = c.req.valid("json");
        if (isTailscaleIngress(c) && req.target === "project" && req.path !== undefined) {
          return c.json(
            {
              error: {
                code: "mobile_scope_denied",
                message: "Registering a new host project path is restricted to the local machine.",
              },
            },
            403,
          );
        }
        afGuard.assertNotAfSession(s.sessionRepo.get(id), "promote");
        const body: PromoteSessionResponse = await promoteEverydaySession(
          {
            db: s.db,
            sessionRepo: s.sessionRepo,
            projects: s.projects,
            home: s.paths.home,
            afInvoke: invokeAf,
            knownSecrets: [installToken],
          },
          id,
          req,
        );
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
        if (isEverydaySession(session) || isSideChatSession(session)) {
          if (ACTIVE_SESSION_STATUSES.includes(session.status) || session.status === "idle") {
            await s.sessions.stop(id);
          }
          const updated = s.sessionRepo.update(id, (curr) =>
            curr.archivedAt ? curr : { ...curr, archivedAt: new Date().toISOString() },
          );
          return c.json({
            session: projectView().publicSession(updated),
            worktree: { status: "none" as const, message: null },
          });
        }
        const afRun = afGuard.assertAfArchiveAllowed(session);
        if (afRun) {
          await afGuard.closeRun(afRun, session);
          const updated = s.sessionRepo.update(id, (curr) =>
            curr.archivedAt ? curr : { ...curr, archivedAt: new Date().toISOString() },
          );
          return c.json({
            session: projectView().publicSession(updated),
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
        await afGuard.assertAfSendNowAllowed(session);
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
