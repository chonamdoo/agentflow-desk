import { QueryClientContext } from "@tanstack/react-query";
import { WifiOff } from "lucide-react";
import { useContext, useState } from "react";
import { useOptionalClient } from "@/lib/api";
import { probeHostHealth } from "@/lib/host-connection";
import { useI18n } from "@/lib/i18n";

export function ComposerOfflineNotice({ hasDraft }: { hasDraft: boolean }) {
  const { lang } = useI18n();
  const client = useOptionalClient();
  const queryClient = useContext(QueryClientContext);
  const [checking, setChecking] = useState(false);
  const offline = lang === "ko" ? "오프라인" : "Offline";
  const draft = lang === "ko" ? "초안 보관 중" : "Draft retained";
  const title = hasDraft ? `${offline} · ${draft}` : offline;
  const actionLabel = checking
    ? lang === "ko"
      ? "연결 확인 중…"
      : "Checking…"
    : lang === "ko"
      ? "다시 연결"
      : "Reconnect";

  async function reconnect() {
    if (!client || !queryClient || checking) return;
    setChecking(true);
    try {
      await probeHostHealth(client, queryClient);
    } finally {
      setChecking(false);
    }
  }

  return (
    <div
      data-part="note"
      data-tone="offline"
      role="status"
      className="mx-auto flex w-full max-w-[var(--sz-composer-max-width)] flex-wrap items-center gap-[var(--s3u)] rounded-[var(--r-lg)] bg-[var(--card)] p-[var(--s3u)] pl-[var(--s4u)] shadow-[var(--lift-1)]"
    >
      <span className="grid size-5 shrink-0 place-items-center text-[var(--fg3)]">
        <WifiOff className="size-4" aria-hidden="true" />
      </span>
      <b className="min-w-0 flex-1 break-keep text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
        {title}
      </b>
      {client && queryClient && (
        <button
          type="button"
          onClick={() => void reconnect()}
          disabled={checking}
          aria-busy={checking}
          className="nara-focus-inset inline-flex min-h-[var(--sz-control-lg)] shrink-0 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-[var(--s3u)] text-[length:var(--t-ui)] font-medium text-[var(--fg)] hover:bg-[var(--sel)] disabled:opacity-50 pointer-coarse:min-w-11"
        >
          {actionLabel}
        </button>
      )}
    </div>
  );
}
