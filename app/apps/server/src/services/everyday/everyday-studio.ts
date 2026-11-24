import {
  chmodSync,
  closeSync,
  constants,
  fchmodSync,
  lstatSync,
  mkdirSync,
  openSync,
  realpathSync,
  writeFileSync,
} from "node:fs";
import { basename, isAbsolute, join, resolve, sep } from "node:path";
import {
  type EverydayLens,
  isEverydaySession,
  isEverydaySessionMode,
  type PromoteSessionRequest,
  type PromoteSessionResponse,
  redactAndCount,
  type Session,
  type StartSessionRequest,
} from "@codeden/contracts";
import { asc, eq } from "drizzle-orm";
import type { AfInvokeFn } from "../../af/routes-table";
import { parseProjectAddOutput } from "../../af/tools";
import type { Db } from "../../db/client";
import { rowToItemRecord } from "../../db/rows";
import { items } from "../../db/schema";
import { badRequest, conflict, ServiceError } from "../errors";
import type { ProjectService } from "../projects/project-service";
import type { SessionRepo } from "../sessions/repo";

export interface EverydayLensSpec {
  id: EverydayLens;
  label: string;
  summary: string;
  guidance: string;
}

export const EVERYDAY_LENS_SPECS: Record<EverydayLens, EverydayLensSpec> = {
  free_brainstorm: {
    id: "free_brainstorm",
    label: "Free Brainstorm",
    summary: "Divergent cross-domain ideation without flattery.",
    guidance: [
      "Generate unexpected angles, cross-domain analogies, and non-obvious options before converging.",
      "Do not flatter or validate reflexively; never open with empty praise.",
      "Separate wild hypotheses from grounded bets so the user can pick what to push further.",
    ].join("\n- "),
  },
  devils_advocate: {
    id: "devils_advocate",
    label: "Devil's Advocate",
    summary: "Red-team stress-test of hidden assumptions and blind spots.",
    guidance: [
      "Attack hidden assumptions directly and expose failure modes and second-order risks.",
      "Demand falsifiable evidence and name the strongest steelmanned counter-position.",
      "Never soften a real flaw to be agreeable; propose concrete tests that could disprove the thesis.",
    ].join("\n- "),
  },
  decision_2x2: {
    id: "decision_2x2",
    label: "Decision 2x2",
    summary: "Criteria, 2x2 matrix, reversibility, and next-fact recommendation.",
    guidance: [
      "Structure messy trade-offs into explicit criteria and a clear 2x2 or weighted Markdown decision matrix.",
      "Explicitly classify whether the decision is reversible or irreversible.",
      "End with a concrete recommendation: decide now or gather one specific missing fact first.",
    ].join("\n- "),
  },
  writing_planning: {
    id: "writing_planning",
    label: "Writing / Planning",
    summary: "Sharp outlines, memos, PRDs, and structured plans in clean Markdown.",
    guidance: [
      "Sharpen the thesis, cut filler, and organize arguments into crisp Markdown sections.",
      "Flag vague claims, missing numbers, and unresolved placeholders explicitly.",
      "Produce clean, durable prose ready to save as a note or specification.",
    ].join("\n- "),
  },
  life_career_ops: {
    id: "life_career_ops",
    label: "Life / Career / Ops",
    summary: "First-principles strategy, constraint audit, and 48-hour next actions.",
    guidance: [
      "Reframe the situation from first principles and audit real constraints (time, energy, leverage, relationships).",
      "Highlight trade-offs honestly without generic motivational clichés.",
      "Close with concrete, realistic next actions executable within the next 48 hours.",
    ].join("\n- "),
  },
};

export function everydayWorkspaceDir(home: string): string {
  return join(home, "everyday-workspace");
}

