import {
  type OutboundSendPreview,
  type SkillScriptDetails,
  SkillScriptDetailsSchema,
} from "@codeden/contracts";
import { useState } from "react";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { useConnectionStore } from "@/stores/connection";
import { ApprovalSendPreviewCard } from "./approval-send-preview-card";
import { BotAvatar, type BotCharacterState } from "./bot-character";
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
  skillScript?: SkillScriptDetails;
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
    parts.push(`검사: ${descriptor.wallKind}`);
  }
  return formatVisibleApprovalText(parts.join(" · "));
}

export function isStoppedRunCard(card: BotCardItem): boolean {
  return card.source === "needs_you_run" && card.descriptor.actionClass === "resume_run";
}

function formatScriptFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

const CARD_KIND_META: Record<
  BotCardKind,
  {
    label: string;
    tone: ToneKey;
    glyph: StatusGlyphKind;
    characterState: BotCharacterState;
  }
> = {
  approval: {
    label: "확인 필요",
    tone: "needs",
    glyph: "needs",
    characterState: "NEEDS_YOU",
  },
  question: {
    label: "질문",
    tone: "running",
    glyph: "working",
    characterState: "NEEDS_YOU",
  },
  takeover: {
    label: "직접 제어 필요",
    tone: "human",
    glyph: "lock",
    characterState: "HUMAN_CONTROL",
  },
  signoff: {
    label: "산출물 검수",
    tone: "sealed",
    glyph: "done",
    characterState: "READY_TO_MERGE",
  },
  delegation: {
    label: "작업 맡기기",
    tone: "human",
    glyph: "branch",
    characterState: "WORKING",
  },
  governance: {
    label: "비용·반복 점검",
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
  avatarSeed?: string | null;
  onDispatchTicket: (ticket: CardTicketDispatch) => void;
  gateBlocked?: boolean;
  submitting?: boolean;
  error?: string;
}

export function BotCardView({
  card,
  avatarSeed,
  onDispatchTicket,
  gateBlocked = false,
  submitting = false,
  error,
}: BotCardViewProps) {
  const [selectedOption, setSelectedOption] = useState<string>("");
  const [confirmedHuman, setConfirmedHuman] = useState(false);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const { t } = useI18n();
  const skillScriptParsed = card.skillScript
    ? SkillScriptDetailsSchema.safeParse(card.skillScript)
    : null;
  const skillScript = skillScriptParsed?.success ? skillScriptParsed.data : undefined;
  const stoppedRun = isStoppedRunCard(card);
  const actions: BotCardActionSpec[] = stoppedRun
    ? [{ id: "deny", action: "deny", label: t("bots.cancelStoppedRun"), variant: "danger" }]
    : (card.actions ?? []);
  const verifiedSummary = formatActionDescriptorSummary(card.descriptor);
  const isAfReadOnlyLink =
    card.isAfItem === true || card.source === "af_workflow" || card.kind === "delegation";
  const resolvedKind: BotCardKind = Object.hasOwn(CARD_KIND_META, card.kind)
    ? card.kind
    : "approval";
  const meta = CARD_KIND_META[resolvedKind];
  const isHighRisk =
    card.descriptor.actionClass === "financial" || card.descriptor.actionClass === "destructive";
  const needsHighlight =
    !isAfReadOnlyLink && (resolvedKind === "approval" || resolvedKind === "takeover");

  const triggerAction = (action: BotCardActionType) => {
    if (isAfReadOnlyLink || submitting) return;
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

  if (skillScript) {
    return (
      <article
        data-testid={`bot-card-${card.cardId}`}
        data-card-kind={card.kind}
        data-skill-script="true"
        className="ds-card-enter ds-amber-rim flex flex-col gap-[var(--s3u)] rounded-[var(--r-xl)] bg-[var(--s1,var(--card))] p-[var(--s4u)]"
      >
        <header className="flex flex-wrap items-start gap-[var(--s2_5u)]">
          <BotAvatar
            bot={{ botId: card.botId, name: card.botName, avatarSeed }}
            state={meta.characterState}
            size={30}
            ground="var(--s1, var(--card))"
            testId={`bot-card-avatar-${card.cardId}`}
          />
          <div className="min-w-0 flex-1">
            <h3 className="break-keep text-[length:var(--t-title)] leading-[var(--lh-title)] font-semibold text-foreground">
              {t("bots.skillScript.title")}
            </h3>
            <p className="mt-[var(--s0_5u)] break-words text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] text-muted-foreground">
              {formatVisibleApprovalText(card.botName)} ·{" "}
              {formatVisibleApprovalText(skillScript.skillName)}
            </p>
          </div>
          <ToneBadge tone={meta.tone} glyph={meta.glyph}>
            {meta.label}
          </ToneBadge>
        </header>

        <InvisibleCharsWarning
          count={countInvisibleControlChars([
            card.botName,
            skillScript.skillName,
            ...skillScript.files.map((file) => file.relPath),
          ])}
          testId={`bot-card-invisible-chars-warning-${card.cardId}`}
        />

        <div
          data-testid={`desk-action-summary-${card.cardId}`}
          className="flex flex-col gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-[var(--s3u)]"
        >
          <p className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
            {t("bots.skillScript.filesHeading")}
          </p>
          <ul
            data-testid={`skill-script-files-${card.cardId}`}
            className="flex flex-col gap-[var(--s1_5u)]"
          >
            {skillScript.files.map((file) => (
              <li
                key={`${file.relPath}:${file.sha256}`}
                className="flex items-start justify-between gap-[var(--s2u)] text-[length:var(--t-ui)] leading-[var(--lh-ui)]"
              >
                <span className="min-w-0 flex-1 break-all font-mono text-foreground">
                  {formatVisibleApprovalText(file.relPath)}
                </span>
                <span className="shrink-0 font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                  {formatScriptFileSize(file.bytes)}
                </span>
              </li>
            ))}
          </ul>
          <p className="break-keep text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] text-muted-foreground">
            {t("bots.skillScript.keptUntil")}
          </p>
          <details
            data-diagnostics-drawer="true"
            className="border-t border-[var(--line,var(--border))] pt-[var(--s1_5u)] text-[length:var(--t-3xs)] text-muted-foreground"
          >
            <summary className="cursor-pointer select-none font-medium hover:text-foreground">
              {t("bots.card.verificationDetails")}
            </summary>
            <dl className="kv mt-[var(--s1_5u)] text-[length:var(--t-3xs)]">
              <dt className="font-semibold text-muted-foreground">skillId</dt>
              <dd className="break-all font-mono text-foreground">{skillScript.skillId}</dd>
              <dt className="font-semibold text-muted-foreground">tree sha256</dt>
              <dd className="break-all font-mono text-foreground">
                {skillScript.treeSha256.slice(0, 12)}
              </dd>
              <dt className="font-semibold text-muted-foreground">payload sha256</dt>
              <dd className="break-all font-mono text-foreground">
                {(card.payloadSha256 ?? "").slice(0, 12)}
              </dd>
              <dt className="font-semibold text-muted-foreground">policy_epoch</dt>
              <dd className="break-all font-mono text-foreground">
                {card.policyEpoch} · {t("bots.card.expiresAt", { time: card.expiresAt })}
              </dd>
            </dl>
          </details>
        </div>

        {viewOnly ? null : (
          <div className="flex flex-wrap items-center gap-[var(--s2u)] pt-[var(--s0_5u)]">
            {actions.map((act) => {
              const label =
                act.action === "approve"
                  ? t("bots.skillScript.approve")
                  : act.action === "deny"
                    ? t("bots.skillScript.deny")
                    : act.label;
              const variant =
                act.action === "approve"
                  ? "primary"
                  : act.action === "deny"
                    ? "danger"
                    : (act.variant ?? "secondary");
              return (
                <button
                  key={act.id}
                  type="button"
                  disabled={submitting || (gateBlocked && act.action === "approve")}
                  onClick={() => triggerAction(act.action)}
                  className={`${ACTION_VARIANT_STYLES[variant]} max-md:min-h-[var(--sz-control-lg)]`}
                >
                  {label}
                </button>
              );
            })}
          </div>
        )}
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

  return (
    <article
      data-testid={`bot-card-${card.cardId}`}
      data-card-kind={card.kind}
      className={`ds-card-enter flex flex-col gap-3 rounded-[var(--r-lg)] bg-[var(--s1,var(--card))] p-4 ${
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
        <BotAvatar
          bot={{ botId: card.botId, name: card.botName, avatarSeed }}
          state={meta.characterState}
          size={30}
          ground="var(--s1, var(--card))"
          testId={`bot-card-avatar-${card.cardId}`}
        />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[length:var(--t-ui)] leading-[var(--lh-2xs)] font-semibold text-foreground">
            {formatVisibleApprovalText(card.botName)}
          </div>
          <div className="truncate font-mono text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] text-muted-foreground">
            {card.approvalId} · {card.runId}
          </div>
        </div>
        <ToneBadge tone={meta.tone} glyph={meta.glyph}>
          {meta.label}
        </ToneBadge>
        {isHighRisk ? (
          <ToneBadge tone="failed" glyph="lock">
            생체 필수
          </ToneBadge>
        ) : null}
      </header>

      <InvisibleCharsWarning
        count={countInvisibleControlChars([
          card.botName,
          card.descriptor.tool,
          card.descriptor.actionClass,
          card.descriptor.target,
          card.descriptor.amountLabel,
          card.descriptor.artifactFilename,
          card.descriptor.wallKind,
          card.sendPreview ? card.sendPreview.recipientsOrTarget.join(", ") : null,
          card.sendPreview?.accountLabel,
          card.sendPreview?.subject,
          card.sendPreview?.bodyPreview,
          card.botExplanation ? sanitizeBotSummaryDisplay(card.botExplanation) : null,
          ...(card.questionOptions ?? []),
        ])}
        testId={`bot-card-invisible-chars-warning-${card.cardId}`}
      />

      <div
        data-testid={`desk-action-summary-${card.cardId}`}
        className="authority rounded-[var(--r-md)] bg-[var(--s2,var(--secondary))] p-3"
        style={{
          boxShadow:
            "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--fg) 20%, transparent)",
        }}
      >
        <p className="mb-2 flex items-center gap-1.5 text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-bold tracking-[0.1em] text-foreground/80 uppercase">
          <StatusGlyph kind="shield" className="size-3.5 shrink-0" />
          <span>Nara 검증 요약</span>
        </p>
        <div className="mb-2 break-keep text-[length:var(--t-ui)] leading-[var(--lh-ui)] font-medium text-foreground">
          {verifiedSummary}
        </div>
        <dl className="kv text-[length:var(--t-2xs)] leading-[var(--lh-2xs)]">
          <dt className="font-semibold text-muted-foreground">작업</dt>
          <dd className="font-mono break-all text-foreground">
            {formatVisibleApprovalText(card.descriptor.tool)}{" "}
            <span className="text-muted-foreground">
              ({formatVisibleApprovalText(card.descriptor.actionClass)})
            </span>
          </dd>
          <dt className="font-semibold text-muted-foreground">대상</dt>
          <dd className="font-mono break-all text-foreground">
            {formatVisibleApprovalText(card.descriptor.target)}
            {card.descriptor.recipientCount !== undefined
              ? ` · ${card.descriptor.recipientCount}명`
              : ""}
          </dd>
          {card.descriptor.amountLabel ? (
            <>
              <dt className="font-semibold text-muted-foreground">금액</dt>
              <dd className="font-mono break-all text-foreground">
                {formatVisibleApprovalText(card.descriptor.amountLabel)}
              </dd>
            </>
          ) : null}
          {card.descriptor.artifactFilename ? (
            <>
              <dt className="font-semibold text-muted-foreground">산출물</dt>
              <dd className="font-mono break-all text-foreground">
                {formatVisibleApprovalText(card.descriptor.artifactFilename)}
              </dd>
            </>
          ) : null}
          {card.descriptor.wallKind ? (
            <>
              <dt className="font-semibold text-muted-foreground">확인 단계</dt>
              <dd className="font-mono break-all text-foreground">
                {formatVisibleApprovalText(card.descriptor.wallKind)}
              </dd>
            </>
          ) : null}
        </dl>
        <details
          data-diagnostics-drawer="true"
          className="mt-2 border-t border-[var(--line,var(--border))] pt-1.5 text-[length:var(--t-2xs)] text-muted-foreground"
        >
          <summary className="cursor-pointer select-none font-medium hover:text-foreground">
            {t("bots.card.verificationDetails")}
          </summary>
          <dl className="kv mt-1.5 text-[length:var(--t-2xs)]">
            <dt className="font-semibold text-muted-foreground">payload sha256</dt>
            <dd className="font-mono break-all text-foreground">
              {(card.payloadSha256 ?? "").slice(0, 12)}
            </dd>
            <dt className="font-semibold text-muted-foreground">policy_epoch</dt>
            <dd className="font-mono break-all text-foreground">
              {card.policyEpoch} · {t("bots.card.expiresAt", { time: card.expiresAt })}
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
          className="bot-prose rounded-[var(--r-md)] border border-dashed border-foreground/25 bg-foreground/[0.04] p-3 font-mono text-[length:var(--t-2xs)] leading-[1.65] whitespace-pre-wrap text-muted-foreground"
        >
          <span className="mb-1.5 block font-sans text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-bold tracking-[0.1em] text-muted-foreground/80 uppercase">
            봇이 쓴 글 (참고용, 판정 입력 아님)
          </span>
          {formatVisibleApprovalText(sanitizeBotSummaryDisplay(card.botExplanation))}
        </div>
      ) : null}

      {isHighRisk && !isAfReadOnlyLink ? (
        <p
          className="flex items-center gap-1.5 text-[length:var(--t-2xs)] font-semibold"
          style={{ color: TONE_VARS.failed }}
        >
          <StatusGlyph kind="lock" className="size-3.5 shrink-0" />
          <span>생체 인증 필수 — financial / destructive (자동 실행 불가 (매번 확인 필수))</span>
        </p>
      ) : null}

      {!isAfReadOnlyLink &&
      !stoppedRun &&
      card.kind === "question" &&
      card.questionOptions &&
      card.questionOptions.length > 0 ? (
        <fieldset className="flex flex-wrap gap-1.5 border-0 p-0" aria-label="질문 선택지">
          {(() => {
            const seen = new Map<string, number>();
            return card.questionOptions.map((opt) => {
              const count = (seen.get(opt) ?? 0) + 1;
              seen.set(opt, count);
              const checked = selectedOption === opt;
              return (
                <label
                  key={`${card.cardId}-opt-${opt}-${count}`}
                  className={`ds-press flex cursor-pointer items-center gap-1.5 rounded-[var(--r-md)] border px-2.5 py-1.5 text-xs font-medium ${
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
                  <span>{formatVisibleApprovalText(opt)}</span>
                </label>
              );
            });
          })()}
        </fieldset>
      ) : null}

      {card.kind === "signoff" && !isAfReadOnlyLink ? (
        <label className="flex cursor-pointer items-center gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs text-foreground">
          <input
            type="checkbox"
            checked={confirmedHuman}
            onChange={(event) => setConfirmedHuman(event.target.checked)}
          />
          <span>산출물 내용·라이선스·수치를 사람이 직접 확인했습니다</span>
        </label>
      ) : null}

      {stoppedRun ? (
        <p className="text-[length:var(--t-ui)] break-keep text-foreground">
          {t("bots.stoppedRun")}
        </p>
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
              <span>프로젝트에서 승인 열기</span>
            </a>
            <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
              여기에는 승인·머지 실행 버튼이 없습니다.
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
