import type {
  ProviderCliAutoUpdateStatus,
  ProviderCliPostUpdateCheck,
  ProviderCliUpdateCheckStatus,
  ProviderCliUpdateOutcome,
  ProviderCliUpdateOutcomeDetail,
  ProviderCliUpdateRecord,
  ProviderCliUpdateStatus,
} from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api";

export type CliUpdateTone = "done" | "idle" | "failed" | "needs";

export type PostUpdateCheckDomain =
  | "login"
  | "accounts"
  | "sessions"
  | "drafts"
  | "models"
  | "permissions"
  | "mcp"
  | "skills"
  | "other";

export type PostUpdateItemState = "ok" | "needs" | "unverified";

export interface PostUpdateCheckItem {
  readonly domain: PostUpdateCheckDomain;
  readonly label: string;
  readonly state: PostUpdateItemState;
  readonly detail: string | null;
}

export const POST_UPDATE_CHECK_DOMAINS: readonly {
  readonly domain: PostUpdateCheckDomain;
  readonly label: string;
  readonly keywords: readonly string[];
}[] = [
  { domain: "login", label: "로그인", keywords: ["login", "auth", "로그인", "인증"] },
  { domain: "accounts", label: "계정", keywords: ["account", "계정"] },
  { domain: "sessions", label: "세션 재개", keywords: ["session", "세션", "대화"] },
  { domain: "drafts", label: "초안", keywords: ["draft", "초안"] },
  { domain: "models", label: "모델 목록", keywords: ["model", "모델"] },
  { domain: "permissions", label: "실행 권한", keywords: ["permission", "autonomy", "권한"] },
  { domain: "mcp", label: "MCP 연결", keywords: ["mcp"] },
  { domain: "skills", label: "스킬", keywords: ["skill", "스킬"] },
];

export const AUTO_UPDATE_CONSENT_SUMMARY =
  "공식 안정판이 나온 지 24시간이 지나고 진행 중인 작업과 승인 대기가 없을 때 자동으로 설치합니다.";

export const AUTO_UPDATE_CONSENT_RETRY_NOTE =
  "일시 오류만 하루 뒤 한 번 다시 시도합니다. 권한·출처·설치 결과 오류나 설치 후 확인 이상이 생기면 자동 업데이트를 일시 중지합니다.";

export function resolveCheckStatus(
  status: ProviderCliUpdateStatus | undefined,
): ProviderCliUpdateCheckStatus {
  if (!status) return "unavailable";
  if (status.checkStatus) return status.checkStatus;
  if (status.newVersionAvailable === true) return "update_available";
  if (status.newVersionAvailable === false && status.latestVersion) return "up_to_date";
  return "unavailable";
}

export function checkStatusLabel(
  checkStatus: ProviderCliUpdateCheckStatus,
  latestVersion: string | null | undefined,
): string {
  switch (checkStatus) {
    case "up_to_date":
      return "최신";
    case "update_available":
      return latestVersion ? `새 버전 있음 (${latestVersion})` : "새 버전 있음";
    case "unsupported_install_method":
      return "지원하지 않는 설치 방식";
    case "unavailable":
    case "unknown":
      return "새 판 확인 불가";
  }
}

export function checkStatusTone(checkStatus: ProviderCliUpdateCheckStatus): CliUpdateTone {
  switch (checkStatus) {
    case "up_to_date":
      return "done";
    case "update_available":
      return "needs";
    case "unsupported_install_method":
      return "failed";
    case "unavailable":
    case "unknown":
      return "idle";
  }
}

export function installMethodLabel(method: string | null | undefined): string | null {
  if (!method) return null;
  switch (method.trim().toLowerCase()) {
    case "native":
      return "공식 설치";
    case "npm":
      return "npm";
    case "homebrew":
    case "brew":
      return "Homebrew";
    case "nix":
      return "Nix";
    case "snap":
      return "Snap";
    case "system_package":
      return "시스템 패키지";
    case "unknown":
      return "설치 방식 확인 불가";
    default:
      return method;
  }
}

export function formatIsoTimestamp(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) return iso;
  const date = new Date(parsed);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function outcomeLabel(outcome: ProviderCliUpdateOutcome): string {
  switch (outcome) {
    case "updated":
      return "업데이트됨";
    case "unchanged":
      return "최신 상태";
    case "failed":
      return "업데이트 실패";
    case "unknown":
      return "결과 확인 불가";
  }
}

export function outcomeTone(outcome: ProviderCliUpdateOutcome): CliUpdateTone {
  switch (outcome) {
    case "updated":
      return "done";
    case "unchanged":
      return "idle";
    case "failed":
      return "failed";
    case "unknown":
      return "needs";
  }
}

