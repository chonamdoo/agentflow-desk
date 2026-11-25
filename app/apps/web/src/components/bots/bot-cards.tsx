import { useState } from "react";

export type BotCardKind =
  | "approval"
  | "question"
  | "takeover"
  | "signoff"
  | "delegation"
  | "governance";

export type BotCardActionType =
  | "approve"
  | "deny"
  | "skip"
  | "signoff"
  | "pause_routine"
  | "run_less_often"
  | "take_control"
  | "hand_back"
  | "answer";

export interface DeskActionDescriptor {
  tool: string;
  actionClass: string;
  target: string;
  amountLabel?: string;
  recipientCount?: number;
  artifactFilename?: string;
  wallKind?: string;
}

export interface BotCardActionSpec {
  id: string;
  action: BotCardActionType;
  label: string;
  variant?: "primary" | "danger" | "secondary";
}

export interface BotCardItem {
  cardId: string;
  approvalId: string;
  kind: BotCardKind;
  botId: string;
  botName: string;
  runId: string;
  descriptor: DeskActionDescriptor;
  botExplanation?: string;
  payloadSha256: string;
  policyEpoch: number;
  expiresAt: string;
  actions: BotCardActionSpec[];
  source:
    | "bot_approval"
    | "takeover_card"
    | "signoff_deliverable"
    | "needs_you_run"
    | "af_workflow";
  isAfItem?: boolean;
  afWorkflowHref?: string;
  questionOptions?: string[];
}

export interface CardTicketDispatch {
  cardId: string;
  approvalId: string;
  action: BotCardActionType;
  payloadSha256: string;
  policyEpoch: number;
  selectedOption?: string;
  confirmedHuman?: boolean;
}

export function formatActionDescriptorSummary(descriptor: DeskActionDescriptor): string {
  const parts: string[] = [
    `${descriptor.tool} (${descriptor.actionClass}) -> ${descriptor.target}`,
  ];
  if (descriptor.recipientCount !== undefined) {
    parts.push(`${descriptor.recipientCount}명`);
  }
  if (descriptor.amountLabel) {
    parts.push(descriptor.amountLabel);
  }
  if (descriptor.artifactFilename) {
    parts.push(`산출물: ${descriptor.artifactFilename}`);
  }
  if (descriptor.wallKind) {
    parts.push(`게이트: ${descriptor.wallKind}`);
  }
  return parts.join(" · ");
}

const CARD_KIND_BADGES: Record<BotCardKind, string> = {
  approval: "승인 요청",
  question: "질문",
  takeover: "직접 제어 필요",
  signoff: "산출물 검수",
  delegation: "af 코딩 위임",
  governance: "비용·반복 점검",
};

const SAFE_AF_HREF_RE =
  /^(?:\/(?!\/)[a-zA-Z0-9._~/%?#=&-]*|agentflow-desk:[a-zA-Z0-9._~/%?#=&-]+)$/;

export function safeAfHref(href?: string): string {
  if (!href || !SAFE_AF_HREF_RE.test(href)) return "#af-workflow";
  return href;
}

export interface BotCardViewProps {
  card: BotCardItem;
  onDispatchTicket: (ticket: CardTicketDispatch) => void;
}

export function BotCardView({ card, onDispatchTicket }: BotCardViewProps) {
  const [selectedOption, setSelectedOption] = useState<string>("");
  const [confirmedHuman, setConfirmedHuman] = useState(false);
  const deskSummary = formatActionDescriptorSummary(card.descriptor);
  const isAfReadOnlyLink =
    card.isAfItem === true || card.source === "af_workflow" || card.kind === "delegation";

  const triggerAction = (action: BotCardActionType) => {
    if (isAfReadOnlyLink) return;
    if (card.kind === "signoff" && action === "signoff" && !confirmedHuman) return;
    if (card.kind === "question" && action === "answer" && !selectedOption) return;
    onDispatchTicket({
      cardId: card.cardId,
      approvalId: card.approvalId,
      action,
      payloadSha256: card.payloadSha256,
      policyEpoch: card.policyEpoch,
      ...(card.kind === "question" && selectedOption ? { selectedOption } : {}),
      ...(card.kind === "signoff" ? { confirmedHuman } : {}),
    });
  };

  return (
    <article
      data-testid={`bot-card-${card.cardId}`}
      data-card-kind={card.kind}
      className="rounded-lg border p-3 flex flex-col gap-2"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold">{CARD_KIND_BADGES[card.kind]}</span>
        <span className="text-xs opacity-70">{card.botName}</span>
      </div>

      <div
        data-testid={`desk-action-summary-${card.cardId}`}
        className="rounded border px-2.5 py-2 text-sm font-medium"
      >
        <div className="text-[11px] uppercase opacity-70">Desk 검증 요약</div>
        <div>{deskSummary}</div>
        <div className="text-[11px] opacity-60">
          SHA-256: {card.payloadSha256.slice(0, 12)} · epoch {card.policyEpoch} · 만료{" "}
          {card.expiresAt}
        </div>
      </div>

      {card.botExplanation ? (
        <div
          data-testid={`bot-explanation-${card.cardId}`}
          className="rounded border border-dashed px-2.5 py-1.5 text-xs opacity-80"
        >
          <div className="font-medium">봇의 설명 (참고용 · 판정 입력 아님)</div>
          <p>{card.botExplanation}</p>
        </div>
      ) : null}

      {!isAfReadOnlyLink &&
      card.kind === "question" &&
      card.questionOptions &&
      card.questionOptions.length > 0 ? (
        <fieldset className="flex flex-wrap gap-1.5 border-0 p-0" aria-label="질문 선택지">
          {(() => {
            const seen = new Map<string, number>();
            return card.questionOptions.map((opt) => {
              const count = (seen.get(opt) ?? 0) + 1;
              seen.set(opt, count);
              return (
                <label
                  key={`${card.cardId}-opt-${opt}-${count}`}
                  className="flex items-center gap-1 rounded border px-2 py-1 text-xs cursor-pointer"
                >
                  <input
                    type="radio"
                    name={`question-${card.cardId}`}
                    value={opt}
                    checked={selectedOption === opt}
                    onChange={() => setSelectedOption(opt)}
                  />
                  <span>{opt}</span>
                </label>
              );
            });
          })()}
        </fieldset>
      ) : null}

      {card.kind === "signoff" && !isAfReadOnlyLink ? (
        <label className="flex items-center gap-2 text-xs">
          <input
            type="checkbox"
            checked={confirmedHuman}
            onChange={(event) => setConfirmedHuman(event.target.checked)}
          />
          <span>산출물 내용·라이선스·수치를 사람이 직접 확인했습니다</span>
        </label>
      ) : null}

      <div className="flex flex-wrap items-center gap-2 pt-1">
        {isAfReadOnlyLink ? (
          <a
            data-testid={`af-link-only-${card.cardId}`}
            href={safeAfHref(card.afWorkflowHref)}
            className="text-xs underline font-medium"
          >
            af 워크플로에서 승인 열기
          </a>
        ) : (
          card.actions.map((act) => (
            <button
              key={act.id}
              type="button"
              disabled={
                (card.kind === "signoff" && act.action === "signoff" && !confirmedHuman) ||
                (card.kind === "question" && act.action === "answer" && !selectedOption)
              }
              onClick={() => triggerAction(act.action)}
              className="rounded border px-2.5 py-1 text-xs font-medium"
            >
              {act.label}
            </button>
          ))
        )}
      </div>
    </article>
  );
}
