import type { BotAnswerChange, BotAnsweredBy } from "@codeden/contracts/bots";
import { cn } from "cn";
import { type ReactNode, useState } from "react";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { useClient } from "@/lib/api";
import { type MessageKey, type MessageParams, useI18n } from "@/lib/i18n";
import type { BotAnswerView } from "./bot-answer";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  StatusGlyph,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { bindingSaveError, type RoutingError, routingErrorText } from "./bot-routing-errors";

type Translate = (key: MessageKey, params?: MessageParams) => string;

const SOURCE_REASONS = {
  bot_model: "bots.answer.fromBotModel",
  binding: "bots.answer.fromBinding",
  default: "bots.answer.fromDefault",
} satisfies Record<BotAnsweredBy["source"], MessageKey>;

const BLOCKED_REASONS: Readonly<Record<string, MessageKey>> = {
  read_only_unsupported: "bots.answer.blocked.readOnly",
  model_not_allowed: "bots.answer.blocked.modelNotAllowed",
  provider_disabled: "bots.answer.blocked.providerDisabled",
};

type PendingAnswer =
  | {
      readonly kind: "attach";
      readonly bindingId: string;
      readonly bindingGeneration: number;
      readonly changes: readonly BotAnswerChange[];
    }
  | {
      readonly kind: "save";
      readonly bindingId: string;
      readonly save: () => Promise<void>;
      readonly changes: readonly BotAnswerChange[];
    };

function answerText(t: Translate, answer: BotAnsweredBy | null): string {
  if (!answer?.provider) return t("bots.answer.none");
  return [
    answer.providerLabel ?? answer.provider,
    answer.model ?? t("bots.answer.defaultModel"),
    ...(answer.accountId ? [t("bots.answer.account", { accountId: answer.accountId })] : []),
  ].join(" · ");
}

function blockedText(t: Translate, blocked: NonNullable<BotAnswerChange["blocked"]>): string {
  const key = BLOCKED_REASONS[blocked.code];
  return key ? t(key) : blocked.message;
}

export function BotAnswerNow({ answer }: { readonly answer: BotAnswerView }) {
  const { t } = useI18n();
  const { answeredBy, bindingId } = answer;
  return (
    <div
      data-testid="bot-answer-now"
      className="flex flex-col gap-[var(--s1u)] text-[length:var(--t-2xs)]"
    >
      <p className="text-muted-foreground">{t("bots.answer.heading")}</p>
      <p className="break-words font-semibold text-foreground">{answerText(t, answeredBy)}</p>
      {answeredBy.error ? (
        <p role="alert" className="break-words text-destructive">
          {answeredBy.error.message}
        </p>
      ) : (
        <p className="break-words text-muted-foreground">
          {t(SOURCE_REASONS[answeredBy.source], { bindingId: bindingId ?? "" })}
        </p>
      )}
    </div>
  );
}

function AnswerChangeItem({ change }: { readonly change: BotAnswerChange }) {
  const { t } = useI18n();
  return (
    <li
      data-testid="bot-answer-change"
      style={change.blocked ? toneSurfaceStyle("needs") : undefined}
      className="flex flex-col gap-[var(--s1u)] rounded-[var(--r-md)] border border-line bg-[var(--sunk)] px-[var(--s3u)] py-[var(--s2_5u)] text-[length:var(--t-ui)]"
    >
      <span className="break-words font-semibold text-foreground">{change.displayName}</span>
      <span className="break-words text-fg3">
        {t("bots.answer.change", {
          before: answerText(t, change.before),
          after: answerText(t, change.after),
        })}
      </span>
      {change.blocked ? (
        <span className="flex items-start gap-[var(--s2u)] text-foreground">
          <StatusGlyph
            kind="alert"
            className="mt-[var(--s1u)] size-3.5 shrink-0 text-[var(--needs)]"
          />
          <span className="min-w-0 break-words">
            {t("bots.answer.cannotAnswerAfter", { reason: blockedText(t, change.blocked) })}
          </span>
        </span>
      ) : null}
    </li>
  );
}