export function outcomeDetailLabel(
  detail: ProviderCliUpdateOutcomeDetail | null | undefined,
): string | null {
  if (!detail) return null;
  switch (detail) {
    case "upgraded":
      return "버전 상향 확인";
    case "unchanged":
      return "버전 변경 없음";
    case "downgraded":
      return "버전이 낮아져 실패로 기록했습니다";
    case "binary_path_changed":
      return "설치 전후 실행 파일 경로가 달라졌습니다";
    case "auth_or_source_error":
      return "인증·권한 또는 배포 출처 검증에 실패했습니다";
    case "transient_network":
      return "일시 네트워크 오류로 설치를 마치지 못했습니다";
    case "timeout":
      return "설치 제한 시간(600초)을 초과했습니다";
    case "estop_active":
      return "전체 정지로 설치를 중단했습니다";
    case "server_restarted":
      return "설치 중 서버가 재기동되어 결과를 확정하지 못했습니다";
    case "nonzero_exit":
      return "설치 명령이 오류 코드로 종료했습니다";
    case "version_unparseable":
      return "설치 후 버전을 해석하지 못했습니다";
    case "unknown":
      return "세부 결과를 확인하지 못했습니다";
  }
}

export function deferReasonLabel(reason: string | null | undefined): string | null {
  if (!reason) return null;
  switch (reason.trim().toLowerCase()) {
    case "af_run_active":
      return "진행 중인 af 작업 종료 대기 (af_run_active)";
    case "provider_turn_running":
      return "실행 중인 대화 턴 종료 대기 (provider_turn_running)";
    case "approval_pending":
      return "승인 대기 완료 후 설치 (approval_pending)";
    case "auth_in_progress":
      return "공식 CLI 로그인 진행 중 (auth_in_progress)";
    case "state_unknown":
      return "작업 상태 확인 불가로 보류 (state_unknown)";
    case "release_soak_pending":
      return "공식 배포 후 24시간 출시 대기 중 (release_soak_pending)";
    case "retry_backoff":
      return "일시 오류 후 24시간 재시도 대기 중 (retry_backoff)";
    case "host_boot_hold":
      return "호스트 보류 상태로 대기 중 (host_boot_hold)";
    case "estop_active":
      return "전체 정지가 켜져 있어 대기 중 (estop_active)";
    case "provider_disabled":
      return "프로바이더가 꺼져 있어 대기 중 (provider_disabled)";
    case "not_installed":
      return "CLI가 설치되지 않았거나 손상됨 (not_installed)";
    case "unsupported_install_method":
      return "지원하지 않는 설치 방식 (unsupported_install_method)";
    case "update_in_progress":
      return "업데이트 설치가 진행 중입니다 (update_in_progress)";
    default:
      return `업데이트 보류 (${reason})`;
  }
}

export function autoPausedReasonLabel(reason: string | null | undefined): string | null {
  if (!reason) return null;
  switch (reason.trim().toLowerCase()) {
    case "downgraded":
      return "버전 하향 감지로 자동 업데이트를 일시 중지했습니다.";
    case "binary_path_changed":
      return "실행 파일 경로 변경 감지로 자동 업데이트를 일시 중지했습니다.";
    case "auth_or_source_error":
      return "인증·권한 또는 출처 오류로 자동 업데이트를 일시 중지했습니다.";
    case "post_update_check_degraded":
    case "post_update_check_unverified":
      return "설치 후 기능 확인에서 이상이 발견되어 자동 업데이트를 일시 중지했습니다.";
    default:
      return `자동 업데이트가 일시 중지되었습니다 (${reason}).`;
  }
}

export function buildRecoveryGuidance(
  lastUpdate: ProviderCliUpdateRecord | null | undefined,
  autoUpdate: ProviderCliAutoUpdateStatus | null | undefined,
  checkStatus: ProviderCliUpdateCheckStatus,
): string | null {
  if (checkStatus === "unsupported_install_method") {
    return "현재 설치 방식은 자동·수동 CLI 갱신을 지원하지 않습니다. 공식 설치 방식으로 전환한 뒤 다시 확인하세요.";
  }
  if (autoUpdate?.autoPausedReason) {
    return "원인을 점검한 뒤 수동으로 다시 업데이트하거나 자동 업데이트를 껐다가 다시 켜면 일시 중지가 해제됩니다.";
  }
  if (!lastUpdate || (lastUpdate.outcome !== "failed" && lastUpdate.outcome !== "unknown")) {
    return null;
  }
  if (lastUpdate.failureClass === "transient") {
    if (autoUpdate?.effectiveEnabled && autoUpdate.retryCount < autoUpdate.maxRetries) {
      const nextAt = formatIsoTimestamp(autoUpdate.nextEligibleAt);
      return nextAt
        ? `일시 오류입니다. 자동 업데이트가 ${nextAt} 이후 한 번만 다시 시도합니다. 지금 수동으로 다시 시도할 수도 있습니다.`
        : "일시 오류입니다. 하루 뒤 한 번만 자동 재시도하거나 지금 수동으로 다시 시도할 수 있습니다.";
    }
    return "일시 오류로 설치하지 못했습니다. 네트워크를 확인한 뒤 수동으로 다시 시도하세요.";
  }
  if (lastUpdate.outcomeDetail === "timeout" || lastUpdate.outcomeDetail === "server_restarted") {
    return "설치가 중간에 끊겨 결과를 확정하지 못했습니다. 자동 재시도를 멈췄으니 설치 상태와 버전을 확인한 뒤 수동으로 진행하세요.";
  }
  if (lastUpdate.outcomeDetail === "estop_active") {
    return "전체 정지로 설치를 중단했습니다. 전체 정지를 해제하고 설치 상태를 확인한 뒤 다시 진행하세요.";
  }
  if (lastUpdate.outcomeDetail === "binary_path_changed") {
    return "PATH에 다른 실행 파일이 잡혔습니다. 초기 설정 진단에서 실행 경로를 확인하세요.";
  }
  if (lastUpdate.outcomeDetail === "auth_or_source_error") {
    return "설치 권한 또는 공식 배포 출처를 확인한 뒤 수동으로 다시 시도하세요.";
  }
  return "자동 재시도는 실행하지 않습니다. 공식 CLI 설치 상태를 확인한 뒤 수동으로 다시 시도하세요.";
}

