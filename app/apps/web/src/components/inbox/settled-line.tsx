import { type InboxItem, InboxSettlement } from "@codeden/contracts";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";

export function SettledLine({ item }: { item: InboxItem }) {
  const { lang, t } = useI18n();
  const settlement = InboxSettlement.safeParse(item.resolution);
  const note = settlement.success ? settlement.data.note : null;
  return (
    <p className="text-2xs font-medium text-[var(--done,var(--status-done))]">
      {t("inbox.resolved", {
        ago: item.resolvedAt ? ago(item.resolvedAt, lang) : "",
      }).trim()}
      {note && ` · ${formatVisibleApprovalText(note)}`}
    </p>
  );
}
