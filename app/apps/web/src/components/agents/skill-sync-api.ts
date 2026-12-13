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
  readonly rejected: readonly string[];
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

export type SkillApiFailure = {
  readonly ok: false;
  readonly status: number;
  readonly code: string;
  readonly error: string;
};

const OFFLINE_ERROR = "서버에 연결할 수 없습니다.";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

async function readErrorPayload(
  res: Response,
  fallback: string,
): Promise<{ readonly code: string; readonly error: string }> {
  const payload = (await res.json().catch(() => null)) as {
    code?: unknown;
    error?: unknown;
    message?: unknown;
  } | null;
  const nestedError =
    payload && typeof payload.error === "object" && payload.error !== null
      ? (payload.error as { code?: unknown; message?: unknown })
      : null;
  const code =
    typeof payload?.code === "string"
      ? payload.code
      : typeof nestedError?.code === "string"
        ? nestedError.code
        : `http_${res.status}`;
  const error =
    typeof payload?.message === "string" && payload.message.trim().length > 0
      ? payload.message
      : typeof nestedError?.message === "string" && nestedError.message.trim().length > 0
        ? nestedError.message
        : typeof payload?.error === "string" && payload.error.trim().length > 0
          ? payload.error
          : fallback;
  return { code, error };
}

function asStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === "string");
}

function normalizeErrorView(raw: unknown): SkillsSyncErrorView | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.code !== "string" || typeof obj.message !== "string") return null;
  return {
    code: obj.code,
    message: obj.message,
    at: typeof obj.at === "string" ? obj.at : "",
  };
}

function normalizeSkillsSyncStatus(raw: unknown): SkillsSyncStatus | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const state = typeof obj.state === "string" ? obj.state.trim() : "";
  if (!state) return null;
  return {
    enabled: obj.enabled === true,
    server: typeof obj.server === "string" ? obj.server : null,
    channel: typeof obj.channel === "string" ? obj.channel : null,
    lastAcceptedRevision:
      typeof obj.lastAcceptedRevision === "number" ? obj.lastAcceptedRevision : null,
    lastSigner: typeof obj.lastSigner === "string" ? obj.lastSigner : null,
    lastSyncAt: typeof obj.lastSyncAt === "string" ? obj.lastSyncAt : null,
    state,
    reason: typeof obj.reason === "string" ? obj.reason : null,
    lastError: normalizeErrorView(obj.lastError),
    ttlMs: typeof obj.ttlMs === "number" ? obj.ttlMs : null,
    trustedKeys: asStringArray(obj.trustedKeys),
    applied: Array.isArray(obj.applied) ? (obj.applied as SkillsSyncAppliedItem[]) : [],
    removed: Array.isArray(obj.removed) ? (obj.removed as SkillsSyncRemovedItem[]) : [],
    rejected: Array.isArray(obj.rejected) ? (obj.rejected as SkillsSyncRejectedItem[]) : [],
  };
}

function normalizeBotPinnedSkill(raw: unknown, fallbackBotId: string): BotPinnedSkill | null {
  if (!raw || typeof raw !== "object") return null;
  const row = raw as Record<string, unknown>;
  const rawSkillId = typeof row.skillId === "string" ? row.skillId.trim() : "";
  const rawName = typeof row.name === "string" ? row.name.trim() : "";
  const skillId = rawSkillId || rawName;
  const name = rawName || rawSkillId;
  if (!skillId || !name) return null;
  return {
    botId: typeof row.botId === "string" && row.botId.trim() ? row.botId : fallbackBotId,
    skillId,
    name,
    description: typeof row.description === "string" ? row.description : "",
    ...(typeof row.argumentHint === "string" && row.argumentHint.trim()
      ? { argumentHint: row.argumentHint.trim() }
      : {}),
    gitCommit: typeof row.gitCommit === "string" ? row.gitCommit : "",
    treeSha256: typeof row.treeSha256 === "string" ? row.treeSha256 : "",
    version: typeof row.version === "string" && row.version.trim() ? row.version.trim() : null,
    origin: typeof row.origin === "string" && row.origin.trim() ? row.origin.trim() : "owner",
    pinnedBy:
      typeof row.pinnedBy === "string" && row.pinnedBy.trim() ? row.pinnedBy.trim() : "owner",
    pinnedAt: typeof row.pinnedAt === "number" ? row.pinnedAt : null,
    triggers: asStringArray(row.triggers),
    allowedTools: asStringArray(row.allowedTools),
    instructionsBytes: typeof row.instructionsBytes === "number" ? row.instructionsBytes : 0,
  };
}

