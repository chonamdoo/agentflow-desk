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
    const raw = (await res.json()) as Partial<SkillsSyncStatus>;
    return {
      ok: true,
      status: {
        enabled: raw.enabled === true,
        server: typeof raw.server === "string" ? raw.server : null,
        channel: typeof raw.channel === "string" ? raw.channel : null,
        lastAcceptedRevision:
          typeof raw.lastAcceptedRevision === "number" ? raw.lastAcceptedRevision : null,
        lastSigner: typeof raw.lastSigner === "string" ? raw.lastSigner : null,
        lastSyncAt: typeof raw.lastSyncAt === "string" ? raw.lastSyncAt : null,
        state: typeof raw.state === "string" ? raw.state : "disabled",
        reason: typeof raw.reason === "string" ? raw.reason : null,
        lastError: raw.lastError ?? null,
        ttlMs: typeof raw.ttlMs === "number" ? raw.ttlMs : null,
        trustedKeys: asStringArray(raw.trustedKeys),
        applied: Array.isArray(raw.applied) ? raw.applied : [],
        removed: Array.isArray(raw.removed) ? raw.removed : [],
        rejected: Array.isArray(raw.rejected) ? raw.rejected : [],
      },
    };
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
    const raw = (await res.json()) as Partial<SkillsSyncProposalsPayload>;
    return {
      ok: true,
      data: {
        channel: typeof raw.channel === "string" ? raw.channel : null,
        lastAcceptedRevision:
          typeof raw.lastAcceptedRevision === "number" ? raw.lastAcceptedRevision : null,
        proposals: Array.isArray(raw.proposals) ? raw.proposals : [],
      },
    };
  } catch {
    return { ok: false, status: 0, code: "offline", error: OFFLINE_ERROR };
  }
}

export async function runSkillsSyncNow(): Promise<
  | {
      readonly ok: true;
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
    const raw = (await res.json()) as {
      report?: Partial<SkillsSyncRunReport>;
      status?: SkillsSyncStatus;
    };
    return {
      ok: true,
      report: {
        revision: typeof raw.report?.revision === "number" ? raw.report.revision : null,
        applied: asStringArray(raw.report?.applied),
        removed: asStringArray(raw.report?.removed),
        rejected: asStringArray(raw.report?.rejected),
        fault: typeof raw.report?.fault === "string" ? raw.report.fault : null,
      },
      status: raw.status ?? {
        enabled: false,
        server: null,
        channel: null,
        lastAcceptedRevision: null,
        lastSigner: null,
        lastSyncAt: null,
        state: "disabled",
        reason: null,
        lastError: null,
        ttlMs: null,
        trustedKeys: [],
        applied: [],
        removed: [],
        rejected: [],
      },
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
