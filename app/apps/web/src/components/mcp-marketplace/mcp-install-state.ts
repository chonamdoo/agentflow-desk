import type {
  McpMarketplaceInstallView,
  McpMarketplaceProviderTarget,
  McpMarketplaceRiskTier,
  McpTestTool,
} from "@codeden/contracts";

export type McpConnectionVerdict = "untested" | "connected" | "failed";
export type McpPermissionVerdict = "revoked" | "approval_required" | "read_only";
export type McpToolUsabilityVerdict = "usable" | "unusable";

export interface McpInstallEvaluation {
  readonly installId: string;
  readonly connection: McpConnectionVerdict;
  readonly connectionLabel: string;
  readonly permission: McpPermissionVerdict;
  readonly permissionLabel: string;
  readonly usability: McpToolUsabilityVerdict;
  readonly usabilityLabel: string;
  readonly unusableReason: string | null;
  readonly toolCount: number;
}

export interface UsableMcpToolMatch {
  readonly installId: string;
  readonly titleKo: string;
  readonly riskTier: McpMarketplaceRiskTier;
  readonly permissionLabel: string;
  readonly targetProviders: readonly McpMarketplaceProviderTarget[];
  readonly tool: McpTestTool;
}

export function evaluateMcpInstallState(install: McpMarketplaceInstallView): McpInstallEvaluation {
  const toolCount =
    install.lastTestOk === true
      ? Math.max(install.discoveredTools.length, install.lastToolCount ?? 0)
      : 0;

  const connection: McpConnectionVerdict =
    install.lastTestOk === true
      ? "connected"
      : install.lastTestOk === false
        ? "failed"
        : "untested";

  const connectionLabel =
    connection === "connected"
      ? toolCount > 0
        ? `연결 확인 · ${toolCount}도구`
        : "연결됨 · 도구 0개"
      : connection === "failed"
        ? "연결 오류"
        : "미점검";

  const permission: McpPermissionVerdict = !install.enabled
    ? "revoked"
    : install.riskTier === "read_only"
      ? "read_only"
      : "approval_required";

  const permissionLabel =
    permission === "revoked"
      ? "권한 철회·비활성"
      : permission === "read_only"
        ? "읽기 전용"
        : "외부 변경 · 승인 필요";

  let unusableReason: string | null = null;
  if (!install.enabled) {
    unusableReason = "비활성화되었거나 권한이 철회되어 사용할 수 없습니다.";
  } else if (install.targetProviders.length === 0) {
    unusableReason = "연결된 제공자가 없어 사용할 수 없습니다.";
  } else if (install.oauth?.authStatus === "needs_reauth") {
    unusableReason = "OAuth 토큰을 다시 등록해야 사용할 수 있습니다.";
  } else if (install.oauth?.authStatus === "expired" && !install.oauth.hasRefreshToken) {
    unusableReason = "OAuth 토큰이 만료되어 사용할 수 없습니다.";
  } else if (connection === "untested") {
    unusableReason = "연결 시험을 통과하기 전에는 사용할 수 없습니다.";
  } else if (connection === "failed") {
    unusableReason = "연결 시험에 실패하여 사용할 수 없습니다.";
  } else if (toolCount === 0) {
    unusableReason = "연결되었지만 호출 가능한 도구가 0개여서 사용할 수 없습니다.";
  }

  const usability: McpToolUsabilityVerdict = unusableReason === null ? "usable" : "unusable";

  return {
    installId: install.installId,
    connection,
    connectionLabel,
    permission,
    permissionLabel,
    usability,
    usabilityLabel: usability === "usable" ? "사용 가능" : "사용 불가",
    unusableReason,
    toolCount,
  };
}

export function searchUsableMcpTools(
  installs: readonly McpMarketplaceInstallView[],
  query: string,
): UsableMcpToolMatch[] {
  const normalized = query.trim().toLowerCase();
  const matches: UsableMcpToolMatch[] = [];
  for (const install of installs) {
    const evaluation = evaluateMcpInstallState(install);
    if (evaluation.usability !== "usable") continue;
    for (const tool of install.discoveredTools) {
      if (normalized.length > 0) {
        const haystacks = [
          tool.name,
          tool.title ?? "",
          tool.description ?? "",
          install.installId,
          install.titleKo,
        ];
        if (!haystacks.some((item) => item.toLowerCase().includes(normalized))) {
          continue;
        }
      }
      matches.push({
        installId: install.installId,
        titleKo: install.titleKo,
        riskTier: install.riskTier,
        permissionLabel: evaluation.permissionLabel,
        targetProviders: install.targetProviders,
        tool,
      });
    }
  }
  return matches;
}
