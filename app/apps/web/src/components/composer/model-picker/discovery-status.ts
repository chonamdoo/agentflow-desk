import type {
  OmittedModelReasonSummary,
  ProviderCapabilities,
  RefreshModelsResponse,
} from "@codeden/contracts";

export type ProviderDiscoveryNoticeKind =
  | "none"
  | "auth_required"
  | "all_omitted"
  | "unavailable"
  | "partial_omitted";

export type ProviderDiscoverySummary =
  | { readonly kind: "none" }
  | {
      readonly kind: "auth_required";
      readonly failureKind: "auth_required";
      readonly title: string;
      readonly detail: string;
    }
  | {
      readonly kind: "all_omitted";
      readonly failureKind: "all_omitted";
      readonly title: string;
      readonly detail: string;
      readonly omittedCount: number;
      readonly reasonsText: string | null;
      readonly reasons: readonly OmittedModelReasonSummary[];
    }
  | {
      readonly kind: "unavailable";
      readonly failureKind: string;
      readonly title: string;
      readonly detail: string;
    }
  | {
      readonly kind: "partial_omitted";
      readonly title: string;
      readonly detail: string | null;
      readonly omittedCount: number;
      readonly reasonsText: string | null;
      readonly reasons: readonly OmittedModelReasonSummary[];
    };

function localizeDiscoveryError(
  error: string | null | undefined,
  lang: "ko" | "en",
): string | null {
  const trimmed = error?.trim();
  if (!trimmed) return null;
  if (lang === "ko") {
    switch (trimmed) {
      case "Authentication required":
        return "로그인이 필요해요";
      case "Provider CLI timed out":
        return "모델 목록 조회 시간이 초과됐어요";
      case "Provider CLI unavailable":
        return "프로바이더 CLI를 찾을 수 없어요";
      case "All discovered models were filtered":
        return "불러온 모델이 모두 목록에서 제외됐어요";
      case "Model discovery failed":
        return "모델 목록을 불러오지 못했어요";
      default:
        return trimmed;
    }
  }
  switch (trimmed) {
    case "Authentication required":
      return "Authentication required";
    case "Provider CLI timed out":
      return "Provider CLI timed out";
    case "Provider CLI unavailable":
      return "Provider CLI unavailable";
    case "All discovered models were filtered":
      return "All discovered models were filtered";
    case "Model discovery failed":
      return "Model discovery failed";
    default:
      return trimmed;
  }
}

function localizeOmittedReason(reason: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (reason) {
      case "invalid_entry":
        return "형식 오류 항목";
      case "empty_id":
        return "모델 ID 비어 있음";
      case "invalid_id":
        return "허용되지 않은 모델 ID";
      case "duplicate_id":
        return "중복 모델 ID";
      case "unsupported_model":
        return "지원하지 않는 모델";
      case "policy_blocked":
        return "목록 상한·정책으로 제외";
      default:
        return "기타 사유";
    }
  }
  switch (reason) {
    case "invalid_entry":
      return "Malformed entries";
    case "empty_id":
      return "Empty model ID";
    case "invalid_id":
      return "Invalid model ID";
    case "duplicate_id":
      return "Duplicate model ID";
    case "unsupported_model":
      return "Unsupported model";
    case "policy_blocked":
      return "Filtered by limit or policy";
    default:
      return "Other reason";
  }
}

function formatOmittedReasonsDetail(
  reasons: readonly OmittedModelReasonSummary[] | undefined,
  lang: "ko" | "en",
): string | null {
  if (!reasons || reasons.length === 0) return null;
  const parts = reasons
    .filter((item) => item.count > 0)
    .map((item) => {
      const label = localizeOmittedReason(item.reason, lang);
      const samples = (item.samples ?? []).map((sample) => sample.trim()).filter(Boolean);
      const sampleSuffix = samples.length > 0 ? ` (${samples.join(", ")})` : "";
      return lang === "ko"
        ? `${label} ${item.count}건${sampleSuffix}`
        : `${label} (${item.count}${samples.length > 0 ? `: ${samples.join(", ")}` : ""})`;
    });
  return parts.length > 0 ? parts.join(" · ") : null;
}

