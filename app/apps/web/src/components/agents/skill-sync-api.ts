import { serverOrigin } from "@/lib/api";

export interface SkillsSyncAppliedItem {
  readonly name: string;
  readonly release: string;
  readonly at: string;
}

export interface SkillsSyncRemovedItem {
  readonly release: string;
  readonly reason: string;
  readonly at: string;
}

export interface SkillsSyncRejectedItem {
  readonly release: string;
  readonly reason: string;
  readonly code?: string;
}

export interface SkillsSyncErrorView {
  readonly code: string;
  readonly message: string;
  readonly at: string;
}

export interface SkillsSyncStatus {
  readonly enabled: boolean;
  readonly server: string | null;
  readonly channel: string | null;
  readonly lastAcceptedRevision: number | null;
  readonly lastSigner: string | null;
  readonly lastSyncAt: string | null;
  readonly state: string;
  readonly reason: string | null;
  readonly lastError: SkillsSyncErrorView | null;
  readonly ttlMs: number | null;
  readonly trustedKeys: readonly string[];
  readonly applied: readonly SkillsSyncAppliedItem[];
  readonly removed: readonly SkillsSyncRemovedItem[];
  readonly rejected: readonly SkillsSyncRejectedItem[];
}

export interface SkillsSyncProposal {
  readonly botId: string;
  readonly botName: string | null;
  readonly skill: string;
  readonly pinnedVersion: string;
  readonly availableVersion: string;
  readonly release: string;
}

export interface SkillsSyncProposalsPayload {
  readonly channel: string | null;
  readonly lastAcceptedRevision: number | null;
  readonly proposals: readonly SkillsSyncProposal[];
}

export interface SkillsSyncRunReport {
  readonly revision: number | null;
  readonly applied: readonly string[];
  readonly removed: readonly string[];
  readonly rejected: readonly SkillsSyncRejectedItem[];
  readonly fault: string | null;
}

export interface BotPinnedSkill {
  readonly botId: string;
  readonly skillId: string;
  readonly name: string;
  readonly description: string;
  readonly argumentHint?: string;
  readonly gitCommit: string;
  readonly treeSha256: string;
  readonly version: string | null;
  readonly origin: string;
  readonly pinnedBy: string;
  readonly pinnedAt: number | null;
  readonly triggers: readonly string[];
  readonly allowedTools: readonly string[];
  readonly instructionsBytes: number;
}

export interface ImportBotSkillZipPayload {
  readonly zipBase64: string;
  readonly fileName?: string;
  readonly skillId?: string;
}

export type SyncResourceState<T> =
  | { readonly kind: "loading" }
  | { readonly kind: "feature_disabled"; readonly code: string; readonly message: string }
  | { readonly kind: "offline"; readonly code: string; readonly message: string }
  | {
      readonly kind: "error";
      readonly status: number;
      readonly code: string;
      readonly message: string;
    }
  | { readonly kind: "ready"; readonly data: T };

export type SyncFetchResult<T> = Exclude<SyncResourceState<T>, { readonly kind: "loading" }>;

export type SkillsSyncRunOutcome =
  | {
      readonly kind: "succeeded";
      readonly report: SkillsSyncRunReport;
      readonly status: SkillsSyncStatus;
    }
  | {
      readonly kind: "rejected";
      readonly reasons: readonly string[];
      readonly report: SkillsSyncRunReport;
      readonly status: SkillsSyncStatus;
    }
  | {
      readonly kind: "error";
      readonly status: number;
      readonly code: string;
      readonly message: string;
    };

export type BotPinnedSkillsState =
  | { readonly kind: "idle"; readonly botId: null }
  | { readonly kind: "loading"; readonly botId: string }
  | {
      readonly kind: "ready";
      readonly botId: string;
      readonly skills: readonly BotPinnedSkill[];
    }
  | {
      readonly kind: "error";
      readonly botId: string;
      readonly status: number;
      readonly code: string;
      readonly message: string;
    };

export type BotSkillsFetchResult =
  | { readonly kind: "ready"; readonly skills: readonly BotPinnedSkill[] }
  | {
      readonly kind: "error";
      readonly status: number;
      readonly code: string;
      readonly message: string;
    };

export type BotSkillMutationFailure = {
  readonly ok: false;
  readonly status: number;
  readonly code: string;
  readonly message: string;
};

const OFFLINE_ERROR = "서버에 연결할 수 없습니다.";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readOptionalString(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : null;
}

function readOptionalNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