function assertNotSymlink(targetPath: string, code: string): void {
  try {
    if (lstatSync(targetPath).isSymbolicLink()) {
      throw badRequest("Refusing to follow symbolic link", code);
    }
  } catch (error) {
    if (error instanceof ServiceError) throw error;
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

export function ensureEverydayWorkspace(home: string): string {
  const dir = everydayWorkspaceDir(home);
  assertNotSymlink(dir, "invalid_workspace");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  assertNotSymlink(dir, "invalid_workspace");
  const expectedReal = join(realpathSync(home), "everyday-workspace");
  if (realpathSync(dir) !== expectedReal) {
    throw badRequest("Everyday workspace escapes home directory", "invalid_workspace");
  }
  try {
    chmodSync(dir, 0o700);
  } catch {}
  return dir;
}

export function validateEverydayStartRequest(req: StartSessionRequest): void {
  const mode = req.sessionMode ?? "code";
  if (!isEverydaySessionMode(mode)) {
    if (req.lens !== undefined) {
      throw badRequest(
        "lens is only supported for everyday session modes (general, ideation, doc)",
        "invalid_session_mode",
      );
    }
    if (req.workspace?.mode === "none") {
      throw badRequest(
        "workspace mode none is only supported for everyday session modes",
        "invalid_session_mode",
      );
    }
    return;
  }
  if (req.role !== "agent") {
    throw badRequest(
      "Everyday session modes are only supported for agent sessions",
      "invalid_session_mode",
    );
  }
  if (req.projectId !== null) {
    throw badRequest(
      "Everyday sessions must not bind a repository project (set projectId to null)",
      "invalid_session_mode",
    );
  }
  if (req.af_run !== undefined || req.afScope !== undefined) {
    throw badRequest("Everyday sessions cannot attach af_run or afScope", "invalid_session_mode");
  }
  if (req.workspace?.mode === "worktree") {
    throw badRequest(
      "Git worktrees are not supported in everyday session mode",
      "worktree_unsupported_in_everyday_mode",
    );
  }
  if (
    (req.workspace?.mode !== undefined && req.workspace.mode !== "none") ||
    req.workspace?.path !== undefined
  ) {
    throw badRequest(
      "Custom workspace paths or modes are not supported in everyday session mode",
      "invalid_session_mode",
    );
  }
  if (req.untilChecksPass === true) {
    throw badRequest(
      "Project checks are not supported in everyday session mode",
      "checks_unsupported_in_everyday_mode",
    );
  }
}

export function assertNotEverydayGitAction(session: Session, action: string): void {
  if (!isEverydaySession(session)) return;
  throw conflict(
    `Everyday session cannot run git or worktree action (${action})`,
    "everyday_session_no_git",
  );
}

export function buildEverydaySystemPrompt(session: Pick<Session, "sessionMode" | "lens">): string {
  const mode = session.sessionMode ?? "general";
  const lensSpec = session.lens ? EVERYDAY_LENS_SPECS[session.lens] : null;
  const lines = [
    "# Everyday Thinking Studio",
    "",
    "You are a sharp, direct thinking partner in a general-purpose studio with no repository attached.",
    `Session mode: ${mode}.`,
    "",
    "## Ground rules",
    "- Respond in plain, clear language tailored to the user's topic. Do not assume this is a software task or inject software jargon unless the user asks.",
    "- Be candid and substantive: skip empty flattery, point out weak assumptions directly, and surface clear trade-offs.",
    "- Do not attempt to inspect repositories, branches, commits, or external project directories.",
  ];
  if (lensSpec) {
    lines.push("", `## Active lens: ${lensSpec.label}`, `- ${lensSpec.guidance}`);
  }
  return lines.join("\n");
}

function slugifyTitle(value: string): string {
  const normalized = value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64);
  return normalized || "everyday-session";
}

function assertSafeFilename(raw: string): string {
  const trimmed = raw.trim();
  if (
    !trimmed ||
    trimmed.includes("\0") ||
    trimmed.includes("/") ||
    trimmed.includes("\\") ||
    trimmed.includes("..") ||
    trimmed.startsWith(".") ||
    /^[a-zA-Z]:/.test(trimmed) ||
    basename(trimmed) !== trimmed ||
    !/^[A-Za-z0-9][A-Za-z0-9._-]{0,120}$/.test(trimmed)
  ) {
    throw badRequest("Invalid filename", "invalid_filename");
  }
  return trimmed.endsWith(".md") ? trimmed : `${trimmed}.md`;
}

function writeContainedMarkdown(
  workspaceRoot: string,
  subdir: "notes" | "prds",
  fileName: string,
  markdown: string,
): string {
  assertNotSymlink(workspaceRoot, "invalid_filename");
  const realRoot = realpathSync(workspaceRoot);
  const dir = join(realRoot, subdir);
  assertNotSymlink(dir, "invalid_filename");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  assertNotSymlink(dir, "invalid_filename");
  const resolvedDir = realpathSync(dir);
  if (resolvedDir !== join(realRoot, subdir)) {
    throw badRequest("Invalid target directory", "invalid_filename");
  }
  try {
    chmodSync(resolvedDir, 0o700);
  } catch {}
  const fullPath = resolve(resolvedDir, fileName);
  if (!fullPath.startsWith(`${resolvedDir}${sep}`)) {
    throw badRequest("Invalid filename", "invalid_filename");
  }
  const flags =
    constants.O_WRONLY | constants.O_CREAT | constants.O_TRUNC | (constants.O_NOFOLLOW ?? 0);
  let fd: number;
  try {
    fd = openSync(fullPath, flags, 0o600);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ELOOP") {
      throw badRequest("Refusing to write through symbolic link", "invalid_filename");
    }
    throw error;
  }
  try {
    writeFileSync(fd, markdown, "utf8");
    try {
      fchmodSync(fd, 0o600);
    } catch {}
  } finally {
    closeSync(fd);
  }
  return fullPath;
}

