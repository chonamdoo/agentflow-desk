import {
  ConflictDecision,
  messageFrom,
  ProviderId,
  ReasoningEffort,
  SessionStatus,
  StartedBy,
  StartSessionRequest,
  WorkKey,
} from "@codeden/contracts";
import { z } from "zod";
import { findAfProject, isSessionCardCancelled, startAfPmCard } from "../../../af/pm-af";
import { badRequest, conflict } from "../../../services/errors";
import { defineTool } from "../../define";
import { agentSessionOf, compactSession, compactWork, projectFor } from "../shared/helpers";
import { describeProviderParam, fallbackProvider } from "../shared/provider-choices";
import { assertMayStartOnIssues, issuesNamed } from "./issue-trust";

const ENDED = new Set(["completed", "failed", "stopped"]);

/** `list_sessions` (§8.4, always loaded): the project's agent sessions. */
export const listSessions = defineTool({
  name: "list_sessions",
  description:
    "List this project's agent sessions, newest first, with work key, purpose, status, progress and result. Filter by status, workKey or who started them. Ended sessions (completed, failed, stopped) are left out unless includeEnded is true or you filter by status.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({
    status: z.array(SessionStatus).optional(),
    workKey: z.string().min(1).optional(),
    startedBy: StartedBy.shape.kind.optional(),
    includeEnded: z.boolean().optional(),
    limit: z.int().min(1).max(100).optional(),
  }),
  handler: async (input, { services, projectId }) => {
    const list = services.sessionRepo
      .list({ projectId, role: "agent", workKey: input.workKey, status: input.status })
      .filter((s) => !input.startedBy || s.startedBy.kind === input.startedBy)
      .filter((s) => input.status || input.includeEnded || !ENDED.has(s.status))
      .slice(0, input.limit ?? 20);
    return { count: list.length, sessions: list.map(compactSession) };
  },
});

