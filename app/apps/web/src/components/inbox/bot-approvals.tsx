import { useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { type Dispatch, type SetStateAction, useRef, useState } from "react";
import { sendFailureText } from "@/components/bots/approval-send-preview-card";
import {
  type BotCardItem,
  BotCardView,
  type CardTicketDispatch,
} from "@/components/bots/bot-cards";
import { dispatchCardTicket } from "@/components/bots/bots-api";
import { SectionLabel } from "@/components/common/bits";
import { LIVE_BOTS_STATUS, useBotsStatus } from "@/components/shell/bots-status";
import {
  SIDEBAR_BOTS_QUERY_KEY,
  useSidebarBots,
} from "@/components/shell/sidebar/sidebar-bots";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";

export type DecisionFailures = Readonly<
  Record<string, { readonly title: string; readonly text: string; readonly cardOnly: boolean }>
>;

export function InboxBotApprovals({
  cards,
  failures,
  onFailures,
}: {
  readonly cards: readonly BotCardItem[];
  readonly failures: DecisionFailures;
  readonly onFailures: Dispatch<SetStateAction<DecisionFailures>>;
}) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const estopActive = useBotsStatus(LIVE_BOTS_STATUS, 15_000).data?.estop ?? false;
  const sidebarBots = useSidebarBots().data?.bots ?? [];
  const avatarSeedsByBotId = new Map(sidebarBots.map((bot) => [bot.botId, bot.avatarSeed]));
  const sending = useRef(new Set<string>());
  const [submittingCardIds, setSubmittingCardIds] = useState<string[]>([]);
  const gone = Object.entries(failures).filter(
    ([cardId, failure]) => !failure.cardOnly && !cards.some((card) => card.cardId === cardId),
  );
  const forget = (cardId: string) => onFailures(({ [cardId]: _, ...rest }) => rest);

  const decide = async (card: BotCardItem, ticket: CardTicketDispatch) => {
    if (sending.current.has(card.cardId)) return;
    sending.current.add(card.cardId);
    setSubmittingCardIds((prev) => (prev.includes(card.cardId) ? prev : [...prev, card.cardId]));
    forget(card.cardId);
    try {
      const result = await dispatchCardTicket(ticket, card);
      if (!result.ok) {
        const title = `${card.botName} · ${card.descriptor.tool}`;
        const text = sendFailureText(t, card.sendPreview, result);
        const cardOnly = result.problem === "retry";
        onFailures((prev) => ({ ...prev, [card.cardId]: { title, text, cardOnly } }));
      }
      await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    } finally {
      sending.current.delete(card.cardId);
      setSubmittingCardIds((prev) => prev.filter((id) => id !== card.cardId));
    }
  };

  return (
    <section data-testid="inbox-bot-approvals">
      {cards.length > 0 && (
        <SectionLabel className="mb-3">
          {t("inbox.botApprovalsSection", { count: cards.length })}
        </SectionLabel>
      )}
      {gone.map(([cardId, failure]) => (
        <div key={cardId} className="mb-3 flex items-start gap-2">
          <p
            role="alert"
            className="min-w-0 flex-1 wrap-anywhere text-xs font-medium text-destructive"
          >
            {failure.title}: {failure.text}
          </p>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={t("inbox.botDecisionDismiss")}
            onClick={() => forget(cardId)}
          >
            <X aria-hidden />
          </Button>
        </div>
      ))}
      <div className="space-y-4">
        {cards.map((card) => (
          <BotCardView
            key={card.cardId}
            card={card}
            avatarSeed={avatarSeedsByBotId.get(card.botId)}
            gateBlocked={estopActive}
            submitting={submittingCardIds.includes(card.cardId)}
            error={failures[card.cardId]?.text}
            onDispatchTicket={(ticket) => void decide(card, ticket)}
          />
        ))}
      </div>
    </section>
  );
}
