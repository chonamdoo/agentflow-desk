import type { BotEffectiveWriteScope, BotWriteScopeReason } from "@/generated/contracts";
import type { BotWriteMode } from "./bots-api";

export type BotEffectiveWriteScopeView =
  | {
      readonly kind: "known";
      readonly scope: BotEffectiveWriteScope;
      readonly configured: BotWriteMode;
    }
  | { readonly kind: "unrecognized"; readonly configured: BotWriteMode };

export interface BotWriteScopeLine {
  readonly label: string;
  readonly notice: string | null;
}

export const WRITE_SCOPE_ROW_LABEL = "기본 1:1 대화 권한";
const READ_ONLY_LABEL = "읽기 전용";
const WORKSPACE_WRITE_LABEL = "작업 폴더 수정";
const UNAVAILABLE_LABEL = "사용할 수 없음";

export const WRITE_SCOPE_NOTICE_REPO_TREE =
  "프로젝트 저장소에 연결된 봇은 1:1 대화에서 읽기 전용으로 동작합니다. 저장소를 바꾸려면 코딩 작업으로 맡기세요.";
export const WRITE_SCOPE_NOTICE_UNAVAILABLE =
  "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더를 고르세요.";
export const WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE =
  "프로젝트 저장소에 연결된 봇은 1:1 대화를 읽기 전용으로만 실행하는데, 이 프로바이더는 읽기 전용 실행을 지원하지 않아 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더로 바꾸세요.";
export const WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED =
  "작업 폴더를 확인하지 못해 이 봇의 1:1 대화는 읽기 전용으로만 실행하는데, 이 프로바이더는 읽기 전용 실행을 지원하지 않아 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더로 바꾸세요.";
export const WRITE_SCOPE_NOTICE_UNVERIFIED =
  "작업 폴더를 확인하지 못해 이 봇의 1:1 대화는 읽기 전용으로 동작합니다.";
export const WRITE_SCOPE_NOTICE_UNRECOGNIZED =
  "이 앱이 알아보지 못하는 권한 값이라 읽기 전용으로 표시합니다. 앱을 최신 버전으로 업데이트하세요.";
export const WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH =
  "이 봇의 1:1 대화는 설정과 달리 읽기 전용으로 동작합니다.";
export const WRITE_SCOPE_NOTICE_WRITE_MISMATCH =
  "이 봇의 1:1 대화는 설정과 달리 작업 폴더 수정이 허용됩니다.";

const WRITE_SCOPE_REASONS = {
  as_configured: true,
  repo_tree: true,
  workspace_unverified: true,
} satisfies Record<BotWriteScopeReason, true>;

function isReason(value: unknown): value is BotWriteScopeReason {
  return typeof value === "string" && Object.hasOwn(WRITE_SCOPE_REASONS, value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isKnownScope(value: unknown): value is BotEffectiveWriteScope {
  if (!isRecord(value) || !isRecord(value.direct)) return false;
  const direct = value.direct;
  switch (direct.mode) {
    case "workspace_write":
      return true;
    case "read_only":
      return isReason(direct.reason);
    case "unavailable":
      return (
        isReason(direct.reason) && typeof direct.blockedBy === "string" && direct.blockedBy !== ""
      );
    default:
      return false;
  }
}

export function readEffectiveWriteScope(
  value: unknown,
  configured: BotWriteMode,
): BotEffectiveWriteScopeView | undefined {
  if (value === undefined) return undefined;
  return isKnownScope(value)
    ? { kind: "known", scope: value, configured }
    : { kind: "unrecognized", configured };
}

function unreachable(value: never): never {
  throw new Error(`unhandled write scope variant: ${JSON.stringify(value)}`);
}

function readOnlyNotice(reason: BotWriteScopeReason, configured: BotWriteMode): string | null {
  switch (reason) {
    case "as_configured":
      return configured === "read_only" ? null : WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH;
    case "repo_tree":
      return WRITE_SCOPE_NOTICE_REPO_TREE;
    case "workspace_unverified":
      return WRITE_SCOPE_NOTICE_UNVERIFIED;
    default:
      return unreachable(reason);
  }
}

function unavailableNotice(reason: BotWriteScopeReason): string {
  switch (reason) {
    case "as_configured":
      return WRITE_SCOPE_NOTICE_UNAVAILABLE;
    case "repo_tree":
      return WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE;
    case "workspace_unverified":
      return WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED;
    default:
      return unreachable(reason);
  }
}

export function describeWriteScope(
  view: BotEffectiveWriteScopeView | undefined,
  readOnlyProviders: readonly string[] = [],
): BotWriteScopeLine | null {
  if (!view) return null;
  if (view.kind === "unrecognized") {
    return { label: READ_ONLY_LABEL, notice: WRITE_SCOPE_NOTICE_UNRECOGNIZED };
  }
  const direct = view.scope.direct;
  switch (direct.mode) {
    case "workspace_write":
      return {
        label: WORKSPACE_WRITE_LABEL,
        notice: view.configured === "workspace_write" ? null : WRITE_SCOPE_NOTICE_WRITE_MISMATCH,
      };
    case "read_only":
      return { label: READ_ONLY_LABEL, notice: readOnlyNotice(direct.reason, view.configured) };
    case "unavailable": {
      const notice = unavailableNotice(direct.reason);
      return {
        label: UNAVAILABLE_LABEL,
        notice:
          readOnlyProviders.length > 0
            ? `${notice} 지원하는 프로바이더: ${readOnlyProviders.join(", ")}`
            : notice,
      };
    }
    default:
      return unreachable(direct);
  }
}
