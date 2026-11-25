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

const CARD_KIND_STYLES: Record<BotCardKind, string> = {
  approval: "border-status-waiting/35 bg-status-waiting/15 text-status-waiting",
  question: "border-status-running/35 bg-status-running/15 text-status-running",
  takeover: "border-sky-500/35 bg-sky-500/15 text-sky-700 dark:text-sky-300",
  signoff: "border-indigo-500/35 bg-indigo-500/15 text-indigo-700 dark:text-indigo-300",
  delegation: "border-status-done/35 bg-status-done/15 text-status-done",
  governance: "border-orange-500/35 bg-orange-500/15 text-orange-700 dark:text-orange-300",
};

const ACTION_VARIANT_STYLES: Record<NonNullable<BotCardActionSpec["variant"]>, string> = {
  primary:
    "border-primary bg-primary text-primary-foreground hover:bg-primary/90 disabled:opacity-50",
  danger:
    "border-destructive/40 bg-destructive/10 text-destructive hover:bg-destructive/20 disabled:opacity-50",
  secondary: "border-border bg-surface text-foreground hover:bg-accent disabled:opacity-50",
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
  const verifiedSummary = formatActionDescriptorSummary(card.descriptor);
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
      className="flex flex-col gap-2.5 rounded-xl border border-border bg-card p-3.5 shadow-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <span
          className={`inline-flex items-center rounded-full border px-2 py-0.5 text-[11px] font-semibold ${CARD_KIND_STYLES[card.kind]}`}
        >
          {CARD_KIND_BADGES[card.kind]}
        </span>
        <span className="text-xs font-medium text-muted-foreground">{card.botName}</span>
      </div>

      <div
        data-testid={`desk-action-summary-${card.cardId}`}
        className="rounded-lg border border-border bg-surface px-3 py-2 text-sm font-medium text-foreground"
      >
        <div className="text-[10px] font-semibold tracking-wider text-muted-foreground uppercase">
          AgentFlow 검증 요약
        </div>
        <div className="mt-0.5">{verifiedSummary}</div>
        <div className="mt-1 font-mono text-[11px] text-muted-foreground">
          SHA-256: {card.payloadSha256.slice(0, 12)} · epoch {card.policyEpoch} · 만료{" "}
          {card.expiresAt}
        </div>
      </div>

      {card.botExplanation ? (
        <div
          data-testid={`bot-explanation-${card.cardId}`}
          className="rounded-lg border border-dashed border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground"
        >
          <div className="font-medium text-foreground/80">봇의 설명 (참고용 · 판정 입력 아님)</div>
          <p className="mt-0.5">{card.botExplanation}</p>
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
                  className="flex cursor-pointer items-center gap-1.5 rounded-md border border-border bg-surface px-2.5 py-1 text-xs transition-colors hover:border-primary/50"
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
        <label className="flex cursor-pointer items-center gap-2 text-xs text-foreground">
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
            className="text-xs font-medium text-primary underline underline-offset-2"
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
              className={`rounded-md border px-2.5 py-1 text-xs font-medium transition-colors ${ACTION_VARIANT_STYLES[act.variant ?? "secondary"]}`}
            >
              {act.label}
            </button>
          ))
        )}
      </div>
    </article>
  );
}