async function readErrorPayload(
  res: Response,
  fallback: string,
): Promise<{ readonly code: string; readonly message: string }> {
  const payload = (await res.json().catch(() => null)) as Record<string, unknown> | null;
  const nestedError = payload && isRecord(payload.error) ? payload.error : null;
  const code =
    readOptionalString(payload?.code) ??
    readOptionalString(nestedError?.code) ??
    `http_${res.status}`;
  const message =
    readOptionalString(nestedError?.message) ??
    readOptionalString(payload?.message) ??
    (typeof payload?.error === "string" && payload.error.trim().length > 0
      ? payload.error.trim()
      : null) ??
    fallback;
  return { code, message };
}

function normalizeRejectedItem(raw: unknown): SkillsSyncRejectedItem | null {
  if (typeof raw === "string" && raw.trim().length > 0) {
    return { release: raw.trim(), reason: raw.trim() };
  }
  if (!isRecord(raw)) return null;
  const release = readOptionalString(raw.release) ?? readOptionalString(raw.name) ?? "";
  const reason = readOptionalString(raw.reason) ?? readOptionalString(raw.message) ?? release;
  if (!release && !reason) return null;
  const code = readOptionalString(raw.code) ?? undefined;
  return {
    release: release || reason,
    reason: reason || release,
    ...(code ? { code } : {}),
  };
}

function normalizeSkillsSyncStatus(raw: Record<string, unknown>): SkillsSyncStatus | null {
  const rawState = readOptionalString(raw.state);
  if (!rawState) return null;
  const rawLastError = isRecord(raw.lastError) ? raw.lastError : null;
  const lastError: SkillsSyncErrorView | null = rawLastError
    ? {
        code: readOptionalString(rawLastError.code) ?? "sync_error",
        message: readOptionalString(rawLastError.message) ?? "스킬 동기화 오류",
        at: readOptionalString(rawLastError.at) ?? "",
      }
    : null;
  const applied: SkillsSyncAppliedItem[] = Array.isArray(raw.applied)
    ? raw.applied.filter(isRecord).map((item) => ({
        name: readOptionalString(item.name) ?? "",
        release: readOptionalString(item.release) ?? "",
        at: readOptionalString(item.at) ?? "",
      }))
    : [];
  const removed: SkillsSyncRemovedItem[] = Array.isArray(raw.removed)
    ? raw.removed.filter(isRecord).map((item) => ({
        release: readOptionalString(item.release) ?? "",
        reason: readOptionalString(item.reason) ?? "",
        at: readOptionalString(item.at) ?? "",
      }))
    : [];
  const rejected: SkillsSyncRejectedItem[] = Array.isArray(raw.rejected)
    ? raw.rejected
        .map(normalizeRejectedItem)
        .filter((item): item is SkillsSyncRejectedItem => item !== null)
    : [];
  const trustedKeys = Array.isArray(raw.trustedKeys)
    ? raw.trustedKeys.filter((item): item is string => typeof item === "string")
    : [];
  return {
    enabled: raw.enabled === true,
    server: readOptionalString(raw.server),
    channel: readOptionalString(raw.channel),
    lastAcceptedRevision: readOptionalNumber(raw.lastAcceptedRevision),
    lastSigner: readOptionalString(raw.lastSigner),
    lastSyncAt: readOptionalString(raw.lastSyncAt),
    state: rawState,
    reason: readOptionalString(raw.reason),
    lastError,
    ttlMs: readOptionalNumber(raw.ttlMs),
    trustedKeys,
    applied,
    removed,
    rejected,
  };
}

function normalizeBotPinnedSkill(
  raw: Record<string, unknown>,
  fallbackBotId: string,
): BotPinnedSkill | null {
  const skillId = readOptionalString(raw.skillId) ?? readOptionalString(raw.name);
  const name = readOptionalString(raw.name) ?? skillId;
  if (!skillId || !name) return null;
  return {
    botId: readOptionalString(raw.botId) ?? fallbackBotId,
    skillId,
    name,
    description: typeof raw.description === "string" ? raw.description : "",
    argumentHint: readOptionalString(raw.argumentHint) ?? undefined,
    gitCommit: typeof raw.gitCommit === "string" ? raw.gitCommit : "",
    treeSha256: typeof raw.treeSha256 === "string" ? raw.treeSha256 : "",
    version: readOptionalString(raw.version),
    origin: readOptionalString(raw.origin) ?? "unknown",
    pinnedBy: readOptionalString(raw.pinnedBy) ?? "unknown",
    pinnedAt: readOptionalNumber(raw.pinnedAt),
    triggers: Array.isArray(raw.triggers)
      ? raw.triggers.filter((item): item is string => typeof item === "string")
      : [],
    allowedTools: Array.isArray(raw.allowedTools)
      ? raw.allowedTools.filter((item): item is string => typeof item === "string")
      : [],
    instructionsBytes: readOptionalNumber(raw.instructionsBytes) ?? 0,
  };
}

