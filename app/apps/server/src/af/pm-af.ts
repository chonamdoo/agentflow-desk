import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  type AfScope,
  type AfWorkflowModelDefault,
  normalizeAfModelValue,
  normalizeWorkflowDefaultKey,
  type Project,
  type Session,
  type Settings,
} from "@codeden/contracts";
import { badRequest, conflict } from "../services/errors";
import { SettingsStore } from "../settings-store";
import { canonicalPath } from "./legacy-guard";
import { resolveStartProvider } from "./presets";
import type { ProjectionDb, ProjectionProjectRecord } from "./projection-db";
import { AF_PM_ROUTES, type AfInvokerLike, type AfResult, invokeAf } from "./routes-table";
import {
  type AfStartRefusalMatch,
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

const MAX_DIAGNOSTIC_MESSAGE_LEN = 500;
const SECRET_TOKEN_RE =
  /\b(?:Bearer\s+[A-Za-z0-9._~+/=-]+|sk-[A-Za-z0-9_-]{8,}|gh[opusr]_[A-Za-z0-9_]{8,}|xox[baprs]-[A-Za-z0-9-]+)\b/g;

export interface AfPostSettleFailure {
  readonly projectId: string;
  readonly requestId: string;
  readonly origin: string;
  readonly code: number | null;
  readonly timedOut: boolean;
  readonly reason: string;
  readonly message: string;
  readonly diagnostic?: AfStartRefusalMatch["diagnostic"];
}

function sanitizeDiagnosticText(raw: string): string {
  const cleaned = raw.replace(SECRET_TOKEN_RE, "[REDACTED]").trim();
  if (cleaned.length <= MAX_DIAGNOSTIC_MESSAGE_LEN) return cleaned;
  return `${cleaned.slice(0, MAX_DIAGNOSTIC_MESSAGE_LEN - 3)}...`;
}

function classifyFailureOutcome(result: AfResult): {
  reason: string;
  message: string;
  diagnostic?: AfStartRefusalMatch["diagnostic"];
} {
  const detail = sanitizeDiagnosticText(result.stderr || result.stdout);
  const refusal = classifyAfStartRefusal(result);
  if (refusal) {
    return {
      reason: refusal.diagnostic.code,
      message: detail || `af start refused (${refusal.diagnostic.code})`,
      diagnostic: refusal.diagnostic,
    };
  }
  if (result.timedOut) {
    return {
      reason: "af_start_timeout",
      message: detail || `af start timed out (exit ${result.code})`,
    };
  }
  return {
    reason: "af_refused",
    message: detail || "af start refused",
  };
}

function resolvePmWorkflowDefault(
  composition: string | undefined,
  homeDir: string,
  settings?: Pick<Settings, "af">,
): AfWorkflowModelDefault | undefined {
  if (!composition) return undefined;
  const key = normalizeWorkflowDefaultKey(composition);
  if (!key) return undefined;
  const map =
    settings?.af?.workflowDefaults ??
    SettingsStore.read(join(homeDir, "settings.json")).af.workflowDefaults;
  let matched: AfWorkflowModelDefault | undefined;
  if (Object.hasOwn(map, key)) {
    matched = map[key];
  } else {
    for (const [entryKey, entryVal] of Object.entries(map)) {
      if (normalizeWorkflowDefaultKey(entryKey) === key) {
        matched = entryVal;
        break;
      }
    }
  }
  if (!matched) return undefined;
  const normalizedModel = normalizeAfModelValue(matched.model);
  return normalizedModel === null
    ? { provider: matched.provider, model: null, effort: null }
    : { ...matched, model: normalizedModel };
}

export async function startAfPmCard(opts: {
  projectionDb: ProjectionDb;
  afInvoker: AfInvokerLike;
  afHostId?: () => Promise<string>;
  homeDir: string;
  settings?: Pick<Settings, "af">;
  canPmStartCard: (sessionId: string | null) => PmStartPermission;
  afProject: ProjectionProjectRecord;
  project: Project;
  sessionId: string | null;
  onPostSettleFailure?: (failure: AfPostSettleFailure) => void | Promise<void>;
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
  const workflowDefault = resolvePmWorkflowDefault(
    opts.input.composition,
    opts.homeDir,
    opts.settings,
  );
  const explicitProvider =
    opts.input.provider && opts.input.provider !== "auto" ? opts.input.provider : undefined;
  const provider =
    explicitProvider ??
    workflowDefault?.provider ??
    (opts.project.defaultProvider && opts.project.defaultProvider !== "auto"
      ? opts.project.defaultProvider
      : "claude");
  const resolvedStart = resolveStartProvider(provider, opts.homeDir);
  const canApplyWorkflowModel =
    workflowDefault?.model != null &&
    (!explicitProvider || explicitProvider === "claude" || explicitProvider === "codex") &&
    (workflowDefault.provider === null || workflowDefault.provider === resolvedStart.provider);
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
    ...(canApplyWorkflowModel
      ? {
          managed: true,
          model: `worker=${workflowDefault.model}`,
          ...(workflowDefault.effort ? { effort: `worker=${workflowDefault.effort}` } : {}),
        }
      : {}),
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
    const notifyPostSettleFailure = (failure: AfPostSettleFailure): void => {
      console.error(
        `af start failed after requested receipt (project=${failure.projectId} requestId=${failure.requestId} origin=${failure.origin} code=${failure.code ?? "null"} reason=${failure.reason}): ${failure.message}`,
      );
      if (!opts.onPostSettleFailure) return;
      Promise.resolve()
        .then(() => opts.onPostSettleFailure?.(failure))
        .catch((cbError) => {
          const detail = sanitizeDiagnosticText(
            cbError instanceof Error ? cbError.message : String(cbError),
          );
          console.error(`af post-settle failure callback error: ${detail}`);
        });
    };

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
        if (settled) {
          if (result.code === 0 && !result.timedOut) return;
          const outcome = classifyFailureOutcome(result);
          notifyPostSettleFailure({
            projectId: opts.afProject.id,
            requestId,
            origin,
            code: result.code,
            timedOut: result.timedOut,
            reason: outcome.reason,
            message: outcome.message,
            ...(outcome.diagnostic ? { diagnostic: outcome.diagnostic } : {}),
          });
          return;
        }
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
        const outcome = classifyFailureOutcome(result);
        resolve({
          status: "needs_human",
          reason: outcome.reason,
          code: result.code,
          message: outcome.message,
          ...(outcome.diagnostic ? { diagnostic: outcome.diagnostic } : {}),
        });
      },
      (error) => {
        if (settled) {
          const raw = error instanceof Error ? error.message : String(error);
          notifyPostSettleFailure({
            projectId: opts.afProject.id,
            requestId,
            origin,
            code: null,
            timedOut: false,
            reason: "af_invoke_error",
            message: sanitizeDiagnosticText(raw) || "af start rejected after requested receipt",
          });
          return;
        }
        settled = true;
        reject(error);
      },
    );
  });
}
