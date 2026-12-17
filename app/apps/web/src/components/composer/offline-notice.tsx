import { QueryClientContext } from "@tanstack/react-query";
import { useContext, useState } from "react";
import { Button } from "@/components/ui/button";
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
    <div className="mx-auto flex w-full max-w-[var(--sz-composer-max-width)] flex-wrap items-center justify-between gap-[var(--s1u)] text-[length:var(--t-ui)] text-[var(--action)]">
      <span role="status">{hasDraft ? `${offline} · ${draft}` : offline}</span>
      {client && queryClient && (
        <Button
          type="button"
          variant="link"
          className="min-h-[var(--sz-control-lg)] px-[var(--s1u)] text-[var(--action)]"
          onClick={reconnect}
          disabled={checking}
          aria-busy={checking}
        >
          {checking
            ? lang === "ko"
              ? "연결 확인 중…"
              : "Checking…"
            : lang === "ko"
              ? "다시 연결"
              : "Reconnect"}
        </Button>
      )}
    </div>
  );
}
