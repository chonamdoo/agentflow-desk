import {
  HANDOFF_NOTE_MAX,
  isEverydaySession,
  type ProviderInfo,
  type Session,
  type SetupCheck,
} from "@codeden/contracts";
import { ArrowRightLeft, Loader2 } from "lucide-react";
import { useState } from "react";
import {
  type Availability,
  lowerFirst,
  type ModelChoice,
  providerAvailability,
} from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { isReadOnlyChat, shownAutonomy } from "@/lib/fork-origin";
import { t, useI18n } from "@/lib/i18n";
import {
  useEnabledProviders,
  useProjectArchived,
  useSession,
  useSetupStatus,
  useSnapshotData,
} from "@/lib/queries";
import {
  contextHandoffErrorMessage,
  inThreadContextHandoffBlocked,
  useContextHandoffSession,
  useHandoffBlocked,
  useHandoffSession,
} from "@/lib/session-actions";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";
import { useUiStore } from "@/stores/ui";
import { ContextHandoffLine } from "./context-handoff-line";
import { SessionTargetFields } from "./session-target-fields";

type HandoffMode = "in_thread" | "fork";

export function initialHandoffChoice(
  session: Session,
  providers: readonly ProviderInfo[],
  asked: string | null,
  checks?: readonly SetupCheck[],
): ModelChoice {
  const provider =
    (asked && providers.some((p) => p.id === asked) ? asked : null) ??
    providers.find((p) => p.id !== session.provider && providerAvailability(p.id, checks).ready)
      ?.id ??
    session.provider;
  return provider === session.provider
    ? {
        provider,
        model: session.model,
        effort: session.effort,
        accountId: session.accountId ?? null,
      }
    : { provider, model: null, effort: null, accountId: null };
}

export function handoffTargetProblem(
  session: Session,
  target: ProviderInfo | undefined,
  availability?: Availability,
) {
  if (!target) return null;
  if (availability && !availability.ready) {
    return `${target.displayName} can't start sessions: ${lowerFirst(availability.reason ?? "Not ready")}.`;
  }
  if (shownAutonomy(session) === "read_only" && !target.capabilities.readOnly) {
    return isReadOnlyChat(session)
      ? t("composer.readOnlyChatHandoff", { name: target.displayName })
      : `${target.displayName} can't run read-only sessions. Change this session's permissions first.`;
  }
  if (session.planMode && !target.capabilities.planMode) {
    return `${target.displayName} has no plan mode, and this session is still planning. Approve or leave its plan first.`;
  }
  return null;
}

export function HandoffDialog() {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const target = useUiStore((s) => s.handoff);
  const setHandoff = useUiStore((s) => s.setHandoff);
  const session = useSession(target?.sessionId);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const handoffAvailable = isCapabilityAvailable(capabilities, "sessions.handoff");
  const open = Boolean(target && session);
  return (
    <Dialog open={open} onOpenChange={(next) => !next && setHandoff(null)}>
      {target &&
        session &&
        (handoffAvailable ? (
          <HandoffForm
            key={`${session.id}:${target.provider ?? ""}`}
            session={session}
            asked={target.provider}
            onDone={() => setHandoff(null)}
          />
        ) : (
          <DialogContent className="sm:max-w-lg" data-testid="handoff-dialog">
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2">
                <ArrowRightLeft className="size-4 text-muted-foreground" />
                {isKo ? "컨텍스트 인계" : "Hand off this session"}
              </DialogTitle>
              <DialogDescription>
                {isKo
                  ? "이 서버에서는 컨텍스트 인계 기능을 사용할 수 없어요."
                  : "Session handoff is currently unavailable."}
              </DialogDescription>
            </DialogHeader>
          </DialogContent>
        ))}
    </Dialog>
  );
}

