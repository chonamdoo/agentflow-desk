import { AlertTriangle, X } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import {
  type UnreadableItemBreakdown,
  useSnapshotDiagnosticsStore,
} from "@/stores/snapshot-diagnostics";

function formatBreakdown(breakdown: UnreadableItemBreakdown, lang: "ko" | "en"): string {
  const parts: string[] = [];
  const entries: readonly [number, string, string][] = [
    [breakdown.sessions, "대화", "sessions"],
    [breakdown.projects, "프로젝트", "projects"],
    [breakdown.inbox, "확인함", "inbox items"],
    [breakdown.automations, "자동화", "automations"],
    [breakdown.scheduled, "예약", "scheduled runs"],
    [breakdown.providers, "제공자", "providers"],
    [breakdown.models, "모델", "models"],
    [breakdown.other, "기타", "other"],
  ];
  for (const [count, koLabel, enLabel] of entries) {
    if (count > 0) {
      parts.push(lang === "ko" ? `${koLabel} ${count}개` : `${count} ${enLabel}`);
    }
  }
  const rest =
    lang === "ko" ? "나머지 항목은 계속 열 수 있어요." : "Remaining items can still be opened.";
  return parts.length > 0 ? `${parts.join(" · ")} · ${rest}` : rest;
}

export function SnapshotDegradedBanner() {
  const { lang } = useI18n();
  const unreadableCount = useSnapshotDiagnosticsStore((s) => s.unreadableCount);
  const unreadableByKind = useSnapshotDiagnosticsStore((s) => s.unreadableByKind);
  const errorFingerprint = useSnapshotDiagnosticsStore((s) => s.errorFingerprint);
  const dismissedFingerprint = useSnapshotDiagnosticsStore((s) => s.dismissedFingerprint);
  const dismissBanner = useSnapshotDiagnosticsStore((s) => s.dismissBanner);

  if (
    unreadableCount <= 0 ||
    (errorFingerprint !== null && dismissedFingerprint === errorFingerprint)
  ) {
    return null;
  }

  const title =
    lang === "ko"
      ? `서버가 보낸 항목 ${unreadableCount}개를 읽지 못했어요`
      : `Could not read ${unreadableCount} item${unreadableCount === 1 ? "" : "s"} from the server`;

  return (
    <div
      role="status"
      data-testid="snapshot-unreadable-banner"
      className="flex items-start gap-[var(--s2u)] border-b border-[color-mix(in_oklch,var(--status-waiting)_30%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_10%,transparent)] px-[var(--s4u)] py-[var(--s2u)] text-xs text-[var(--fg)]"
    >
      <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-status-waiting" aria-hidden="true" />
      <div className="min-w-0 flex-1">
        <p className="font-medium">{title}</p>
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {formatBreakdown(unreadableByKind, lang)}
        </p>
      </div>
      <button
        type="button"
        onClick={dismissBanner}
        aria-label={lang === "ko" ? "안내 닫기" : "Dismiss notice"}
        data-testid="snapshot-unreadable-dismiss"
        className="nara-focus-inset flex size-6 shrink-0 items-center justify-center rounded-[var(--r-sm)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
      >
        <X className="size-3.5" aria-hidden="true" />
      </button>
    </div>
  );
}
