import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import {
  type BotCardItem,
  BotCardView,
  type CardTicketDispatch,
} from "@/components/bots/bot-cards";
import { dispatchCardTicket } from "@/components/bots/bots-api";
import { SectionLabel } from "@/components/common/bits";
import { LIVE_BOTS_STATUS, useBotsStatus } from "@/components/shell/bots-status";
import { SIDEBAR_BOTS_QUERY_KEY } from "@/components/shell/sidebar/sidebar-bots";
import { useI18n } from "@/lib/i18n";

export function InboxBotApprovals({ cards }: { readonly cards: readonly BotCardItem[] }) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const estopActive = useBotsStatus(LIVE_BOTS_STATUS, 15_000).data?.estop ?? false;
  const [errors, setErrors] = useState<Readonly<Record<string, string>>>({});
  const sending = useRef(new Set<string>());

  const decide = async (card: BotCardItem, ticket: CardTicketDispatch) => {
    if (sending.current.has(card.cardId)) return;
    sending.current.add(card.cardId);
    setErrors((prev) => ({ ...prev, [card.cardId]: "" }));
    try {
      const result = await dispatchCardTicket(ticket, card);
      if (!result.ok) setErrors((prev) => ({ ...prev, [card.cardId]: result.error }));
      await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    } finally {
      sending.current.delete(card.cardId);
    }
  };

  return (
    <section data-testid="inbox-bot-approvals">
      <SectionLabel className="mb-3">
        {t("inbox.botApprovalsSection", { count: cards.length })}
      </SectionLabel>
      <div className="space-y-4">
        {cards.map((card) => (
          <BotCardView
            key={card.cardId}
            card={card}
            gateBlocked={estopActive}
            error={errors[card.cardId]}
            onDispatchTicket={(ticket) => void decide(card, ticket)}
          />
        ))}
      </div>
    </section>
  );
}