function normalizeSkillsSyncProposal(raw: unknown): SkillsSyncProposal | null {
  if (!isRecord(raw)) return null;
  const botId = readOptionalString(raw.botId);
  const skill = readOptionalString(raw.skill);
  const pinnedVersion = readOptionalString(raw.pinnedVersion);
  const availableVersion = readOptionalString(raw.availableVersion);
  const release = readOptionalString(raw.release);
  if (!botId || !skill || !pinnedVersion || !availableVersion || !release) {
    return null;
  }
  return {
    botId,
    botName: readOptionalString(raw.botName),
    skill,
    pinnedVersion,
    availableVersion,
    release,
  };
}

export function toSyncResourceState<T>(query: {
  readonly isPending: boolean;
  readonly data: SyncFetchResult<T> | undefined;
  readonly error: unknown;
}): SyncResourceState<T> {
  if (query.data) return query.data;
  if (query.error) {
    return {
      kind: "error",
      status: 0,
      code: "query_error",
      message:
        query.error instanceof Error && query.error.message
          ? query.error.message
          : "스킬 동기화 조회 중 오류가 발생했습니다.",
    };
  }
  return { kind: "loading" };
}

export async function fetchSkillsSyncStatus(
  signal?: AbortSignal,
): Promise<SyncFetchResult<SkillsSyncStatus>> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/status`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 동기화 상태를 불러오지 못했습니다.");
      if (res.status === 404 && err.code === "feature_disabled") {
        return { kind: "feature_disabled", code: err.code, message: err.message };
      }
      return { kind: "error", status: res.status, code: err.code, message: err.message };
    }
    const raw = (await res.json().catch(() => null)) as unknown;
    if (!isRecord(raw)) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_status_payload",
        message: "스킬 동기화 상태 응답 형식이 올바르지 않습니다.",
      };
    }
    const normalized = normalizeSkillsSyncStatus(raw);
    if (!normalized) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_status_payload",
        message: "스킬 동기화 상태 필드가 누락되었습니다.",
      };
    }
    return { kind: "ready", data: normalized };
  } catch {
    return { kind: "offline", code: "offline", message: OFFLINE_ERROR };
  }
}

export async function fetchSkillsSyncProposals(
  signal?: AbortSignal,
): Promise<SyncFetchResult<SkillsSyncProposalsPayload>> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/proposals`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 버전 교체 제안을 불러오지 못했습니다.");
      if (res.status === 404 && err.code === "feature_disabled") {
        return { kind: "feature_disabled", code: err.code, message: err.message };
      }
      return { kind: "error", status: res.status, code: err.code, message: err.message };
    }
    const raw = (await res.json().catch(() => null)) as unknown;
    if (!isRecord(raw) || !Array.isArray(raw.proposals)) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_proposals_payload",
        message: "스킬 동기화 제안 응답 형식이 올바르지 않습니다.",
      };
    }
    const proposals: SkillsSyncProposal[] = [];
    for (const entry of raw.proposals) {
      const normalized = normalizeSkillsSyncProposal(entry);
      if (!normalized) {
        return {
          kind: "error",
          status: res.status,
          code: "invalid_proposals_payload",
          message: "스킬 동기화 제안 항목이 손상되었습니다.",
        };
      }
      proposals.push(normalized);
    }
    return {
      kind: "ready",
      data: {
        channel: readOptionalString(raw.channel),
        lastAcceptedRevision: readOptionalNumber(raw.lastAcceptedRevision),
        proposals,
      },
    };
  } catch {
    return { kind: "offline", code: "offline", message: OFFLINE_ERROR };
  }
}

