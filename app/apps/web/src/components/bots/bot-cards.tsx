import type { OutboundSendPreview } from "@codeden/contracts";
import { useState } from "react";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";
import { ApprovalSendPreviewCard } from "./approval-send-preview-card";
import { BotCharacter, type BotCharacterState } from "./bot-character";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  StatusGlyph,
  type StatusGlyphKind,
  TONE_VARS,
  ToneBadge,
  type ToneKey,
} from "./bot-design-tokens";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";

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
  sendPreview?: OutboundSendPreview;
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

export function formatActionDescriptorSummary(
  descriptor: DeskActionDescriptor,
  t: ReturnType<typeof useI18n>["t"],
): string {
  const parts: string[] = [
    `${descriptor.tool} (${descriptor.actionClass}) -> ${descriptor.target}`,
  ];
  if (descriptor.recipientCount !== undefined) {
    parts.push(t("bots.card.recipients", { count: descriptor.recipientCount }));
  }
  if (descriptor.amountLabel) {
    parts.push(descriptor.amountLabel);
  }
  if (descriptor.artifactFilename) {
    parts.push(t("bots.card.summaryArtifact", { name: descriptor.artifactFilename }));
  }
  if (descriptor.wallKind) {
    parts.push(t("bots.card.summaryCheck", { name: descriptor.wallKind }));
  }
  return parts.join(" · ");
}

export function isStoppedRunCard(card: BotCardItem): boolean {
  return card.source === "needs_you_run" && card.descriptor.actionClass === "resume_run";
}

interface CardKindMeta {
  label: MessageKey;
  tone: ToneKey;
  glyph: StatusGlyphKind;
  characterState: BotCharacterState;
}

const STOPPED_RUN_META: CardKindMeta = {
  label: "bots.card.kind.stopped",
  tone: "needs",
  glyph: "paused",
  characterState: "NEEDS_YOU",
};

const CARD_KIND_META: Record<BotCardKind, CardKindMeta> = {
  approval: {
    label: "bots.card.kind.approval",
    tone: "needs",
    glyph: "needs",
    characterState: "NEEDS_YOU",
  },
  question: {
    label: "bots.card.kind.question",
    tone: "running",
    glyph: "working",
    characterState: "NEEDS_YOU",
  },
  takeover: {
    label: "bots.card.kind.takeover",
    tone: "human",
    glyph: "lock",
    characterState: "HUMAN_CONTROL",
  },
  signoff: {
    label: "bots.card.kind.signoff",
    tone: "sealed",
    glyph: "done",
    characterState: "READY_TO_MERGE",
  },
  delegation: {
    label: "bots.card.kind.delegation",
    tone: "human",
    glyph: "branch",
    characterState: "WORKING",
  },
  governance: {
    label: "bots.card.kind.governance",
    tone: "needs",
    glyph: "alert",
    characterState: "NEEDS_YOU",
  },
};

const ACTION_VARIANT_STYLES: Record<NonNullable<BotCardActionSpec["variant"]>, string> = {
  primary: AF_BTN_ACTION,
  danger: AF_BTN_DANGER,
  secondary: AF_BTN_SECONDARY,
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
  gateBlocked?: boolean;
  error?: string;
}