interface ConversationMessage {
  role: "user" | "assistant";
  text: string;
}

function loadConversationMessages(
  db: Db,
  sessionId: string,
  knownSecrets: readonly string[],
): ConversationMessage[] {
  const rows = db
    .select()
    .from(items)
    .where(eq(items.sessionId, sessionId))
    .orderBy(asc(items.position))
    .all()
    .map(rowToItemRecord);
  const out: ConversationMessage[] = [];
  for (const record of rows) {
    const item = record.item;
    if (item.kind === "user_message") {
      const text = redactAndCount(item.input.text.trim(), { known: knownSecrets }).text;
      if (text) out.push({ role: "user", text });
    } else if (item.kind === "assistant_message") {
      const text = redactAndCount(item.text.trim(), { known: knownSecrets }).text;
      if (text) out.push({ role: "assistant", text });
    }
  }
  return out;
}

function renderNoteMarkdown(
  session: Session,
  title: string,
  messages: readonly ConversationMessage[],
  now: Date,
): string {
  const dateStr = now.toISOString().slice(0, 10);
  const lensLabel = session.lens ? EVERYDAY_LENS_SPECS[session.lens].label : "General";
  const highlights =
    messages.length > 0
      ? messages.map((m) => `### ${m.role === "user" ? "Prompt" : "Response"}\n\n${m.text}`)
      : ["_No conversation turns recorded yet._"];
  return [
    `# ${title}`,
    "",
    `- Date: ${dateStr}`,
    `- Mode: ${session.sessionMode ?? "general"}`,
    `- Lens: ${lensLabel}`,
    `- Session ID: ${session.id}`,
    "",
    "## Summary & Highlights",
    "",
    ...highlights,
    "",
  ].join("\n");
}

function renderPrdMarkdown(
  session: Session,
  title: string,
  fallbackPurpose: string,
  messages: readonly ConversationMessage[],
  now: Date,
): string {
  const dateStr = now.toISOString().slice(0, 10);
  const userPrompts = messages.filter((m) => m.role === "user").map((m) => m.text);
  const assistantReplies = messages.filter((m) => m.role === "assistant").map((m) => m.text);
  const problem = userPrompts[0] ?? fallbackPurpose;
  const synthesis =
    assistantReplies.at(-1) ??
    (userPrompts.length > 1
      ? userPrompts.slice(1).join("\n\n")
      : "Refine based on follow-up review.");
  const questions = messages
    .flatMap((m) => m.text.split(/\r?\n/))
    .map((l) => l.trim())
    .filter((l) => l.endsWith("?"))
    .slice(0, 5);
  return [
    `# PRD: ${title}`,
    "",
    `- Generated: ${dateStr}`,
    `- Source Session: ${session.id}`,
    "",
    "## Problem",
    "",
    problem,
    "",
    "## Non-Goals",
    "",
    "- Unrequested scope expansions outside the core problem statement above.",
    "",
    "## Constraints",
    "",
    "- Preserve existing contracts and keep changes auditable and incremental.",
    "",
    "## Proposal & Acceptance Criteria",
    "",
    synthesis,
    "",
    "## Open Questions",
    "",
    ...(questions.length > 0
      ? questions.map((q) => `- ${q}`)
      : ["- Confirm final scope before starting execution."]),
    "",
  ].join("\n");
}