export async function runSkillsSyncNow(signal?: AbortSignal): Promise<SkillsSyncRunOutcome> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/run`, {
      method: "POST",
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 동기화를 실행하지 못했습니다.");
      return { kind: "error", status: res.status, code: err.code, message: err.message };
    }
    const raw = (await res.json().catch(() => null)) as unknown;
    if (!isRecord(raw)) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_run_payload",
        message: "스킬 동기화 실행 응답 형식이 올바르지 않습니다.",
      };
    }
    if (raw.ran !== true) {
      return {
        kind: "error",
        status: res.status,
        code: "sync_not_executed",
        message: "서버가 실제 동기화 실행(ran: true)을 완료하지 않았습니다.",
      };
    }
    if (!isRecord(raw.report) || !isRecord(raw.status)) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_run_payload",
        message: "동기화 실행 보고서 또는 상태 필드가 누락되었습니다.",
      };
    }
    if (
      !Array.isArray(raw.report.applied) ||
      !Array.isArray(raw.report.removed) ||
      !Array.isArray(raw.report.rejected)
    ) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_run_payload",
        message: "동기화 실행 보고서 배열 형식이 올바르지 않습니다.",
      };
    }
    const status = normalizeSkillsSyncStatus(raw.status);
    if (!status) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_run_payload",
        message: "동기화 실행 후 상태 형식이 올바르지 않습니다.",
      };
    }
    const report: SkillsSyncRunReport = {
      revision: readOptionalNumber(raw.report.revision),
      applied: raw.report.applied.filter((item): item is string => typeof item === "string"),
      removed: raw.report.removed.filter((item): item is string => typeof item === "string"),
      rejected: raw.report.rejected
        .map(normalizeRejectedItem)
        .filter((item): item is SkillsSyncRejectedItem => item !== null),
      fault: readOptionalString(raw.report.fault),
    };
    const reasons: string[] = [];
    if (report.fault) {
      reasons.push(`오류: ${report.fault}`);
    }
    if (report.rejected.length > 0) {
      reasons.push(
        `차단 ${report.rejected.length}건 (${report.rejected
          .map((item) => `${item.release}: ${item.reason}`)
          .join(", ")})`,
      );
    }
    if (status.lastError) {
      reasons.push(`${status.lastError.code}: ${status.lastError.message}`);
    }
    if (reasons.length === 0 && status.state !== "ok") {
      reasons.push(`상태: ${status.state}${status.reason ? ` (${status.reason})` : ""}`);
    }
    if (reasons.length > 0) {
      return { kind: "rejected", reasons, report, status };
    }
    return { kind: "succeeded", report, status };
  } catch {
    return { kind: "error", status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}

export async function fetchBotPinnedSkills(
  botId: string,
  signal?: AbortSignal,
): Promise<BotSkillsFetchResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "고정 스킬 목록을 불러오지 못했습니다.");
      return { kind: "error", status: res.status, code: err.code, message: err.message };
    }
    const raw = (await res.json().catch(() => null)) as unknown;
    if (!isRecord(raw)) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_skills_payload",
        message: "고정 스킬 응답 형식이 올바르지 않습니다.",
      };
    }
    const rows = Array.isArray(raw.skills)
      ? raw.skills
      : Array.isArray(raw.items)
        ? raw.items
        : null;
    if (!rows) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_skills_payload",
        message: "고정 스킬 목록 배열이 누락되었습니다.",
      };
    }
    const skills: BotPinnedSkill[] = [];
    for (const row of rows) {
      if (!isRecord(row)) continue;
      const normalized = normalizeBotPinnedSkill(row, botId);
      if (normalized) skills.push(normalized);
    }
    return { kind: "ready", skills };
  } catch {
    return { kind: "error", status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}

export async function importBotSkillZip(
  botId: string,
  payload: ImportBotSkillZipPayload,
  signal?: AbortSignal,
): Promise<{ readonly ok: true; readonly skill: BotPinnedSkill | null } | BotSkillMutationFailure> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/import`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        zipBase64: payload.zipBase64,
        ...(payload.fileName ? { fileName: payload.fileName } : {}),
        ...(payload.skillId ? { skillId: payload.skillId } : {}),
      }),
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 ZIP 등록에 실패했습니다.");
      return { ok: false, status: res.status, code: err.code, message: err.message };
    }
    const body = (await res.json().catch(() => null)) as unknown;
    const rawSkill = isRecord(body) && isRecord(body.skill) ? body.skill : null;
    return {
      ok: true,
      skill: rawSkill ? normalizeBotPinnedSkill(rawSkill, botId) : null,
    };
  } catch {
    return { ok: false, status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}

export async function unpinBotSkill(
  botId: string,
  skillId: string,
  signal?: AbortSignal,
): Promise<{ readonly ok: true; readonly removed: boolean } | BotSkillMutationFailure> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/${encodeURIComponent(skillId)}`,
      {
        method: "DELETE",
        credentials: "include",
        signal,
      },
    );
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 고정 해제에 실패했습니다.");
      return { ok: false, status: res.status, code: err.code, message: err.message };
    }
    const body = (await res.json().catch(() => null)) as unknown;
    const removed = isRecord(body) ? body.removed !== false : true;
    return { ok: true, removed };
  } catch {
    return { ok: false, status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}
