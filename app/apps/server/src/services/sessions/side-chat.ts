import { randomUUID } from "node:crypto";
import {
  isSideChatSession,
  type ProviderInfo,
  type Session,
  type StartSideChatRequest,
  type UserInput,
  type WorkspaceRequest,
} from "@codeden/contracts";
import {
  detectInternalDisclosureQuery,
  INTERNAL_NON_DISCLOSURE_PROMPT_RULE,
} from "../../security/internal-disclosure-guard";
import { badRequest, conflict, notFound } from "../errors";
import type { ProjectService } from "../projects/project-service";
import { type RunnerPort, toServiceError } from "../runner-port";
import { forkPointMissing } from "./fork-turn";
import { clip, handoffTranscript, oneLine } from "./handoff-brief";
import type { SessionRepo, StoredStartMeta } from "./repo";

const BUSY = new Set(["running", "waiting"]);
const NOT_STARTED = new Set(["created", "queued", "starting"]);
const FORK_TIMEOUT_MS = 60_000;
const TITLE_MAX = 80;
const PURPOSE_MAX = 120;
const CONTEXT_MAX_CHARS = 6_000;
const CONTEXT_ITEMS = 40;

export interface SideChatPlan {
  session: Session;
  meta: StoredStartMeta;
  workspace: WorkspaceRequest;
  input?: UserInput;
}

export interface SideChatDeps {
  repo: SessionRepo;
  projects: ProjectService;
  runner: RunnerPort;
}

type ForkTarget =
  | { kind: "whole"; turnId?: string; turnNumber?: number }
  | { kind: "upTo"; turnId: string; turnNumber: number; forkPoint: string }
  | { kind: "fallback"; turnId?: string; turnNumber?: number };

function sideChatTitle(question: string | undefined): string {
  const trimmed = question?.trim();
  if (!trimmed) return "Side chat";
  return clip(oneLine(trimmed), TITLE_MAX);
}

function buildSideChatContext(repo: SessionRepo, source: Session): string {
  const title = oneLine(source.title ?? source.purpose);
  const items = repo.rootItems(
    source,
    ["user_message", "assistant_message", "tool_call"],
    CONTEXT_ITEMS,
  );
  const raw = handoffTranscript(items, source.worktreePath ?? source.cwd).trim();
  const excerpt = raw ? clip(raw, CONTEXT_MAX_CHARS) : "";
  const lines = [
    `You are answering a read-only side chat about another AgentFlow session ("${title}").`,
    "Answer the user's side question directly without modifying files, running mutating commands, or changing git state.",
    "",
    INTERNAL_NON_DISCLOSURE_PROMPT_RULE,
  ];
  if (excerpt) {
    lines.push("", "## Recent context from parent session", "", excerpt);
  }
  return lines.join("\n");
}

function latestCompletedForkTurn(
  repo: SessionRepo,
  source: Session,
): { turnId: string; turnNumber: number; forkPoint: string } | null {
  const rootTurns = repo.rootTurnIds(source);
  for (let i = rootTurns.length - 1; i >= 0; i--) {
    const turnId = rootTurns[i];
    if (!turnId) continue;
    const turn = repo.turn(source.id, turnId);
    if (turn && turn.status === "completed" && turn.forkPoint) {
      return { turnId: turn.id, turnNumber: i + 1, forkPoint: turn.forkPoint };
    }
  }
  return null;
}

function resolveForkTarget(
  repo: SessionRepo,
  source: Session,
  req: StartSideChatRequest,
): ForkTarget {
  if (req.turnId) {
    const turn = repo.turn(source.id, req.turnId);
    if (!turn) throw notFound("The session has no such turn", "turn_not_found");
    if (turn.threadId !== source.rootThreadId) {
      throw badRequest("Only the session's own turns can be forked from", "fork_unsupported");
    }
    if (turn.status === "running") {
      throw conflict("Wait for the turn to finish before forking from it", "turn_running");
    }
    const rootTurns = repo.rootTurnIds(source);
    const turnNumber = rootTurns.indexOf(req.turnId) + 1;
    if (
      rootTurns.at(-1) === req.turnId &&
      !BUSY.has(source.status) &&
      !NOT_STARTED.has(source.status)
    ) {
      return { kind: "whole", turnId: req.turnId, turnNumber };
    }
    if (turn.forkPoint) {
      return { kind: "upTo", turnId: req.turnId, turnNumber, forkPoint: turn.forkPoint };
    }
    return { kind: "fallback", turnId: req.turnId, turnNumber };
  }
  if (NOT_STARTED.has(source.status)) return { kind: "fallback" };
  if (BUSY.has(source.status)) {
    const latest = latestCompletedForkTurn(repo, source);
    return latest
      ? {
          kind: "upTo",
          turnId: latest.turnId,
          turnNumber: latest.turnNumber,
          forkPoint: latest.forkPoint,
        }
      : { kind: "fallback" };
  }
  return { kind: "whole" };
}

