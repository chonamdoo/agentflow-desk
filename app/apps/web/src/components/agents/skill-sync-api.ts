import {
  type BotPinnedSkill,
  BotPinnedSkillsListResponseSchema,
  type ImportBotSkillZipPayload,
  ImportBotSkillZipPayloadSchema,
  ImportBotSkillZipResponseSchema,
  type InstallBotSkillReleasePayload,
  InstallBotSkillReleasePayloadSchema,
  type InstallBotSkillReleaseResponse,
  InstallBotSkillReleaseResponseSchema,
  normalizeBotPinnedSkillWire,
  type SkillsSyncProposalsPayload,
  SkillsSyncProposalsResponseSchema,
  type SkillsSyncRunReport,
  SkillsSyncRunResponseSchema,
  type SkillsSyncStatus,
  SkillsSyncStatusSchema,
  UnpinBotSkillResponseSchema,
} from "@codeden/contracts";
import { serverOrigin } from "@/lib/api";
import { botFetch, explainDeviceRefusal } from "@/lib/view-only";

export type {
  BotPinnedSkill,
  ImportBotSkillZipPayload,
  InstallBotSkillReleasePayload,
  InstallBotSkillReleaseResponse,
  SkillsSyncProposalsPayload,
  SkillsSyncRunReport,
  SkillsSyncStatus,
};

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
    const parsed = SkillsSyncStatusSchema.safeParse(raw);
    if (!parsed.success) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_status_payload",
        message: "스킬 동기화 상태 응답 형식이 올바르지 않습니다.",
      };
    }
    return { kind: "ready", data: parsed.data };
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
    const parsed = SkillsSyncProposalsResponseSchema.safeParse(raw);
    if (!parsed.success) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_proposals_payload",
        message: "스킬 동기화 제안 응답 형식이 올바르지 않습니다.",
      };
    }
    return { kind: "ready", data: parsed.data };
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
    if (isRecord(raw) && raw.ran === false) {
      return {
        kind: "error",
        status: res.status,
        code: "sync_not_executed",
        message: "서버가 실제 동기화 실행(ran: true)을 완료하지 않았습니다.",
      };
    }
    const parsed = SkillsSyncRunResponseSchema.safeParse(raw);
    if (!parsed.success) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_run_payload",
        message: "스킬 동기화 실행 응답 형식이 올바르지 않습니다.",
      };
    }
    const { report, status } = parsed.data;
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
    const res = await botFetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      const err = await readErrorPayload(res, "고정 스킬 목록을 불러오지 못했습니다.");
      return {
        kind: "error",
        status: res.status,
        code: err.code,
        message: explainDeviceRefusal(res, err.code, err.message) ?? err.message,
      };
    }
    const raw = (await res.json().catch(() => null)) as unknown;
    const parsed = BotPinnedSkillsListResponseSchema.safeParse(raw);
    if (!parsed.success) {
      return {
        kind: "error",
        status: res.status,
        code: "invalid_skills_payload",
        message: "고정 스킬 응답 형식이 올바르지 않습니다.",
      };
    }
    const rows = parsed.data.skills ?? parsed.data.items ?? [];
    const skills: BotPinnedSkill[] = [];
    for (const row of rows) {
      const normalized = normalizeBotPinnedSkillWire(row, botId);
      if (!normalized) {
        return {
          kind: "error",
          status: res.status,
          code: "invalid_skills_payload",
          message: "고정 스킬 항목 형식이 올바르지 않습니다.",
        };
      }
      skills.push(normalized);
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
  const checkedPayload = ImportBotSkillZipPayloadSchema.safeParse(payload);
  if (!checkedPayload.success) {
    return {
      ok: false,
      status: 400,
      code: "invalid_import_payload",
      message: "스킬 ZIP 요청 형식이 올바르지 않습니다.",
    };
  }
  try {
    const res = await botFetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/import`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(checkedPayload.data),
        signal,
      },
    );
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 ZIP 등록에 실패했습니다.");
      return {
        ok: false,
        status: res.status,
        code: err.code,
        message: explainDeviceRefusal(res, err.code, err.message) ?? err.message,
      };
    }
    const body = (await res.json().catch(() => null)) as unknown;
    const parsed = ImportBotSkillZipResponseSchema.safeParse(body);
    return {
      ok: true,
      skill: parsed.success ? normalizeBotPinnedSkillWire(parsed.data.skill, botId) : null,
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
    const res = await botFetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/${encodeURIComponent(skillId)}`,
      {
        method: "DELETE",
        credentials: "include",
        signal,
      },
    );
    if (!res.ok) {
      const err = await readErrorPayload(res, "스킬 고정 해제에 실패했습니다.");
      return {
        ok: false,
        status: res.status,
        code: err.code,
        message: explainDeviceRefusal(res, err.code, err.message) ?? err.message,
      };
    }
    const body = (await res.json().catch(() => null)) as unknown;
    const parsed = UnpinBotSkillResponseSchema.safeParse(body);
    return { ok: true, removed: parsed.success ? parsed.data.removed !== false : true };
  } catch {
    return { ok: false, status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}

export async function installBotSkillRelease(
  botId: string,
  payload: InstallBotSkillReleasePayload,
  signal?: AbortSignal,
): Promise<
  | { readonly ok: true; readonly installed: InstallBotSkillReleaseResponse }
  | BotSkillMutationFailure
> {
  const checkedPayload = InstallBotSkillReleasePayloadSchema.safeParse(payload);
  if (!checkedPayload.success) {
    return {
      ok: false,
      status: 400,
      code: "invalid_release_payload",
      message:
        checkedPayload.error.issues[0]?.message ??
        "Invalid verified skill release request payload.",
    };
  }
  try {
    const res = await botFetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/skills/install-release`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          id: checkedPayload.data.id,
          version: checkedPayload.data.version,
          expectedTreeSha256: checkedPayload.data.expectedTreeSha256.toLowerCase(),
        }),
        signal,
      },
    );
    if (!res.ok) {
      const err = await readErrorPayload(res, "Failed to install verified skill release.");
      return {
        ok: false,
        status: res.status,
        code: err.code,
        message: explainDeviceRefusal(res, err.code, err.message) ?? err.message,
      };
    }
    const body = (await res.json().catch(() => null)) as unknown;
    const parsed = InstallBotSkillReleaseResponseSchema.safeParse(body);
    return {
      ok: true,
      installed: parsed.success
        ? parsed.data
        : {
            ok: true,
            botId,
            skillId: checkedPayload.data.id,
            version: checkedPayload.data.version,
            treeSha256: checkedPayload.data.expectedTreeSha256.toLowerCase(),
          },
    };
  } catch {
    return { ok: false, status: 0, code: "offline", message: OFFLINE_ERROR };
  }
}