/** `start_session` (§8.2, §8.4): start an agent session, with the conflict check built in. */
export const startSession = defineTool({
  name: "start_session",
  description:
    "Start an agent session in its own worktree to do one piece of work. Always pass a workKey (issue:<n>, pr:<n>, automation:<name> or request:<slug>) and a one-line purpose; add scope (paths or area) when known. For an issue whose author isn't trusted (not a trusted author, not AgentFlow's GitHub account, no write access), it starts only in a turn the user's own message started; otherwise it is refused and you put the issue in the user's inbox with report_triage (decision 'ready'). If matching work is already running or queued, nothing starts and the result is 'conflict' with the existing work: choose the resolution yourself and call again with conflict = {resolution: 'wait'} (queue behind it), {resolution: 'skip'} (it is the same work), {resolution: 'join', sessionId} (send the prompt to the existing session) or {resolution: 'force', reason}.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  // The loaded providers and whether each is ready, as of this listing.
  describeInput: describeProviderParam(
    "provider",
    "Leave it out to use the project's default provider when it is ready, else the default provider for agents in Settings when it is ready (when that is auto, the first ready provider in a fixed order); when none of them is ready, the call is refused with this list.",
    "An id that isn't loaded is refused while the runner is connected. A provider you name isn't checked for readiness: on one that isn't ready the session is created and then fails to start or fails its first turn, so pick one that is ready.",
  ),
  input: z.object({
    prompt: z
      .string()
      .min(1)
      .max(50_000)
      .describe(
        "The brief for the agent: goal, context, acceptance criteria, and the decisions you already made (defaults, scope, whether to open a pull request), so the agent doesn't have to ask",
      ),
    purpose: z.string().trim().min(1).max(300),
    workKey: WorkKey.optional(),
    scope: z
      .object({ paths: z.array(z.string()).optional(), area: z.string().optional() })
      .optional(),
    title: z.string().trim().min(1).max(200).optional(),
    issueNumber: z.int().positive().optional(),
    card: z.string().min(1).max(64).optional(),
    origin: z.string().min(1).max(200).optional(),
    request_id: z.string().min(1).optional(),
    composition: z.string().min(1).optional(),
    route: z.string().min(1).optional(),
    flow: z.string().min(1).optional(),
    reason: z.string().min(1).optional(),
    spec: z.string().min(1).optional(),
    profile: z.string().min(1).optional(),
    provider: ProviderId.optional(),
    model: z.string().min(1).optional(),
    effort: ReasoningEffort.optional(),
    workKind: z
      .enum(["coding", "research"])
      .optional()
      .describe(
        "Work classification (default 'coding'): use 'coding' for actual code modifications, bugfixes, features, or PRs; use 'research' for read-only investigation, feasibility checks, or non-coding analysis (skipped on af projects—inspect read-only directly or delegate via list_bots / dispatch_bot).",
      ),
    conflict: ConflictDecision.optional(),
    reportTo: z
      .enum(["orchestrator"])
      .optional()
      .describe(
        "'orchestrator' when the orchestrator passed this work on: its finish or failure also reaches the orchestrator, so it can tell the user",
      ),
  }),
  handler: async (input, { services, projectId, sessionId, caller }) => {
    const project = projectFor(services, projectId);
    await assertMayStartOnIssues(services, { caller, sessionId }, project, issuesNamed(input));
    const afProject = findAfProject(services.projectionDb, project);
    if (afProject) {
      if (input.workKind === "research") {
        return {
          status: "skipped_non_coding",
          workKind: "research",
          reason: "af_coding_only",
          message:
            "Non-coding research/investigation does not start an af coding workflow; inspect read-only directly or delegate via list_bots / dispatch_bot.",
        };
      }
      if (input.model !== undefined || input.effort !== undefined) {
        throw badRequest(
          "Direct model and effort overrides are not supported on af-managed projects; configure a preset in presets.json and pass its name as provider instead.",
          "af_preset_required",
        );
      }
      const afHostId = services.afHostId;
      return startAfPmCard({
        projectionDb: services.projectionDb,
        afInvoker: services.afInvoker,
        afHostId: afHostId ? async () => afHostId() : undefined,
        homeDir: services.paths.home,
        canPmStartCard: (id) => services.orchestration.canPmStartCard(id),
        afProject,
        project,
        sessionId,
        input,
        onPostSettleFailure: (failure) => {
          services.orchestration.notify(
            {
              id: `af.start.failed:${failure.requestId}`,
              type: "factory.update",
              projectId: project.id,
              target: "pm",
              sessionId: sessionId ?? null,
              title: `af start failed (${failure.reason})`,
              data: {
                event: "failed",
                text: `af start failed after requested receipt (${failure.reason}, exit=${failure.code ?? "error"}): ${failure.message}`,
                itemIds: [],
              },
            },
            false,
          );
        },
      });
    }
    // `auto` names none, as for the session service. Joining or skipping starts nothing, so it
    // needs no provider.
    const named = input.provider === "auto" ? undefined : input.provider;
    const startsNothing =
      input.conflict?.resolution === "join" || input.conflict?.resolution === "skip";
    const provider =
      named ?? (startsNothing ? undefined : await fallbackProvider(services, project));
    const issue =
      input.issueNumber && project.kind === "github"
        ? {
            number: input.issueNumber,
            url: `https://github.com/${project.github.owner}/${project.github.repo}/issues/${input.issueNumber}`,
          }
        : undefined;
    const req = StartSessionRequest.parse({
      projectId,
      role: "agent",
      provider,
      model: input.model,
      effort: input.effort,
      purpose: input.purpose,
      workKey: input.workKey ?? (input.issueNumber ? `issue:${input.issueNumber}` : undefined),
      scope: input.scope,
      title: input.title,
      issue,
      startedBy: { kind: "pm", id: sessionId ?? undefined, reportTo: input.reportTo },
      parentSessionId: sessionId ?? undefined,
      // The brief is the session's first message: no sender line, but the transcript shows
      // it as the PM's.
      input: { text: input.prompt, from: "pm" },
      conflict: input.conflict,
    });
    const result = await services.sessions.start(req);
    switch (result.status) {
      case "started":
        return { status: "started", sessionId: result.sessionId };
      case "queued":
        return { status: "queued", sessionId: result.sessionId, behind: result.behind };
      case "skipped":
        return { status: "skipped", message: "Nothing was started." };
      case "joined":
        return {
          status: "joined",
          sessionId: result.sessionId,
          message: "Sent to the existing session.",
        };
      case "conflict":
        return {
          status: "conflict",
          message:
            "Matching work is already running or queued; nothing was started. Choose a resolution yourself and call start_session again with it: wait (queue behind it), skip (it is the same work), join with sessionId (it adds to that work) or force with a reason. Then say in one line what you chose.",
          existing: result.existing.map(compactWork),
        };
    }
  },
});

/** `message_session` (§8.2): follow up with one of the project's agents. */
export const messageSession = defineTool({
  name: "message_session",
  description:
    "Send a message to one of this project's agent sessions (follow-up, correction, answer). Queued while it is busy unless whenBusy is 'steer' (inject into the running turn).",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({
    sessionId: z.string().min(1),
    text: z.string().min(1).max(50_000),
    whenBusy: z.enum(["queue", "steer"]).optional(),
  }),
  handler: async ({ sessionId, text, whenBusy }, { services, projectId }) => {
    const session = agentSessionOf(services, sessionId, projectId);
    if (isSessionCardCancelled(services.projectionDb, session)) {
      throw conflict("Cannot message worker for cancelled card (409)", "card_cancelled");
    }
    const res = await services.sessions.send(
      session.id,
      {
        input: messageFrom("pm", text),
        whenBusy: whenBusy ?? "queue",
      },
      "pm",
    );
    return `Message ${res.status}.`;
  },
});