export function BotCardView({
  card,
  onDispatchTicket,
  gateBlocked = false,
  error,
}: BotCardViewProps) {
  const [selectedOption, setSelectedOption] = useState<string>("");
  const [confirmedHuman, setConfirmedHuman] = useState(false);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const { t } = useI18n();
  const stoppedRun = isStoppedRunCard(card);
  const actions: BotCardActionSpec[] = stoppedRun
    ? [{ id: "deny", action: "deny", label: t("bots.cancelStoppedRun"), variant: "danger" }]
    : (card.actions ?? []);
  const verifiedSummary = formatActionDescriptorSummary(card.descriptor, t);
  const isAfReadOnlyLink =
    card.isAfItem === true || card.source === "af_workflow" || card.kind === "delegation";
  const resolvedKind: BotCardKind = Object.hasOwn(CARD_KIND_META, card.kind)
    ? card.kind
    : "approval";
  const meta = stoppedRun ? STOPPED_RUN_META : CARD_KIND_META[resolvedKind];
  const isHighRisk =
    card.descriptor.actionClass === "financial" || card.descriptor.actionClass === "destructive";
  const needsHighlight =
    !isAfReadOnlyLink && (resolvedKind === "approval" || resolvedKind === "takeover");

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

  const facts = (
    <>
      <dt className="font-semibold text-muted-foreground">{t("bots.card.action")}</dt>
      <dd className="font-mono break-all text-foreground">
        {card.descriptor.tool}{" "}
        <span className="text-muted-foreground">({card.descriptor.actionClass})</span>
      </dd>
      <dt className="font-semibold text-muted-foreground">{t("bots.card.target")}</dt>
      <dd className="font-mono break-all text-foreground">
        {card.descriptor.target}
        {card.descriptor.recipientCount !== undefined
          ? ` · ${t("bots.card.recipients", { count: card.descriptor.recipientCount })}`
          : ""}
      </dd>
      {card.descriptor.amountLabel ? (
        <>
          <dt className="font-semibold text-muted-foreground">{t("bots.card.amount")}</dt>
          <dd className="font-mono break-all text-foreground">{card.descriptor.amountLabel}</dd>
        </>
      ) : null}
      {card.descriptor.artifactFilename ? (
        <>
          <dt className="font-semibold text-muted-foreground">{t("bots.card.artifact")}</dt>
          <dd className="font-mono break-all text-foreground">
            {card.descriptor.artifactFilename}
          </dd>
        </>
      ) : null}
      {card.descriptor.wallKind ? (
        <>
          <dt className="font-semibold text-muted-foreground">{t("bots.card.checkStep")}</dt>
          <dd className="font-mono break-all text-foreground">{card.descriptor.wallKind}</dd>
        </>
      ) : null}
    </>
  );

  return (
    <article
      data-testid={`bot-card-${card.cardId}`}
      data-card-kind={card.kind}
      className={`ds-card-enter flex flex-col gap-3 rounded-[16px] bg-[var(--s1,var(--card))] p-4 ${
        needsHighlight && meta.tone === "needs" ? "ds-amber-rim" : ""
      }`}
      style={
        needsHighlight && meta.tone === "needs"
          ? undefined
          : {
              boxShadow: needsHighlight
                ? `inset 0 1px 0 var(--hl-2), inset 0 0 0 1px color-mix(in oklch, ${TONE_VARS[meta.tone]} 38%, transparent), var(--lift-2)`
                : "inset 0 1px 0 var(--hl), inset 0 0 0 1px var(--line), var(--lift-1)",
            }
      }
    >
      <header className="flex flex-wrap items-center gap-2.5">
        <BotCharacter
          seed={`${card.botId}:${card.botName}`}
          state={meta.characterState}
          size={30}
          ground="var(--s1, var(--card))"
          testId={`bot-card-avatar-${card.cardId}`}
        />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[12.5px] leading-[18px] font-semibold text-foreground">
            {card.botName}
          </div>
        </div>
        <ToneBadge tone={meta.tone} glyph={meta.glyph}>
          {t(meta.label)}
        </ToneBadge>
        {isHighRisk ? (
          <ToneBadge tone="failed" glyph="lock">
            {t("bots.card.biometricBadge")}
          </ToneBadge>
        ) : null}
      </header>

      {stoppedRun ? (
        <p className="text-[length:var(--t-ui)] break-keep text-foreground">
          {t("bots.stoppedRun")}
        </p>
      ) : null}

      <div
        data-testid={`desk-action-summary-${card.cardId}`}
        className="authority rounded-[12px] bg-[var(--s2,var(--secondary))] p-3"
        style={{
          boxShadow:
            "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--fg) 20%, transparent)",
        }}
      >
        {stoppedRun ? null : (
          <>
            <p className="mb-2 flex items-center gap-1.5 text-3xs leading-[var(--lh-3xs)] font-bold tracking-[0.1em] text-foreground/80 uppercase">
              <StatusGlyph kind="shield" className="size-3.5 shrink-0" />
              <span>{t("bots.card.summaryTitle")}</span>
            </p>
            <div className="mb-2 break-keep text-[length:var(--t-ui)] leading-[var(--lh-ui)] font-medium text-foreground">
              {verifiedSummary}
            </div>
            <dl className="kv text-2xs leading-[var(--lh-2xs)]">{facts}</dl>
          </>
        )}
        <details
          data-diagnostics-drawer="true"
          className={`text-2xs text-muted-foreground ${
            stoppedRun ? "" : "mt-2 border-t border-[var(--line,var(--border))] pt-1.5"
          }`}
        >
          <summary className="cursor-pointer select-none font-medium hover:text-foreground">
            {t("bots.card.details")}
          </summary>
          <dl className="kv mt-1.5 text-[10.5px]">
            {stoppedRun ? facts : null}
            <dt className="font-semibold text-muted-foreground">{t("bots.card.approvalId")}</dt>
            <dd className="font-mono break-all text-foreground">{card.approvalId}</dd>
            <dt className="font-semibold text-muted-foreground">{t("bots.card.runId")}</dt>
            <dd className="font-mono break-all text-foreground">{card.runId}</dd>
            <dt className="font-semibold text-muted-foreground">payload sha256</dt>
            <dd className="font-mono break-all text-foreground">
              {(card.payloadSha256 ?? "").slice(0, 12)}
            </dd>
            <dt className="font-semibold text-muted-foreground">policy_epoch</dt>
            <dd className="font-mono break-all text-foreground">
              {card.policyEpoch} · {t("bots.card.expires", { at: card.expiresAt })}
            </dd>
          </dl>
        </details>
      </div>

      {card.sendPreview ? (
        <ApprovalSendPreviewCard preview={card.sendPreview} cardId={card.cardId} />
      ) : null}

      {card.botExplanation ? (
        <div
          data-testid={`bot-explanation-${card.cardId}`}
          className="bot-prose rounded-[12px] border border-dashed border-foreground/25 bg-foreground/[0.04] p-3 font-mono text-[11px] leading-[1.65] whitespace-pre-wrap text-muted-foreground"
        >
          <span className="mb-1.5 block font-sans text-[10px] leading-[13px] font-bold tracking-[0.1em] text-muted-foreground/80 uppercase">
            {t("bots.card.botText")}
          </span>
          {sanitizeBotSummaryDisplay(card.botExplanation)}
        </div>
      ) : null}

      {isHighRisk && !isAfReadOnlyLink ? (
        <p
          className="flex items-center gap-1.5 text-[11px] font-semibold"
          style={{ color: TONE_VARS.failed }}
        >
          <StatusGlyph kind="lock" className="size-3.5 shrink-0" />
          <span>{t("bots.card.biometricNotice")}</span>
        </p>
      ) : null}

      {!isAfReadOnlyLink &&
      !stoppedRun &&
      card.kind === "question" &&
      card.questionOptions &&
      card.questionOptions.length > 0 ? (
        <fieldset
          className="flex flex-wrap gap-1.5 border-0 p-0"
          aria-label={t("bots.card.options")}
        >
          {(() => {
            const seen = new Map<string, number>();
            return card.questionOptions.map((opt) => {
              const count = (seen.get(opt) ?? 0) + 1;
              seen.set(opt, count);
              const checked = selectedOption === opt;
              return (
                <label
                  key={`${card.cardId}-opt-${opt}-${count}`}
                  className={`ds-press flex cursor-pointer items-center gap-1.5 rounded-[9px] border px-2.5 py-1.5 text-xs font-medium ${
                    checked
                      ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground shadow-[var(--lift-1)]"
                      : "border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground hover:text-foreground"
                  }`}
                >
                  <input
                    type="radio"
                    name={`question-${card.cardId}`}
                    value={opt}
                    checked={checked}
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
        <label className="flex cursor-pointer items-center gap-2 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs text-foreground">
          <input
            type="checkbox"
            checked={confirmedHuman}
            onChange={(event) => setConfirmedHuman(event.target.checked)}
          />
          <span>{t("bots.card.confirmHuman")}</span>
        </label>
      ) : null}

      <div className="flex flex-wrap items-center gap-2 pt-0.5">
        {isAfReadOnlyLink ? (
          <div className="flex flex-col gap-1">
            <a
              data-testid={`af-link-only-${card.cardId}`}
              href={safeAfHref(card.afWorkflowHref)}
              className="inline-flex items-center gap-1 text-xs font-semibold underline underline-offset-2"
              style={{ color: TONE_VARS.human }}
            >
              <span>{t("bots.card.openInProject")}</span>
            </a>
            <span className="font-mono text-[10px] text-muted-foreground">
              {t("bots.card.noRunButtons")}
            </span>
          </div>
        ) : (
          actions.map((act) => (
            <button
              key={act.id}
              type="button"
              disabled={
                viewOnly ||
                (gateBlocked && (act.action === "approve" || act.action === "signoff")) ||
                (card.kind === "signoff" && act.action === "signoff" && !confirmedHuman) ||
                (card.kind === "question" && act.action === "answer" && !selectedOption)
              }
              onClick={() => triggerAction(act.action)}
              className={ACTION_VARIANT_STYLES[act.variant ?? "secondary"]}
            >
              {act.label}
            </button>
          ))
        )}
      </div>
      {error ? (
        <p
          role="alert"
          className="text-[length:var(--t-2xs)] font-semibold break-words"
          style={{ color: TONE_VARS.failed }}
        >
          {error}
        </p>
      ) : null}
    </article>
  );
}