export function buildPostUpdateCheckItems(
  check: ProviderCliPostUpdateCheck | null | undefined,
): PostUpdateCheckItem[] {
  if (!check) return [];
  const normalizedIssues = check.issues.map((issue, idx) => ({
    idx,
    raw: issue,
    lower: issue.toLowerCase(),
  }));
  const matchedIndices = new Set<number>();
  const items: PostUpdateCheckItem[] = POST_UPDATE_CHECK_DOMAINS.map((spec) => {
    const matched = normalizedIssues.filter((issue) =>
      spec.keywords.some((kw) => issue.lower.includes(kw)),
    );
    for (const item of matched) matchedIndices.add(item.idx);
    const state: PostUpdateItemState =
      matched.length > 0 ? "needs" : check.status === "passed" ? "ok" : "unverified";
    return {
      domain: spec.domain,
      label: spec.label,
      state,
      detail: matched.length > 0 ? matched.map((m) => m.raw).join(" · ") : null,
    };
  });
  const unmatched = normalizedIssues.filter((issue) => !matchedIndices.has(issue.idx));
  if (unmatched.length > 0) {
    items.push({
      domain: "other",
      label: "기타",
      state: "needs",
      detail: unmatched.map((m) => m.raw).join(" · "),
    });
  }
  return items;
}

export function postUpdateCheckStatusLabel(status: ProviderCliPostUpdateCheck["status"]): {
  label: string;
  tone: CliUpdateTone;
} {
  switch (status) {
    case "passed":
      return { label: "설치 후 확인 완료", tone: "done" };
    case "degraded":
      return { label: "일부 항목 확인 필요", tone: "needs" };
    case "unverified":
      return { label: "설치 후 확인 미완료", tone: "idle" };
  }
}

export function formatCliUpdateError(error: unknown): string {
  if (error instanceof ApiRequestError) {
    if (error.deferReason) {
      return deferReasonLabel(error.deferReason) ?? error.message;
    }
    if (error.exitCode === 78) {
      return "진행 중인 af 작업이 있어 재설치할 수 없습니다. 작업을 마친 뒤 다시 시도해 주세요.";
    }
    switch (error.code) {
      case "host_boot_hold":
        return "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.";
      case "estop_active":
        return "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.";
      case "provider_disabled":
        return "이 프로바이더가 꺼져 있어 업데이트할 수 없습니다.";
      case "provider_not_installed":
        return "프로바이더 CLI가 설치되어 있지 않습니다.";
      case "provider_update_unsupported":
        return "지원하지 않는 설치 방식이어서 업데이트를 시작할 수 없습니다.";
      case "provider_update_in_progress":
        return "이미 이 프로바이더의 CLI 업데이트가 진행 중입니다.";
      case "owner_required":
      case "forbidden":
        return "소유자 권한이 있는 데스크톱 세션에서만 변경할 수 있습니다.";
      case "kit_upgrade_blocked":
        return "진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked).";
      case "network":
        return "서버에 연결할 수 없습니다. 연결을 확인한 뒤 다시 시도하세요.";
      default:
        return error.message;
    }
  }
  return error instanceof Error ? error.message : String(error);
}

export function deduplicateCliUpdateProviders<
  T extends { id: string; executablePath?: string | null },
>(items: readonly T[]): T[] {
  const seenPaths = new Set<string>();
  const seenIds = new Set<string>();
  const out: T[] = [];
  for (const item of items) {
    const normId = item.id.trim().toLowerCase();
    if (!normId || seenIds.has(normId)) continue;
    const normPath = item.executablePath?.trim();
    if (normPath && seenPaths.has(normPath)) continue;
    seenIds.add(normId);
    if (normPath) seenPaths.add(normPath);
    out.push(item);
  }
  return out;
}
