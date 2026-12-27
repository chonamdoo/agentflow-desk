import type {
  LspManagerStatus,
  LspPendingProposal,
  LspServerAvailability,
  LspServerDiscovery,
} from "@codeden/contracts";
import { Copy, ExternalLink } from "lucide-react";
import { useId, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/design-system";
import {
  decideLspInstall,
  lspUnavailableReasonText,
  resolveLspServerAvailability,
} from "./lsp-api";

function stateLabel(server: LspServerDiscovery, availability: LspServerAvailability): string {
  if (!availability.platformSupported || availability.installMode === "unsupported") {
    return "이 기기에서 지원하지 않음";
  }
  if (availability.installMode === "disabled") return "코드 분석 비활성화됨";
  if (server.installState === "installing") return "설치 진행 중";
  if (server.installState === "pending_approval") return "설치 승인 대기";
  if (server.installState === "cancelled") return "설치를 취소함";
  if (server.compatibility === "incompatible") return "호환되지 않는 버전";
  if (server.compatibility === "unsupported_platform") return "이 기기에서 지원하지 않음";
  if (!server.runtimeAvailable && server.requiredRuntime) {
    return `${server.requiredRuntime} 실행 환경 없음`;
  }
  return "설치되지 않음";
}

export function needsInstallCard(
  server: LspServerDiscovery,
  manager?: Pick<LspManagerStatus, "enabled" | "policyDisabled">,
): boolean {
  const availability = resolveLspServerAvailability(server, manager);
  return (
    !availability.platformSupported ||
    !availability.queryAvailable ||
    !server.installed ||
    server.compatibility !== "compatible" ||
    server.installState === "installing" ||
    server.installState === "pending_approval" ||
    server.pendingProposal !== undefined
  );
}

function approvalNote(server: LspServerDiscovery): string | null {
  if (server.pendingProposal) {
    return "아래 내용을 확인하고 설치를 승인하거나 거절하세요.";
  }
  if (server.installState === "pending_approval") {
    return "설치 승인을 기다리고 있습니다. 서버가 있는 컴퓨터의 소유자만 승인할 수 있습니다.";
  }
  if (server.installState === "installing") {
    return "설치하고 있습니다. 끝나면 다시 확인하세요.";
  }
  return null;
}

function safeHttpsUrl(raw: string): string | null {
  try {
    const url = new URL(raw);
    return url.protocol === "https:" ? url.toString() : null;
  } catch {
    return null;
  }
}

function formatReason(server: LspServerDiscovery, availability: LspServerAvailability): string {
  const guideReason = server.manualGuide.reason;
  const codeText = lspUnavailableReasonText(availability.unavailableCode, server.requiredRuntime);
  if (availability.installMode === "unsupported" || availability.installMode === "disabled") {
    return codeText ?? guideReason;
  }
  if (server.lastInstallError) return server.lastInstallError;
  const compat = server.compatibilityReason;
  if (compat) {
    if (compat.startsWith("missing_tsserver:")) {
      const detail = compat.slice("missing_tsserver:".length);
      const prefix = detail.startsWith("typescript_")
        ? `감지된 TypeScript ${detail.slice("typescript_".length)}에 tsserver.js가 없습니다.`
        : "사용 가능한 tsserver.js를 찾지 못했습니다.";
      return `${prefix} ${guideReason}`;
    }
    return compat;
  }
  return codeText && availability.unavailableCode === "network_download_not_configured"
    ? `${codeText} ${guideReason}`
    : guideReason;
}

function LspProposalReview({
  pending,
  onDecided,
}: {
  pending: LspPendingProposal;
  onDecided: () => void;
}) {
  const [deciding, setDeciding] = useState<"approve" | "cancel" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { proposal } = pending;
  const decide = async (decision: "approve" | "cancel") => {
    setDeciding(decision);
    setError(null);
    const result = await decideLspInstall(pending, decision);
    setDeciding(null);
    if (result.kind !== "ready") {
      setError(result.kind === "error" ? result.message : "요청을 보내지 못했습니다.");
    }
    onDecided();
  };
  const facts = [
    ["버전", proposal.version],
    ["제공처", proposal.source.officialProvider],
    ["받는 주소", proposal.source.httpsUrl],
    ["크기", `${proposal.source.sizeBytes.toLocaleString()} 바이트`],
    ["SHA-256", proposal.source.sha256],
    ["설치 위치", proposal.targetPath],
    ["접속 도메인", proposal.requiredPermissions.outboundDomain],
  ];
  return (
    <div
      data-testid="lsp-install-proposal"
      className="space-y-[var(--s2u)] rounded-[var(--r-sm)] border border-[var(--line,var(--border))] p-[var(--s2u)]"
    >
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s2u)] gap-y-[var(--s1u)]">
        {facts.map(([label, value]) => (
          <div key={label} className="contents">
            <dt className="text-[var(--fg3,var(--muted-foreground))]">{label}</dt>
            <dd className="break-all">{value}</dd>
          </div>
        ))}
      </dl>
      {error && (
        <p role="alert" className="break-words text-destructive">
          {error}
        </p>
      )}
      <div className="flex flex-wrap gap-[var(--s1u)]">
        <Button
          type="button"
          size="xs"
          onClick={() => void decide("approve")}
          disabled={!!deciding}
        >
          {deciding === "approve" ? "설치 중…" : "설치 승인"}
        </Button>
        <Button
          type="button"
          size="xs"
          variant="outline"
          onClick={() => void decide("cancel")}
          disabled={!!deciding}
        >
          거절
        </Button>
      </div>
    </div>
  );
}