export async function fetchSkillsSyncStatus(
  signal?: AbortSignal,
): Promise<{ readonly ok: true; readonly status: SkillsSyncStatus } | SkillApiFailure> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/status`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "스킬 동기화 상태를 불러오지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    const raw = await res.json().catch(() => null);
    const status = normalizeSkillsSyncStatus(raw);
    if (!status) {
      return {
        ok: false,
        status: res.status,
        code: "invalid_status_payload",
        error: "스킬 동기화 상태 응답 형식이 올바르지 않습니다.",
      };
    }
    return { ok: true, status };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function fetchSkillsSyncProposals(
  signal?: AbortSignal,
): Promise<{ readonly ok: true; readonly data: SkillsSyncProposalsPayload } | SkillApiFailure> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/proposals`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "스킬 교체 제안을 불러오지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    const raw = await res.json().catch(() => null);
    if (!isRecord(raw) || !Array.isArray(raw.proposals)) {
      return {
        ok: false,
        status: res.status,
        code: "invalid_proposals_payload",
        error: "스킬 교체 제안 응답 형식이 올바르지 않습니다.",
      };
    }
    return {
      ok: true,
      data: {
        channel: typeof raw.channel === "string" ? raw.channel : null,
        lastAcceptedRevision:
          typeof raw.lastAcceptedRevision === "number" ? raw.lastAcceptedRevision : null,
        proposals: raw.proposals as SkillsSyncProposal[],
      },
    };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function runSkillsSyncNow(): Promise<
  | {
      readonly ok: true;
      readonly ran: true;
      readonly report: SkillsSyncRunReport;
      readonly status: SkillsSyncStatus;
    }
  | SkillApiFailure
> {
  try {
    const res = await fetch(`${serverOrigin}/api/skills/sync/run`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({}),
    });
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "스킬 동기화를 실행하지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    const raw = await res.json().catch(() => null);
    if (!isRecord(raw)) {
      return {
        ok: false,
        status: res.status,
        code: "invalid_sync_payload",
        error: "스킬 동기화 실행 응답 형식이 올바르지 않습니다.",
      };
    }
    const status = normalizeSkillsSyncStatus(raw.status);
    if (!status) {
      return {
        ok: false,
        status: res.status,
        code: "invalid_status_payload",
        error: "스킬 동기화 실행 응답에 유효한 상태가 없습니다.",
      };
    }
    if (raw.ran !== true) {
      return {
        ok: false,
        status: res.status,
        code: "sync_not_ran",
        error: "스킬 동기화가 실행되지 않았습니다.",
      };
    }
    if (
      !isRecord(raw.report) ||
      !Array.isArray(raw.report.applied) ||
      !Array.isArray(raw.report.removed) ||
      !Array.isArray(raw.report.rejected)
    ) {
      return {
        ok: false,
        status: res.status,
        code: "invalid_report_payload",
        error: "스킬 동기화 실행 보고서가 누락되었거나 올바르지 않습니다.",
      };
    }
    return {
      ok: true,
      ran: true,
      report: {
        revision: typeof raw.report.revision === "number" ? raw.report.revision : null,
        applied: asStringArray(raw.report.applied),
        removed: asStringArray(raw.report.removed),
        rejected: asStringArray(raw.report.rejected),
        fault: typeof raw.report.fault === "string" ? raw.report.fault : null,
      },
      status,
    };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function fetchBotPinnedSkills(
  botId: string,
  signal?: AbortSignal,
): Promise<{ readonly ok: true; readonly skills: BotPinnedSkill[] } | SkillApiFailure> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "고정 스킬 목록을 불러오지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    const payload = (await res.json().catch(() => null)) as {
      skills?: unknown[];
      items?: unknown[];
    } | null;
    const rawRows = Array.isArray(payload?.skills)
      ? payload.skills
      : Array.isArray(payload?.items)
        ? payload.items
        : [];
    const skills = rawRows
      .map((row) => normalizeBotPinnedSkill(row, botId))
      .filter((row): row is BotPinnedSkill => row !== null);
    return { ok: true, skills };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function importBotSkillZip(
  botId: string,
  input: ImportBotSkillZipPayload,
): Promise<{ readonly ok: true; readonly skill: BotPinnedSkill | null } | SkillApiFailure> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/import`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(input),
    });
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "스킬 ZIP을 가져오지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    const body = (await res.json().catch(() => null)) as { skill?: unknown } | null;
    return {
      ok: true,
      skill: normalizeBotPinnedSkill(body?.skill, botId),
    };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function unpinBotSkill(
  botId: string,
  skillId: string,
): Promise<{ readonly ok: true; readonly skillId: string } | SkillApiFailure> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/${encodeURIComponent(skillId)}`,
      {
        method: "DELETE",
        credentials: "include",
      },
    );
    if (!res.ok) {
      const parsed = await readErrorPayload(res, "스킬 고정을 해제하지 못했습니다.");
      return { ok: false, status: res.status, ...parsed };
    }
    return { ok: true, skillId };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}