function AnswerConfirmDialog({
  pending,
  clearsBotModel,
  working,
  disabled,
  onCancel,
  onConfirm,
}: {
  readonly pending: PendingAnswer;
  readonly clearsBotModel: boolean;
  readonly working: boolean;
  readonly disabled: boolean;
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
}) {
  const { t } = useI18n();
  const attach = pending.kind === "attach";
  const blocked = pending.changes.some((change) => change.blocked !== null);
  const confirmLabel: MessageKey = blocked
    ? "bots.answer.confirmAnyway"
    : attach
      ? "bots.answer.use"
      : "bots.routing.saveBinding";
  return (
    <ActionSheetDialog
      open
      onOpenChange={(open) => {
        if (!open && !working) onCancel();
      }}
      testId="bot-answer-confirm-dialog"
      title={t(attach ? "bots.answer.attachTitle" : "bots.answer.saveTitle", {
        bindingId: pending.bindingId,
      })}
      footer={
        <>
          <button
            type="button"
            className={AF_BTN_SECONDARY}
            disabled={working}
            onClick={onCancel}
            data-testid="bot-answer-cancel"
          >
            {t("ambient.cancel")}
          </button>
          <button
            type="button"
            className={AF_BTN_ACTION}
            disabled={working || disabled}
            onClick={onConfirm}
            data-testid="bot-answer-confirm"
          >
            {t(confirmLabel)}
          </button>
        </>
      }
    >
      <p className="text-[length:var(--t-ui)] text-fg3">
        {pending.changes.length === 0
          ? t("bots.answer.noChange")
          : t("bots.answer.changesIntro", { count: pending.changes.length })}
      </p>
      {pending.changes.length > 0 ? (
        <ul className="flex flex-col gap-[var(--s2u)]">
          {pending.changes.map((change) => (
            <AnswerChangeItem key={change.botId} change={change} />
          ))}
        </ul>
      ) : null}
      <p className="text-[length:var(--t-ui)] text-fg3">
        {attach && clearsBotModel ? `${t("bots.answer.clearsBotModel")} ` : null}
        {t("bots.answer.voidsApprovals")}
      </p>
    </ActionSheetDialog>
  );
}

export function useBindingAnswer({
  botId,
  answer,
  disabled,
  onChanged,
}: {
  readonly botId: string;
  readonly answer: BotAnswerView | undefined;
  readonly disabled: boolean;
  readonly onChanged?: () => void;
}): {
  readonly controlFor: (bindingId: string) => ReactNode;
  readonly message: ReactNode;
  readonly dialog: ReactNode;
  readonly confirmSave: (
    bindingId: string,
    changes: readonly BotAnswerChange[],
    save: () => Promise<void>,
  ) => void;
} {
  const client = useClient();
  const { t } = useI18n();
  const [working, setWorking] = useState(false);
  const [pending, setPending] = useState<PendingAnswer | null>(null);
  const [error, setError] = useState<RoutingError | null>(null);
  const [attachedId, setAttachedId] = useState<string | null>(null);

  const run = async (task: () => Promise<void>) => {
    setWorking(true);
    setError(null);
    setAttachedId(null);
    try {
      await task();
    } catch (err) {
      const failure = bindingSaveError(err, "bots.answer.attachFailed");
      setError(failure);
      if ("key" in failure && failure.key === "bots.routing.err.changedElsewhere") onChanged?.();
    } finally {
      setWorking(false);
    }
  };

  const askToAttach = (bindingId: string, bindingGeneration: number) =>
    run(async () => {
      const changes = await client.previewBotBinding(botId, {
        bindingId,
        expectedBindingGeneration: bindingGeneration,
        clearBotModel: true,
      });
      setPending({ kind: "attach", bindingId, bindingGeneration, changes });
    });

  const confirm = (accepted: PendingAnswer) =>
    run(async () => {
      try {
        if (accepted.kind === "save") {
          await accepted.save();
          return;
        }
        await client.switchBotBinding(botId, {
          bindingId: accepted.bindingId,
          expectedBindingGeneration: accepted.bindingGeneration,
          clearBotModel: true,
        });
        setAttachedId(accepted.bindingId);
        onChanged?.();
      } finally {
        setPending(null);
      }
    });

  const controlFor = (bindingId: string) => {
    if (!answer) return null;
    const { answeredBy, bindingGeneration } = answer;
    return answeredBy.source === "binding" && answer.bindingId === bindingId ? (
      <span
        data-testid="binding-in-use"
        className="ml-auto px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)] font-semibold text-status-done"
      >
        {t("bots.answer.inUse")}
      </span>
    ) : (
      <button
        type="button"
        disabled={disabled || working}
        onClick={() => void askToAttach(bindingId, bindingGeneration)}
        data-testid="binding-answer-btn"
        aria-label={t("bots.answer.useNamed", { bindingId })}
        className={cn(
          AF_BTN_SECONDARY,
          "ml-auto px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)]",
        )}
      >
        {t("bots.answer.use")}
      </button>
    );
  };

  const message = error ? (
    <p
      role="alert"
      data-testid="binding-answer-error"
      className="break-words text-[length:var(--t-2xs)] text-destructive"
    >
      {routingErrorText(t, error)}
    </p>
  ) : attachedId ? (
    <p
      role="status"
      data-testid="binding-answer-notice"
      className="break-words text-[length:var(--t-2xs)] text-status-done"
    >
      {t("bots.answer.attached", { bindingId: attachedId })}
    </p>
  ) : null;

  return {
    controlFor,
    message,
    confirmSave: (bindingId, changes, save) =>
      setPending({ kind: "save", bindingId, changes, save }),
    dialog: pending ? (
      <AnswerConfirmDialog
        pending={pending}
        clearsBotModel={answer?.answeredBy.source === "bot_model"}
        working={working}
        disabled={disabled}
        onCancel={() => setPending(null)}
        onConfirm={() => void confirm(pending)}
      />
    ) : null,
  };
}
