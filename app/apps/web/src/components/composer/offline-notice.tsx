import { QueryClientContext } from "@tanstack/react-query";
import { useContext, useState } from "react";
import { NaraNote } from "@/components/nara";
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
    <NaraNote
      tone="offline"
      title={title}
      actionLabel={client && queryClient ? actionLabel : undefined}
      onAction={client && queryClient && !checking ? () => void reconnect() : undefined}
      className="mx-auto w-full max-w-[var(--sz-composer-max-width)]"
    />
  );
}