export function LspInstallCard({
  server,
  availability: availabilityProp,
  worktreeRoot,
  checking,
  onRecheck,
  onLater,
  onContinueWithout,
  onDecided,
}: {
  server: LspServerDiscovery;
  availability?: LspServerAvailability;
  worktreeRoot: string;
  checking: boolean;
  onRecheck: () => void;
  onLater: () => void;
  onContinueWithout: () => void;
  onDecided: () => void;
}) {
  const titleId = useId();
  const availability = availabilityProp ?? resolveLspServerAvailability(server);
  const { installMode } = availability;
  const guide = server.manualGuide;
  const officialUrl = safeHttpsUrl(guide.officialUrl);
  const reason = formatReason(server, availability);
  const note = approvalNote(server);
  const showManualGuide =
    !server.pendingProposal && (installMode === "manual" || installMode === "direct");
  const copyCommand = async () => {
    try {
      await navigator.clipboard.writeText(guide.recommendedCommand);
      toast.success("설치 명령을 복사했습니다.");
    } catch {
      toast.error("복사하지 못했습니다. 명령을 직접 선택해 주세요.");
    }
  };
  return (
    <fieldset
      aria-label={`${server.serverName} 설치 안내`}
      aria-describedby={titleId}
      data-testid="lsp-install-card"
      data-install-mode={installMode}
      className="min-w-0 space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--background))] p-[var(--s3u)] text-xs"
    >
      <div id={titleId} className="font-semibold text-[var(--fg,var(--foreground))]">
        {installMode === "unsupported"
          ? `${server.serverName}은(는) 이 운영체제에서 지원하지 않습니다`
          : installMode === "disabled"
            ? `${server.serverName} 코드 분석이 비활성화되어 있습니다`
            : `${server.serverName} 없이 코드 분석을 할 수 없습니다`}
      </div>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s2u)] gap-y-[var(--s1u)] text-[var(--fg2,var(--foreground))]">
        <dt className="text-[var(--fg3,var(--muted-foreground))]">상태</dt>
        <dd>{stateLabel(server, availability)}</dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">대상 프로젝트</dt>
        <dd className="break-all font-mono">{worktreeRoot}</dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">실행 기기</dt>
        <dd>Nara 서버가 도는 이 컴퓨터</dd>
        {server.detectedVersion && (
          <>
            <dt className="text-[var(--fg3,var(--muted-foreground))]">감지한 버전</dt>
            <dd className="font-mono">{server.detectedVersion}</dd>
          </>
        )}
        {server.requiredRuntime && (
          <>
            <dt className="text-[var(--fg3,var(--muted-foreground))]">필요한 실행 환경</dt>
            <dd>
              {server.requiredRuntime}
              {server.runtimeAvailable ? " (있음)" : " (없음)"}
            </dd>
          </>
        )}
        <dt className="text-[var(--fg3,var(--muted-foreground))]">이유</dt>
        <dd className="break-words">{reason}</dd>
      </dl>
      {note && (
        <p role="status" className="font-medium text-[var(--fg,var(--foreground))]">
          {note}
        </p>
      )}
      {server.pendingProposal && (
        <LspProposalReview
          key={server.pendingProposal.proposal.approvalId}
          pending={server.pendingProposal}
          onDecided={onDecided}
        />
      )}
      {installMode === "unsupported" && (
        <p
          role="status"
          data-testid="lsp-unsupported-notice"
          className="text-[var(--fg3,var(--muted-foreground))]"
        >
          이 운영체제에서는 설치와 코드 분석 질의를 지원하지 않습니다. 파일 보기와 검색은 그대로 쓸
          수 있습니다.
        </p>
      )}
      {installMode === "disabled" && (
        <p
          role="status"
          data-testid="lsp-disabled-notice"
          className="text-[var(--fg3,var(--muted-foreground))]"
        >
          코드 분석이 비활성화되어 있습니다. 파일 보기와 검색은 그대로 쓸 수 있습니다.
        </p>
      )}
      {installMode === "direct" && (
        <div
          data-testid="lsp-direct-install-section"
          className="space-y-[var(--s1u)] rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))]/40 p-[var(--s2u)]"
        >
          <p className="text-[var(--fg2,var(--foreground))]">
            직접 내려받기가 허용되어 있습니다. 검증된 설치 제안은 데스크톱 소유자가 직접 승인한
            뒤에만 실행됩니다.
          </p>
        </div>
      )}
      {showManualGuide && (
        <>
          <p className="text-[var(--fg3,var(--muted-foreground))]">
            브라우저는 도구를 내려받거나 설치하지 않습니다. 아래 명령을 이 컴퓨터에서 직접 실행한 뒤
            다시 확인하세요.
          </p>
          <div className="flex min-w-0 items-center gap-[var(--s1u)]">
            <code className="min-w-0 flex-1 break-all rounded-[var(--r-sm)] bg-[var(--s2,var(--muted))] px-[var(--s2u)] py-[var(--s1u)] font-mono">
              {guide.recommendedCommand}
            </code>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              onClick={copyCommand}
              aria-label="설치 명령 복사"
            >
              <Copy aria-hidden="true" />
            </Button>
          </div>
          {officialUrl && (
            <a
              href={officialUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-[var(--s1u)] text-[var(--primary)] underline-offset-2 hover:underline"
            >
              공식 설치 안내
              <ExternalLink className="size-3" aria-hidden="true" />
            </a>
          )}
        </>
      )}
      <div className="flex flex-wrap gap-[var(--s1u)] pt-[var(--s1u)]">
        {showManualGuide && (
          <Button
            type="button"
            size="xs"
            onClick={onRecheck}
            disabled={checking}
            data-pending={checking}
          >
            {checking ? "확인 중…" : "다시 확인"}
          </Button>
        )}
        <Button type="button" size="xs" variant="outline" onClick={onLater}>
          나중에
        </Button>
        <Button type="button" size="xs" variant="ghost" onClick={onContinueWithout}>
          설치 없이 계속
        </Button>
      </div>
    </fieldset>
  );
}
