import { KeyRound, RefreshCw, TerminalSquare } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { serverOrigin } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";
import { Logo } from "./logo";

export function UnauthorizedScreen() {
  const { t } = useI18n();
  const [checking, setChecking] = useState(false);
  const [statusMessage, setStatusMessage] = useState<MessageKey | null>(null);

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
        setStatusMessage("hostReconnect.connected");
        return;
      }
      if (res.status === 401 || res.status === 403) {
        setStatusMessage("hostReconnect.expired");
        return;
      }
      setStatusMessage("hostReconnect.unresponsive");
    } catch {
      setStatusMessage("hostReconnect.unreachable");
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
        <h1 className="text-xl font-semibold tracking-tight">{t("hostReconnect.title")}</h1>
        <p className="mt-[var(--s2u)] text-sm text-muted-foreground">
          {t("hostReconnect.description")}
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
            {checking ? t("hostReconnect.checking") : t("hostReconnect.recheck")}
          </Button>
        </div>
        {statusMessage && (
          <p
            role="status"
            data-testid="host-reconnect-status"
            className="mt-[var(--s3u)] rounded-lg border border-border bg-card px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
          >
            {t(statusMessage)}
          </p>
        )}
        <div className="mt-[var(--s6u)] space-y-[var(--s2u)] rounded-xl border border-border bg-card p-[var(--s4u)] text-left text-sm">
          <div className="flex items-start gap-[var(--s2_5u)]">
            <TerminalSquare className="mt-[var(--s0_5u)] size-4 shrink-0 text-primary" />
            <span>
              {t("hostReconnect.commandStart")}{" "}
              <code className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs">
                npx agentflow
              </code>{" "}
              {t("hostReconnect.commandEnd")}
            </span>
          </div>
          <div className="flex items-start gap-[var(--s2_5u)]">
            <KeyRound className="mt-[var(--s0_5u)] size-4 shrink-0 text-primary" />
            <span>
              {t("hostReconnect.linkStart")}
              <code className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs">
                ?token=…
              </code>
              {t("hostReconnect.linkEnd")}
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
