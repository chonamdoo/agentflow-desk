import type { RoomReplyProgress } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";

export function RoomReplySummary({ progress }: { progress: RoomReplyProgress }) {
  const { t } = useI18n();
  const count = progress.pairs.filter((pair) => pair.replyMessageId !== null).length;
  return (
    <p role="status" data-testid="room-reply-progress" className="t-2xs ink2">
      {t(progress.complete ? "bots.repliesComplete" : "bots.repliesCount", {
        count,
        total: progress.pairs.length,
      })}
    </p>
  );
}

export function RoomReplyEvidence({
  progress,
  origin,
  recipientName,
}: {
  progress: RoomReplyProgress;
  origin: string;
  recipientName: (id: string) => string;
}) {
  const { t } = useI18n();
  const pairs = progress.pairs.filter((pair) => pair.originMessageId === origin);
  if (!pairs.length) return null;
  return (
    <ul
      aria-label={t("bots.recipientEvidence")}
      className="mt-[var(--s2u)] space-y-[var(--s1u)] t-2xs ink2"
    >
      {pairs.map((pair) => (
        <li key={pair.recipientId} className="flex flex-wrap items-center gap-[var(--s2u)]">
          <strong className="min-w-0 break-all">{recipientName(pair.recipientId)}</strong>
          {pair.executed && <span>{t("bots.recipientExecuted")}</span>}
          {pair.handedOff && <span>{t("bots.recipientHandedOff")}</span>}
          <span>
            {t(pair.replyMessageId ? "bots.recipientReplied" : "bots.recipientUnconfirmed")}
          </span>
        </li>
      ))}
    </ul>
  );
}