export function resolveProviderDiscoverySummary(
  capabilities:
    | Pick<
        ProviderCapabilities,
        | "discoveryStatus"
        | "discoveryError"
        | "discoveryFailureKind"
        | "omittedModelCount"
        | "omittedModelReasons"
      >
    | undefined,
  lang: "ko" | "en",
): ProviderDiscoverySummary {
  if (!capabilities) return { kind: "none" };
  const status = capabilities.discoveryStatus;
  const failureKind = capabilities.discoveryFailureKind?.trim() || null;
  const rawError = capabilities.discoveryError?.trim() || null;
  const omittedCount =
    typeof capabilities.omittedModelCount === "number" && capabilities.omittedModelCount > 0
      ? capabilities.omittedModelCount
      : 0;
  const reasons = (capabilities.omittedModelReasons ?? []).filter((item) => item.count > 0);
  const reasonsText = formatOmittedReasonsDetail(reasons, lang);

  if (status === "failed") {
    if (failureKind === "auth_required" || rawError === "Authentication required") {
      return {
        kind: "auth_required",
        failureKind: "auth_required",
        title: lang === "ko" ? "로그인 필요" : "Sign-in required",
        detail:
          lang === "ko"
            ? "이 프로바이더의 모델 목록을 불러오려면 먼저 로그인해 주세요."
            : "Sign in to this provider to load available models.",
      };
    }
    if (failureKind === "all_omitted" || rawError === "All discovered models were filtered") {
      const title =
        omittedCount > 0
          ? lang === "ko"
            ? `불러온 모델 ${omittedCount}개가 모두 제외됐어요`
            : `All ${omittedCount} discovered model${omittedCount === 1 ? "" : "s"} were filtered`
          : lang === "ko"
            ? "불러온 모델이 모두 제외됐어요"
            : "All discovered models were filtered";
      const detail =
        reasonsText ??
        (lang === "ko"
          ? "표시할 수 있는 유효한 모델이 없어요."
          : "No usable models remained after filtering.");
      return {
        kind: "all_omitted",
        failureKind: "all_omitted",
        title,
        detail,
        omittedCount,
        reasonsText,
        reasons,
      };
    }
    const localized = localizeDiscoveryError(rawError, lang);
    const title =
      rawError === "Provider CLI unavailable"
        ? lang === "ko"
          ? "프로바이더 CLI를 찾을 수 없어요"
          : "Provider CLI unavailable"
        : rawError === "Provider CLI timed out"
          ? lang === "ko"
            ? "모델 조회 시간 초과"
            : "Model discovery timed out"
          : lang === "ko"
            ? "모델 목록을 불러오지 못했어요"
            : "Model discovery failed";
    const detail =
      rawError === "Provider CLI unavailable"
        ? lang === "ko"
          ? "설치된 프로바이더 CLI를 찾지 못했어요. 초기 설정을 확인해 주세요."
          : "Could not find the provider CLI. Check setup."
        : rawError === "Provider CLI timed out"
          ? lang === "ko"
            ? "프로바이더 CLI 응답이 시간 안에 오지 않았어요. 다시 불러오기를 시도해 주세요."
            : "The provider CLI did not respond in time. Try refreshing again."
          : rawError === "Model discovery failed"
            ? lang === "ko"
              ? "잠시 뒤 모델 목록을 다시 불러와 주세요."
              : "Try refreshing the model list again."
            : localized && localized !== title
              ? localized
              : lang === "ko"
                ? "잠시 뒤 모델 목록을 다시 불러와 주세요."
                : "Try refreshing the model list again.";
    return {
      kind: "unavailable",
      failureKind: failureKind ?? "unavailable",
      title,
      detail,
    };
  }

  if (omittedCount > 0) {
    const title =
      lang === "ko"
        ? `모델 ${omittedCount}개를 목록에서 제외했어요`
        : `${omittedCount} model${omittedCount === 1 ? "" : "s"} omitted from this list`;
    return {
      kind: "partial_omitted",
      title,
      detail: reasonsText,
      omittedCount,
      reasonsText,
      reasons,
    };
  }

  return { kind: "none" };
}

export function resolveRefreshDiscoverySummary(
  result: RefreshModelsResponse,
  lang: "ko" | "en",
): ProviderDiscoverySummary {
  return resolveProviderDiscoverySummary(
    {
      discoveryStatus: result.status,
      discoveryError: result.error,
      discoveryFailureKind: result.discoveryFailureKind,
      omittedModelCount: result.omittedModelCount,
      omittedModelReasons: result.omittedModelReasons,
    },
    lang,
  );
}