export interface PromoteEverydayDeps {
  db: Db;
  sessionRepo: Pick<SessionRepo, "get">;
  projects: Pick<ProjectService, "get">;
  home: string;
  afInvoke: AfInvokeFn;
  knownSecrets?: readonly string[];
  now?: () => Date;
}

export async function promoteEverydaySession(
  deps: PromoteEverydayDeps,
  sessionId: string,
  req: PromoteSessionRequest,
): Promise<PromoteSessionResponse> {
  const session = deps.sessionRepo.get(sessionId);
  if (!isEverydaySession(session)) {
    throw badRequest(
      "Only everyday sessions can be promoted via this endpoint",
      "invalid_session_mode",
    );
  }
  const now = deps.now?.() ?? new Date();
  const dateStr = now.toISOString().slice(0, 10);
  const knownSecrets = deps.knownSecrets ?? [];
  const rawTitle = (req.title ?? session.title ?? session.purpose).trim() || "Everyday Note";
  const title = redactAndCount(rawTitle, { known: knownSecrets }).text;
  const fallbackPurpose = redactAndCount(session.purpose, { known: knownSecrets }).text;
  const slug = slugifyTitle(title);
  const workspaceRoot = ensureEverydayWorkspace(deps.home);
  const messages = loadConversationMessages(deps.db, sessionId, knownSecrets);

  if (req.target === "note") {
    const fileName = req.filename ? assertSafeFilename(req.filename) : `${slug}-${dateStr}.md`;
    const markdown = renderNoteMarkdown(session, title, messages, now);
    const fullPath = writeContainedMarkdown(workspaceRoot, "notes", fileName, markdown);
    return { target: "note", path: fullPath, fileName, markdown };
  }

  const prdFileName = req.filename ? assertSafeFilename(req.filename) : `${slug}.md`;
  const prdMarkdown = renderPrdMarkdown(session, title, fallbackPurpose, messages, now);

  if (req.target === "prd") {
    const prdPath = writeContainedMarkdown(workspaceRoot, "prds", prdFileName, prdMarkdown);
    return { target: "prd", path: prdPath, fileName: prdFileName, markdown: prdMarkdown };
  }

  if (req.path) {
    if (!isAbsolute(req.path) || req.path.startsWith("-") || req.path.includes("\0")) {
      throw badRequest("Project path must be an absolute path", "invalid_project_path");
    }
    const result = await deps.afInvoke({
      argv: ["project", "add", req.path],
      cwd: workspaceRoot,
      kind: "write",
      human: true,
    });
    if (result.code !== 0 || result.timedOut) {
      throw new ServiceError(
        result.timedOut ? 504 : 502,
        result.timedOut ? "af_timeout" : "af_failed",
        result.stderr.trim() || result.stdout.trim() || "af project add failed",
      );
    }
    const parsed = parseProjectAddOutput(result);
    const projectId = parsed.ok ? parsed.project.id : null;
    const prdPath = writeContainedMarkdown(workspaceRoot, "prds", prdFileName, prdMarkdown);
    return {
      target: "project",
      action: "registered_project",
      projectId,
      projectPath: parsed.ok ? parsed.project.path : req.path,
      title,
      prdMarkdown,
      prdPath,
      afStartDraft: {
        projectId,
        title,
        brief: prdMarkdown,
      },
    };
  }

  if (req.projectId) {
    const project = deps.projects.get(req.projectId);
    const prdPath = writeContainedMarkdown(workspaceRoot, "prds", prdFileName, prdMarkdown);
    return {
      target: "project",
      action: "draft_card",
      projectId: project.id,
      projectPath: project.path,
      title,
      prdMarkdown,
      prdPath,
      afStartDraft: {
        projectId: project.id,
        title,
        brief: prdMarkdown,
      },
    };
  }

  const prdPath = writeContainedMarkdown(workspaceRoot, "prds", prdFileName, prdMarkdown);
  return {
    target: "project",
    action: "draft_card",
    projectId: null,
    projectPath: null,
    title,
    prdMarkdown,
    prdPath,
    afStartDraft: {
      projectId: null,
      title,
      brief: prdMarkdown,
    },
  };
}
