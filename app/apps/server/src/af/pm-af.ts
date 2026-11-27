import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { AfScope, Project, Session } from "@codeden/contracts";
import { badRequest, conflict } from "../services/errors";
import { canonicalPath } from "./legacy-guard";
import { resolveStartProvider } from "./presets";
import type { ProjectionDb, ProjectionProjectRecord } from "./projection-db";
import { AF_PM_ROUTES, type AfInvokerLike, invokeAf } from "./routes-table";
import {
  AfToolsError,
  classifyAfStartRefusal,
  isLoginShellPathApplied,
  readToolsLock,
} from "./tools";
import type { PmStartPermission } from "./wake-provenance";

export { renderAfStatusBoardSummary } from "./pm-summary";

const SAFE_ORIGIN_RE = /^[A-Za-z0-9][A-Za-z0-9:._-]{0,127}$/;
const SAFE_REQUEST_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const CANCELLED_STATES = new Set(["CANCELLED", "ABORTED", "aborted", "cancelled"]);

export function findAfProject(
  projectionDb: ProjectionDb | null | undefined,
  project: Pick<Project, "id" | "path">,
): ProjectionProjectRecord | null {
  if (!projectionDb?.isInitialized()) return null;
  const targetPath = canonicalPath(project.path);
  return (
    projectionDb
      .getProjects()
      .find((entry) => entry.id === project.id || canonicalPath(entry.path) === targetPath) ?? null
  );
}

export function resolveAfProjectId(
  projectionDb: ProjectionDb | null | undefined,
  afId: string,
  path: string,
  projectsList: readonly Project[],
): string | null {
  if (!projectionDb?.isInitialized()) return null;
  const targetPath = canonicalPath(path);
  const found = projectsList.find(
    (p) => !p.archivedAt && (p.id === afId || canonicalPath(p.path) === targetPath),
  );
  return found?.id ?? null;
}

export function resolvePmOrigin(input: {
  origin?: string;
  card?: string;
  workKey?: string;
  issueNumber?: number;
}): string {
  if (input.origin !== undefined) {
    const trimmed = input.origin.trim();
    if (!SAFE_ORIGIN_RE.test(trimmed)) {
      throw conflict("Invalid AF origin identifier", "invalid_origin");
    }
    return trimmed;
  }
  if (input.card && input.card.trim().length > 0) return `card:${input.card.trim()}`;
  if (input.workKey && input.workKey.trim().length > 0) {
    const trimmedKey = input.workKey.trim();
    if (trimmedKey.startsWith("card:") && SAFE_ORIGIN_RE.test(trimmedKey)) {
      return trimmedKey;
    }
    const sanitized = trimmedKey.replace(/[^A-Za-z0-9:._-]/g, "_").slice(0, 120);
    return sanitized.length > 0 ? `pm:${sanitized}` : `pm:${randomUUID()}`;
  }
  if (input.issueNumber !== undefined) return `pm:issue:${input.issueNumber}`;
  return `pm:${randomUUID()}`;
}

export function isOriginCancelledInProjection(
  projectionDb: ProjectionDb | null | undefined,
  afProjectId: string,
  origin: string,
): boolean {
  if (!projectionDb?.isInitialized()) return false;
  const meta = projectionDb.getBoardMeta(afProjectId);
  if (
    meta?.requests?.some(
      (req) => req.origin === origin && (req.state === "cancelled" || req.refused != null),
    )
  ) {
    return true;
  }
  const runs = projectionDb.getRuns(afProjectId);
  if (
    runs.some(
      (run) =>
        run.origin === origin &&
        (run.desired === "aborted" || CANCELLED_STATES.has(run.card_state)),
    )
  ) {
    return true;
  }
  const cards = projectionDb.getCards(afProjectId);
  return cards.some((card) => card.origin === origin && CANCELLED_STATES.has(card.card_state));
}

export function isSessionCardCancelled(
  projectionDb: ProjectionDb | null | undefined,
  session: Session,
): boolean {
  if (!projectionDb?.isInitialized()) return false;
  const runId = session.af_run ?? session.afScope?.run;
  if (!runId) return false;
  for (const project of projectionDb.getProjects()) {
    const run = projectionDb.getRun(project.id, runId);
    if (run && (run.desired === "aborted" || CANCELLED_STATES.has(run.card_state))) {
      return true;
    }
    const card = projectionDb.getCards(project.id).find((c) => c.run === runId || c.key === runId);
    if (card && CANCELLED_STATES.has(card.card_state)) return true;
  }
  return false;
}