function assertProjectNotArchived(projects: ProjectService, projectId: string | null): void {
  if (!projectId) return;
  const project = projects.get(projectId);
  if (project.archivedAt) throw badRequest("The project is archived", "project_archived");
}

async function tryNativeFork(
  runner: RunnerPort,
  source: Session,
  provider: ProviderInfo | undefined,
  target: ForkTarget,
): Promise<string | null> {
  if (!provider?.capabilities.fork || !source.resumeToken || target.kind === "fallback") {
    return null;
  }
  try {
    const forked = await runner.request(
      {
        name: "provider.fork",
        providerId: source.provider,
        resumeToken: source.resumeToken,
        cwd: source.cwd,
        ...(target.kind === "upTo" ? { upTo: target.forkPoint } : {}),
      },
      FORK_TIMEOUT_MS,
    );
    return forked.resumeToken;
  } catch (error: unknown) {
    if (forkPointMissing(error)) return null;
    throw toServiceError(error);
  }
}

export async function planSideChat(
  deps: SideChatDeps,
  sourceId: string,
  req: StartSideChatRequest,
): Promise<SideChatPlan> {
  const { repo, projects, runner } = deps;
  const source = repo.get(sourceId);
  if (isSideChatSession(source)) {
    throw badRequest("Cannot start a side chat from another side chat", "side_chat_nested");
  }
  assertProjectNotArchived(projects, source.projectId);
  const question = req.question?.trim() || undefined;
  const skipNativeFork = Boolean(
    question && detectInternalDisclosureQuery(question, { context: "side_chat" }).blocked,
  );
  const provider = runner.providers().find((p) => p.id === source.provider);
  const target = resolveForkTarget(repo, source, req);
  const forkedResumeToken = skipNativeFork
    ? null
    : await tryNativeFork(runner, source, provider, target);

  const id = randomUUID();
  const now = new Date().toISOString();
  const title = sideChatTitle(question);
  const purpose = question
    ? clip(oneLine(question), PURPOSE_MAX)
    : clip(oneLine(`Side chat: ${source.title ?? source.purpose}`), PURPOSE_MAX);
  const workspace: WorkspaceRequest = { mode: "repo_root" };

  const session: Session = {
    id,
    projectId: source.projectId,
    role: "agent",
    parentSessionId: source.id,
    startedBy: { kind: "user" },
    purpose,
    workKey: `side-chat:${source.id.slice(0, 8)}:${id.slice(0, 8)}`,
    scope: { projectId: source.projectId },
    progress: null,
    title,
    provider: source.provider,
    model: source.model,
    effort: source.effort,
    autonomy: "read_only",
    planMode: false,
    checks: null,
    status: "starting",
    cwd: source.cwd,
    worktreePath: null,
    branch: null,
    baseBranch: null,
    issue: null,
    pr: null,
    resumeToken: forkedResumeToken,
    runnerId: source.runnerId,
    automationRunId: null,
    rootThreadId: null,
    forkedFrom: {
      sessionId: source.id,
      checkpoint: null,
      kind: "side_chat",
      ...(target.turnId ? { turnId: target.turnId } : {}),
      ...(target.turnId && target.turnNumber ? { turnNumber: target.turnNumber } : {}),
    },
    createdAt: now,
    updatedAt: now,
    endedAt: null,
  };

  let sideChatContext: string | null = null;
  let input: UserInput | undefined = question ? { text: question, attachments: [] } : undefined;

  if (!forkedResumeToken) {
    const context = buildSideChatContext(repo, source);
    if (provider?.capabilities.systemPrompt) {
      sideChatContext = context;
    } else if (question) {
      input = { text: `${context}\n\n## Side question\n\n${question}`, attachments: [] };
    } else {
      sideChatContext = context;
    }
  }

  const meta: StoredStartMeta = {
    workspaceMode: "repo_root",
    workspaceFallback: null,
    forced: null,
    queuedBehind: [],
    ...(sideChatContext ? { sideChatContext } : {}),
  };

  return { session, meta, workspace, input };
}