function HandoffForm({
  session,
  asked,
  onDone,
}: {
  session: Session;
  asked: string | null;
  onDone: () => void;
}) {
  const { t, lang } = useI18n();
  const isKo = lang === "ko";
  const locale = isKo ? "ko" : "en";
  const providers = useEnabledProviders();
  const checks = useSetupStatus({ staleTime: 60_000 }).data?.checks;
  const projectArchived = useProjectArchived(session.projectId);
  const writeBlocked = useWriteBlockedReason();
  const forkSupported = session.role === "agent" && !isEverydaySession(session);
  const inThreadBlocked =
    writeBlocked ??
    (projectArchived
      ? isKo
        ? "보관된 프로젝트에서는 컨텍스트를 인계할 수 없어요."
        : "Archived projects cannot perform context handoff."
      : inThreadContextHandoffBlocked(session, locale));
  const rawForkBlocked = useHandoffBlocked(session);
  const forkBlocked = writeBlocked ?? rawForkBlocked;
  const [mode, setMode] = useState<HandoffMode>(() =>
    !forkSupported || inThreadBlocked === null ? "in_thread" : "fork",
  );
  const effectiveMode: HandoffMode = forkSupported ? mode : "in_thread";
  const [picked, setPicked] = useState<ModelChoice | null>(null);
  const choice = picked ?? initialHandoffChoice(session, providers, asked, checks);
  const [note, setNote] = useState("");
  const [inThreadFailure, setInThreadFailure] = useState<string | null>(null);
  const handoff = useHandoffSession(session);
  const contextHandoff = useContextHandoffSession(session);
  const target = providers.find((p) => p.id === choice.provider);
  const name = target?.displayName ?? choice.provider;
  const availability = providerAvailability(choice.provider, checks);
  const pending = effectiveMode === "in_thread" ? contextHandoff.isPending : handoff.isPending;
  const modeBlocked = effectiveMode === "in_thread" ? inThreadBlocked : forkBlocked;
  const problem = modeBlocked ?? handoffTargetProblem(session, target, availability);

  const submitInThread = () => {
    if (problem || contextHandoff.isPending) return;
    setInThreadFailure(null);
    contextHandoff.mutate(
      {
        provider: choice.provider,
        ...(choice.model !== undefined ? { model: choice.model } : {}),
        ...(choice.accountId !== undefined ? { accountId: choice.accountId } : {}),
        ...(choice.effort !== undefined ? { effort: choice.effort } : {}),
        ...(note.trim() ? { note: note.trim() } : {}),
      },
      {
        onSuccess: onDone,
        onError: (err) => {
          setInThreadFailure(contextHandoffErrorMessage(err, locale));
        },
      },
    );
  };

  const submitFork = () => {
    if (problem || handoff.isPending) return;
    handoff.mutate(
      {
        provider: choice.provider,
        ...(choice.accountId ? { accountId: choice.accountId } : {}),
        ...(choice.model ? { model: choice.model } : {}),
        ...(choice.effort ? { effort: choice.effort } : {}),
        ...(note.trim() ? { note: note.trim() } : {}),
      },
      { onSuccess: onDone },
    );
  };

  const submit = effectiveMode === "in_thread" ? submitInThread : submitFork;

  return (
    <DialogContent className="sm:max-w-lg" data-testid="handoff-dialog">
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2">
          <ArrowRightLeft className="size-4 text-muted-foreground" />
          {isKo ? "컨텍스트 인계" : "Hand off this session"}
        </DialogTitle>
        <DialogDescription>
          {effectiveMode === "in_thread"
            ? isKo
              ? "같은 대화 안에서 제공자·모델·계정을 바꾸고 대화 문맥을 이어갑니다. 지금까지의 대화와 초안은 그대로 유지됩니다."
              : "Switch provider, model, or account inside this same conversation while carrying the context forward."
            : isKo
              ? "현재 코드와 요약 브리프를 들고 다른 제공자의 새 대화로 분기합니다. 원래 대화는 그대로 남습니다."
              : "Continue the work in a new session, on any provider. It starts from this session's code and a brief of what was done."}
        </DialogDescription>
      </DialogHeader>
      <div className="flex flex-col gap-4">
        {forkSupported ? (
          <div
            role="tablist"
            aria-label={isKo ? "인계 방식" : "Handoff mode"}
            className="grid grid-cols-2 gap-1 rounded-[var(--r-md)] bg-[var(--s2)] p-1"
          >
            <button
              type="button"
              role="tab"
              aria-selected={effectiveMode === "in_thread"}
              data-testid="handoff-mode-in-thread"
              disabled={pending}
              onClick={() => {
                setMode("in_thread");
                setInThreadFailure(null);
              }}
              className={cn(
                "nara-focus-inset rounded-[var(--r-sm)] px-2.5 py-1.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                effectiveMode === "in_thread"
                  ? "bg-[var(--paper,var(--background))] text-[var(--fg)] shadow-xs"
                  : "text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {isKo ? "같은 대화에서 인계" : "In this conversation"}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={effectiveMode === "fork"}
              data-testid="handoff-mode-fork"
              disabled={pending}
              onClick={() => {
                setMode("fork");
                setInThreadFailure(null);
              }}
              className={cn(
                "nara-focus-inset rounded-[var(--r-sm)] px-2.5 py-1.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                effectiveMode === "fork"
                  ? "bg-[var(--paper,var(--background))] text-[var(--fg)] shadow-xs"
                  : "text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {isKo ? "새 대화로 분기 인계" : "New forked session"}
            </button>
          </div>
        ) : null}

        <div className="flex flex-col gap-1.5">
          <Label>{isKo ? "이어 받을 제공자 · 모델" : "Continue with"}</Label>
          <div className="w-fit rounded-lg border border-border px-1 py-0.5">
            <ModelPicker
              providers={providers}
              trackAccountSelection
              value={choice}
              onChange={(next) => {
                setPicked(next);
                setInThreadFailure(null);
              }}
              disabled={pending}
            />
          </div>
        </div>
        <SessionTargetFields
          id="handoff-note"
          label={isKo ? "이어 받을 때 전달할 메모" : "What should it do next?"}
          value={note}
          maxLength={HANDOFF_NOTE_MAX}
          placeholder={
            isKo ? "다음 차례에 바로 이어서 할 일이나 주의사항" : "Continue where it left off"
          }
          disabled={pending}
          onChange={(val) => {
            setNote(val);
            setInThreadFailure(null);
          }}
          onSubmit={submit}
          problem={problem}
          showRecheck={Boolean(target && !modeBlocked && !availability.ready)}
          recheckCommand={availability.command}
        />
        {effectiveMode === "in_thread" && inThreadFailure ? (
          <ContextHandoffLine
            sources={[]}
            target={{ provider: choice.provider, label: choice.model?.trim() || name }}
            failed
            failureTitle={
              isKo
                ? `${choice.model?.trim() || name}로 컨텍스트를 인계하지 못했어요.`
                : `Couldn't hand off context to ${choice.model?.trim() || name}.`
            }
            failureDetail={inThreadFailure}
            onCancel={() => {
              setInThreadFailure(null);
              onDone();
            }}
            onRetry={submitInThread}
          />
        ) : null}
        {pending && (
          <p className="flex items-center gap-1.5 text-xs text-muted-foreground" role="status">
            <Loader2 className="size-3.5 animate-spin" aria-hidden />
            {effectiveMode === "in_thread"
              ? isKo
                ? "같은 대화에서 컨텍스트 인계를 준비하고 있어요…"
                : "Preparing in-thread context handoff…"
              : "Writing the handoff brief… This can take a few seconds."}
          </p>
        )}
      </div>
      <DialogFooter>
        <Button variant="ghost" onClick={onDone}>
          {t("ambient.cancel")}
        </Button>
        <Button
          data-testid="handoff-submit-btn"
          onClick={submit}
          disabled={problem !== null || pending}
        >
          {pending && <Loader2 className="animate-spin" aria-hidden />}
          {effectiveMode === "in_thread"
            ? isKo
              ? `${name}로 컨텍스트 인계`
              : `Hand off to ${name}`
            : isKo
              ? `새 ${name} 대화로 분기`
              : `Continue in new ${name} session`}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}
