import { KeyRound, RefreshCw, TerminalSquare } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { serverOrigin } from "@/lib/api";
import { useConnectionStore } from "@/stores/connection";
import { Logo } from "./logo";

export function UnauthorizedScreen() {
  const [checking, setChecking] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const handleRecheckHost = async () => {
    setChecking(true);
    setStatusMessage(null);
    try {
      const res = await fetch(`${serverOrigin}/api/snapshot`, {
        method: "GET",
        credentials: "include",
        headers: { accept: "application/json" },
      });
      if (res.ok) {
        useConnectionStore.getState().setAuth("ok");
        setStatusMessage("호스트 연결을 다시 확인했습니다. 작성 중인 글은 자동 전송되지 않습니다.");
        return;
      }
      if (res.status === 401 || res.status === 403) {
        setStatusMessage(
          "호스트 브라우저 인증 쿠키가 만료되었거나 유효하지 않습니다. 터미널의 공식 접속 링크로 다시 열어 주세요.",
        );
        return;
      }
      setStatusMessage("호스트 서버가 응답하지 않습니다. 서버 상태를 확인한 뒤 다시 시도하세요.");
    } catch {
      setStatusMessage("호스트 서버에 연결할 수 없습니다. 서버가 다시 시작된 뒤 다시 확인하세요.");
    } finally {
      setChecking(false);
    }
  };

  return (
    <div className="relative flex min-h-dvh items-center justify-center bg-background px-[var(--s6u)] text-foreground">
      <div
        aria-hidden
        className="pointer-events-none absolute inset-x-0 top-0 h-96 bg-[radial-gradient(50%_100%_at_50%_0%,var(--glow),transparent)]"
      />
      <div className="relative w-full max-w-md text-center" data-testid="unauthorized">
        <Logo className="mx-auto mb-[var(--s5u)] size-12" tile />
        <h1 className="text-xl font-semibold tracking-tight">호스트 접속 링크로 다시 연결하세요</h1>
        <p className="mt-[var(--s2u)] text-sm text-muted-foreground">
          브라우저 종료 또는 서버 재시작으로 이 브라우저의 호스트 세션 인증이 끊겼습니다. 작성한
          초안은 자동으로 재전송되지 않으며, 호스트 접속 링크로만 안전하게 다시 연결됩니다.
        </p>
        <div className="mt-[var(--s4u)] flex justify-center">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={checking}
            data-testid="host-reconnect-recheck-btn"
            onClick={() => void handleRecheckHost()}
          >
            <RefreshCw className={`mr-[var(--s1_5u)] size-3.5 ${checking ? "animate-spin" : ""}`} />
            {checking ? "호스트 연결 확인 중…" : "호스트 연결 다시 확인"}
          </Button>
        </div>
        {statusMessage && (
          <p
            role="status"
            data-testid="host-reconnect-status"
            className="mt-[var(--s3u)] rounded-lg border border-border bg-card px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
          >
            {statusMessage}
          </p>
        )}
        <div className="mt-[var(--s6u)] space-y-[var(--s2u)] rounded-xl border border-border bg-card p-[var(--s4u)] text-left text-sm">
          <div className="flex items-start gap-[var(--s2_5u)]">
            <TerminalSquare className="mt-[var(--s0_5u)] size-4 shrink-0 text-primary" />
            <span>
              터미널에서{" "}
              <code className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs">
                npx agentflow
              </code>{" "}
              를 실행하면 실행 중인 호스트를 찾아 인증된 탭을 엽니다.
            </span>
          </div>
          <div className="flex items-start gap-[var(--s2_5u)]">
            <KeyRound className="mt-[var(--s0_5u)] size-4 shrink-0 text-primary" />
            <span>
              또는 서버 시작 시 출력된 전용 접속 링크(
              <code className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs">
                ?token=…
              </code>
              )를 여세요. 이 화면은 호스트 인증 복구 전용이며 CLI 로그인 화면이 아닙니다.
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