export function supportsHostRoleAfScope(
  stateRoot: string | undefined,
  platform: NodeJS.Platform = process.platform,
): boolean {
  if (!stateRoot || platform === "linux") return true;
  let raw: string;
  try {
    raw = readFileSync(join(stateRoot, "scope.json"), "utf8");
  } catch {
    return true;
  }
  try {
    const parsed = JSON.parse(raw) as { grade?: unknown } | null;
    return !(parsed && (parsed.grade === "D" || parsed.grade === "C"));
  } catch {
    return true;
  }
}

export async function resolveAfRoleScope(opts: {
  role: "pm" | "orchestrator";
  projectId: string | null;
  projects: { get: (id: string) => Project };
  projectionDb?: ProjectionDb | null;
  resolveAfStateRoot?: () => Promise<string>;
  platform?: NodeJS.Platform;
}): Promise<AfScope | undefined> {
  if (!opts.resolveAfStateRoot) {
    return undefined;
  }
  const hasProjectedProjects = Boolean(
    opts.projectionDb?.isInitialized() && opts.projectionDb.getProjects().length > 0,
  );
  let afProjectId = "global";
  if (opts.role === "pm") {
    if (!hasProjectedProjects || !opts.projectId) return undefined;
    const project = opts.projects.get(opts.projectId);
    const matched = findAfProject(opts.projectionDb, project);
    if (!matched) return undefined;
    afProjectId = matched.id;
  }
  let stateRoot: string;
  try {
    stateRoot = await opts.resolveAfStateRoot();
  } catch {
    return undefined;
  }
  if (!supportsHostRoleAfScope(stateRoot, opts.platform)) {
    return undefined;
  }
  if (
    opts.role === "orchestrator" &&
    !hasProjectedProjects &&
    !existsSync(join(stateRoot, "tools.lock.json")) &&
    !existsSync(join(stateRoot, "scope.json"))
  ) {
    return undefined;
  }
  let afPath: string | undefined;
  try {
    const toolsLock = readToolsLock(stateRoot, { isLoginShellApplied: isLoginShellPathApplied });
    afPath = toolsLock.af.path;
  } catch (error) {
    if (
      error instanceof AfToolsError &&
      error.code !== "tools_lock_missing" &&
      error.code !== "af_not_executable"
    ) {
      throw error;
    }
    afPath = undefined;
  }
  const statusFile = join(
    stateRoot,
    "scopes",
    `role-${opts.role}-${afProjectId}`,
    `host-${randomUUID()}.json`,
  );
  mkdirSync(dirname(statusFile), { recursive: true });
  return {
    role: opts.role,
    project: afProjectId,
    statusFile,
    ...(afPath ? { afPath } : {}),
  };
}

function parseRequestedLine(
  line: string,
  requestId: string,
  origin: string,
): { requested: string; origin: string; card?: string; run?: string } | null {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed = JSON.parse(trimmed) as {
      requested?: unknown;
      origin?: unknown;
      card?: unknown;
      run?: unknown;
    };
    if (parsed.requested !== requestId || parsed.origin !== origin) return null;
    return {
      requested: parsed.requested,
      origin: parsed.origin,
      ...(typeof parsed.card === "string" ? { card: parsed.card } : {}),
      ...(typeof parsed.run === "string" ? { run: parsed.run } : {}),
    };
  } catch {
    return null;
  }
}

function requestedReceipt(
  card: string,
  requestId: string,
  origin: string,
): Record<string, unknown> {
  return {
    status: "requested",
    message: "요청을 받았다",
    card,
    requestId,
    origin,
  };
}

