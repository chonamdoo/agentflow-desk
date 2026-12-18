import type { LspServerDiscovery } from "@codeden/contracts";
import { Copy, ExternalLink } from "lucide-react";
import { useId } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/design-system";

function stateLabel(server: LspServerDiscovery): string {
  if (server.installState === "installing") return "설치 진행 중";
  if (server.installState === "pending_approval") return "데스크톱 앱 승인 대기";
  if (server.installState === "cancelled") return "설치를 취소함";
  if (server.compatibility === "incompatible") return "호환되지 않는 버전";
  if (server.compatibility === "unsupported_platform") return "이 기기에서 지원하지 않음";
  if (!server.runtimeAvailable && server.requiredRuntime) {
    return `${server.requiredRuntime} 실행 환경 없음`;
  }
  return "설치되지 않음";
}

export function needsInstallCard(server: LspServerDiscovery): boolean {
  return (
    !server.installed ||
    server.compatibility !== "compatible" ||
    server.installState === "installing" ||
    server.installState === "pending_approval"
  );
}

function approvalNote(server: LspServerDiscovery): string | null {
  if (server.installState === "pending_approval") {
    return "데스크톱 앱에서 설치를 승인하거나 취소하세요. 브라우저에서는 승인할 수 없습니다.";
  }
  if (server.installState === "installing") {
    return "데스크톱 앱이 설치하고 있습니다. 끝나면 다시 확인하세요.";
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

function formatReason(server: LspServerDiscovery): string {
  const guideReason = server.manualGuide.reason;
  if (server.lastInstallError) return server.lastInstallError;
  const compat = server.compatibilityReason;
  if (!compat) return guideReason;
  if (compat.startsWith("missing_tsserver:")) {
    const detail = compat.slice("missing_tsserver:".length);
    const prefix = detail.startsWith("typescript_")
      ? `감지된 TypeScript ${detail.slice("typescript_".length)}에 tsserver.js가 없습니다.`
      : "사용 가능한 tsserver.js를 찾지 못했습니다.";
    return `${prefix} ${guideReason}`;
  }
  return compat;
}

export function LspInstallCard({
  server,
  worktreeRoot,
  checking,
  onRecheck,
  onLater,
  onContinueWithout,
}: {
  server: LspServerDiscovery;
  worktreeRoot: string;
  checking: boolean;
  onRecheck: () => void;
  onLater: () => void;
  onContinueWithout: () => void;
}) {
  const titleId = useId();
  const guide = server.manualGuide;
  const officialUrl = safeHttpsUrl(guide.officialUrl);
  const reason = formatReason(server);
  const note = approvalNote(server);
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
      className="min-w-0 space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--background))] p-[var(--s3u)] text-xs"
    >
      <div id={titleId} className="font-semibold text-[var(--fg,var(--foreground))]">
        {server.serverName} 없이 코드 분석을 할 수 없습니다
      </div>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s2u)] gap-y-[var(--s1u)] text-[var(--fg2,var(--foreground))]">
        <dt className="text-[var(--fg3,var(--muted-foreground))]">상태</dt>
        <dd>{stateLabel(server)}</dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">대상 프로젝트</dt>
        <dd className="break-all font-mono">{worktreeRoot}</dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">실행 기기</dt>
        <dd>Desk 서버가 도는 이 컴퓨터</dd>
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
      <div className="flex flex-wrap gap-[var(--s1u)] pt-[var(--s1u)]">
        <Button
          type="button"
          size="xs"
          onClick={onRecheck}
          disabled={checking}
          data-pending={checking}
        >
          {checking ? "확인 중…" : "다시 확인"}
        </Button>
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