export async function startAfPmCard(opts: {
  projectionDb: ProjectionDb;
  afInvoker: AfInvokerLike;
  afHostId?: () => Promise<string>;
  homeDir: string;
  canPmStartCard: (sessionId: string | null) => PmStartPermission;
  afProject: ProjectionProjectRecord;
  project: Project;
  sessionId: string | null;
  input: {
    prompt: string;
    purpose: string;
    title?: string;
    card?: string;
    origin?: string;
    workKey?: string;
    issueNumber?: number;
    provider?: string;
    composition?: string;
    route?: string;
    flow?: string;
    reason?: string;
    spec?: string;
    profile?: string;
    model?: string;
    effort?: string;
    request_id?: string;
  };
}) {
  if (opts.input.model !== undefined || opts.input.effort !== undefined) {
    throw badRequest(
      "Direct model and effort overrides are not supported on af-managed projects; configure a preset in presets.json and pass its name as provider instead.",
      "af_preset_required",
    );
  }
  const origin = resolvePmOrigin(opts.input);
  if (isOriginCancelledInProjection(opts.projectionDb, opts.afProject.id, origin)) {
    return {
      status: "needs_human" as const,
      reason: "cancelled_origin",
      origin,
      message: "취소된 작업은 다시 시작할 수 없다 (needs_human)",
    };
  }
  const perm = opts.canPmStartCard(opts.sessionId);
  if (!perm.ok) {
    return {
      status: "needs_human" as const,
      reason: perm.reason,
      provenance: perm.provenance,
      turnNo: perm.turnNo,
      message: "사람의 확인이 필요하다 (needs_human)",
    };
  }

  const requestId = opts.input.request_id ?? randomUUID();
  if (!SAFE_REQUEST_ID_RE.test(requestId)) {
    throw conflict("Invalid AF request_id identifier", "invalid_request_id");
  }
  const provider =
    opts.input.provider && opts.input.provider !== "auto"
      ? opts.input.provider
      : opts.project.defaultProvider && opts.project.defaultProvider !== "auto"
        ? opts.project.defaultProvider
        : "claude";
  resolveStartProvider(provider, opts.homeDir);
  const getHostId = async () => {
    if (opts.afHostId) return opts.afHostId();
    const hostRes = await invokeAf(opts.afInvoker, {
      argv: ["host", "id"],
      cwd: opts.afProject.path,
      kind: "read",
      human: false,
    });
    return hostRes.stdout.trim();
  };
  const startPayload = {
    project: opts.afProject.id,
    title: opts.input.title ?? opts.input.purpose,
    provider,
    task: opts.input.prompt,
    ...(opts.input.card ? { card: opts.input.card } : {}),
    ...(opts.input.composition ? { composition: opts.input.composition } : {}),
    ...(opts.input.route ? { route: opts.input.route } : {}),
    ...(opts.input.flow ? { flow: opts.input.flow } : {}),
    ...(opts.input.reason ? { reason: opts.input.reason } : {}),
    ...(opts.input.spec ? { spec: opts.input.spec } : {}),
    ...(opts.input.profile ? { profile: opts.input.profile } : {}),
  };
  const call = await AF_PM_ROUTES.start.buildCall(AF_PM_ROUTES.start.schema.parse(startPayload), {
    cwd: opts.afProject.path,
    homeDir: opts.homeDir,
    getHostId,
    resolveStartTarget: () => ({ requestId, origin }),
    readRunActions: async () => [],
  });

  return new Promise<Record<string, unknown>>((resolve, reject) => {
    let settled = false;
    const afPromise = Promise.resolve().then(() =>
      invokeAf(opts.afInvoker, {
        ...call,
        human: false,
        onLine: (line) => {
          call.onLine?.(line);
          if (settled) return;
          const receipt = parseRequestedLine(line, requestId, origin);
          if (!receipt) return;
          settled = true;
          resolve(
            requestedReceipt(
              receipt.card ?? opts.input.card ?? origin,
              receipt.requested,
              receipt.origin,
            ),
          );
        },
      }),
    );

    afPromise.then(
      (result) => {
        if (settled) return;
        settled = true;
        if (result.code === 0) {
          for (const line of result.stdout.split("\n")) {
            const receipt = parseRequestedLine(line, requestId, origin);
            if (receipt) {
              resolve(
                requestedReceipt(
                  receipt.card ?? opts.input.card ?? origin,
                  receipt.requested,
                  receipt.origin,
                ),
              );
              return;
            }
          }
          resolve(requestedReceipt(opts.input.card ?? origin, requestId, origin));
          return;
        }
        const refusal = classifyAfStartRefusal(result);
        if (refusal) {
          resolve({
            status: "needs_human",
            reason: refusal.diagnostic.code,
            code: result.code,
            message:
              (result.stderr || result.stdout).trim() ||
              `af start refused (${refusal.diagnostic.code})`,
            diagnostic: refusal.diagnostic,
          });
          return;
        }
        resolve({
          status: "needs_human",
          reason: "af_refused",
          code: result.code,
          message: (result.stderr || result.stdout).trim() || "af start refused",
        });
      },
      (error) => {
        if (settled) return;
        settled = true;
        reject(error);
      },
    );
  });
}
