import {
  isEverydaySession,
  type Session,
  type Snapshot,
  type UpdateSessionRequest,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  isReadOnlyChat,
  isReadOnlyRefusal,
  requestedAutonomy,
  shownAutonomy,
} from "@/lib/fork-origin";
import { t } from "@/lib/i18n";
import { sessionRecordKey, snapshotKey, useEnabledProviders } from "@/lib/queries";
import { NOT_A_REPO_ACTION_REASON, useHandoffBlocked } from "@/lib/session-actions";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { ChecksToggle } from "./checks-toggle";
import { ContextWindow } from "./context-window";
import { getEffortShortcutLabel } from "./effort-shortcut";
import { PickerFooterAction } from "./model-picker/footer";
import { roleSwitchHint } from "./model-picker/logic";
import { ModelPicker } from "./model-picker/model-picker";
import { PlanToggle } from "./pickers";
import { applySession, useAccountSwitch, useSessionOptionsKeys } from "./session-account";

function changeSummary(patch: UpdateSessionRequest): string {
  const isKo = useLocaleStore.getState().language === "ko";
  if (patch.planMode !== undefined)
    return t(patch.planMode ? "composer.planOn" : "composer.planOff");
  if (patch.untilChecksPass === false) {
    return isKo ? "검사 통과까지 계속: 끄기" : "Keep going until checks pass: off";
  }
  if (patch.untilChecksPass !== undefined || patch.checkRounds !== undefined) {
    if (isKo) {
      return `검사 통과까지 계속${patch.checkRounds ? ` (최대 ${patch.checkRounds}회)` : ""}`;
    }
    return `Keep going until checks pass${patch.checkRounds ? `, up to ${patch.checkRounds} ${patch.checkRounds === 1 ? "round" : "rounds"}` : ""}`;
  }
  if (patch.autonomy !== undefined)
    return `${t("composer.permissions")}: ${t(`composer.level.${patch.autonomy}`)}`;
  if (patch.model !== undefined && patch.effort !== undefined) {
    return isKo ? "모델과 생각하는 정도를 바꿨어요" : "Model and effort changed";
  }
  if (patch.model !== undefined) return isKo ? "모델을 바꿨어요" : "Model changed";
  if (patch.serviceTier !== undefined && patch.effort === undefined) {
    return isKo ? "속도를 바꿨어요" : "Speed changed";
  }
  return isKo ? "생각하는 정도를 바꿨어요" : "Effort changed";
}

/**
 * When a change made during a running turn takes effect. Model and effort always wait for the
 * next turn; autonomy and plan mode reach the running turn from its next tool call when the
 * provider reports `liveAutonomy`.
 */
export function appliesFrom(
  patch: UpdateSessionRequest,
  running: boolean,
  liveAutonomy: boolean,
): string | undefined {
  if (!running) return undefined;
  const isKo = useLocaleStore.getState().language === "ko";
  if (patch.untilChecksPass !== undefined || patch.checkRounds !== undefined) {
    return isKo ? "이번 답변이 끝난 뒤 적용돼요." : "Applies when this turn ends.";
  }
  const live = patch.autonomy !== undefined || patch.planMode !== undefined;
  if (live && liveAutonomy) {
    return isKo ? "다음 도구 실행부터 적용돼요." : "Applies from the next tool call.";
  }
  return isKo ? "다음 답변부터 적용돼요." : "Applies from the next turn.";
}

/**
 * Model, effort, autonomy, plan mode and the checks loop for a session: a change is saved with
 * `PATCH /api/sessions/:id`. Model and effort apply from the next turn (a running turn keeps
 * its settings); autonomy and plan mode apply from the next tool call or the next turn, as the
 * provider allows. The provider is fixed for the life of a session, so the picker shows the
 * other providers locked; in an agent session they offer to hand the work off to a new session
 * on that provider (§9), and in the orchestrator's or a PM's they point to the role's provider
 * setting (§8.1). The pickers show the server's values, never a local-only choice.
 */
export function SessionOptions({
  session,
  running,
  sending = false,
}: {
  session: Session;
  running: boolean;
  sending?: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const providers = useEnabledProviders(session.provider);
  const providerInfo = providers.find((p) => p.id === session.provider);
  const liveAutonomy = providerInfo?.capabilities.liveAutonomy ?? false;
  const setHandoff = useUiStore((s) => s.setHandoff);
  const capabilities = useCapabilities();
  const handoffAvailable = isCapabilityAvailable(capabilities, "sessions.handoff");
  const pickerRequest = useUiStore((s) =>
    s.accountPickerRequest?.sessionId === session.id ? s.accountPickerRequest.n : 0,
  );
  const handoffBlocked = useHandoffBlocked(session);
  const role = session.role;
  const autonomy = shownAutonomy(session);
  const requested = requestedAutonomy(session);
  const roleChat = role === "orchestrator" || role === "pm";
  const { scope, mutationKey: optionsMutationKey } = useSessionOptionsKeys(session.id);
  const account = useAccountSwitch({
    sessionId: session.id,
    onNewSession: () => ({
      title: "새 계정으로 대화를 열었습니다. 기존 대화와 초안은 원래 계정에 보존됩니다.",
    }),
    onSameSession: (targetSessionId, id) => {
      const current =
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.sessions.find((x) => x.id === targetSessionId) ??
        queryClient.getQueryData<Session>(sessionRecordKey(targetSessionId));
      if (current?.accountId === id) {
        useUiStore.getState().setAccountBlocked(targetSessionId, undefined);
        toast.success("이 세션의 계정을 변경했습니다.");
      } else toast.warning("다른 변경이 있습니다. 전송 전에 현재 계정을 확인해 주세요.");
    },
    onError: (e) => {
      toast.error("전송 전에 세션 계정을 다시 확인해 주세요.", { description: e.message });
    },
  });
  const update = useMutation({
    scope,
    mutationKey: optionsMutationKey,
    mutationFn: (patch: UpdateSessionRequest) => client.updateSession(session.id, patch),
    onSuccess: (updated, patch) => {
      applySession(queryClient, updated);
      toast.success(changeSummary(patch), {
        id: `session-options-${session.id}`,
        description: appliesFrom(patch, running, liveAutonomy),
      });
    },
    onError: (e) =>
      toast.error("대화를 바꿀 수 없어요", {
        description: isReadOnlyRefusal(e) ? t("composer.readOnlyChat") : e.message,
      }),
  });
  const save = (patch: UpdateSessionRequest) => update.mutate(patch);

  return (
    <>
      {session.role === "agent" && (
        <div className="message-settings">
          {providerInfo && (
            <PlanToggle
              value={session.planMode ?? false}
              unavailable={
                providerInfo.capabilities.planMode
                  ? undefined
                  : { provider: providerInfo.displayName, wasOn: session.planMode ?? false }
              }
              onChange={(planMode) => save({ planMode })}
            />
          )}
          {session.checks && session.checks.commands.length > 0 && autonomy !== "read_only" && (
            <ChecksToggle
              checks={session.checks.commands}
              value={session.checks}
              onChange={(next) =>
                save({ untilChecksPass: next.untilPass, checkRounds: next.maxRounds })
              }
            />
          )}
        </div>
      )}
      <ModelPicker
        providers={providers}
        trackAccountSelection
        hostLoginInUse={session.hostLoginInUse === true && session.accountId == null}
        align={roleChat ? "end" : "start"}
        lockedProvider={session.provider}
        handoff={
          handoffAvailable && session.role === "agent" && !isEverydaySession(session)
            ? {
                blocked: handoffBlocked,
                // A folder that isn't a repository won't become one when a turn ends.
                lasting: handoffBlocked === NOT_A_REPO_ACTION_REASON,
                onHandoff: (provider) => setHandoff({ sessionId: session.id, provider }),
              }
            : undefined
        }
        // The orchestrator and PMs can't be handed off: their provider is the role's setting.
        switchHint={roleChat ? roleSwitchHint(role) : undefined}
        footer={
          roleChat
            ? (close) => (
                <div className="flex w-full flex-col gap-(--s2u) px-(--s2u) py-(--s1u)">
                  <ContextWindow key={session.id} session={session} />
                  {providers.length >= 2 && (
                    <div className="pt-(--s1_5u)">
                      <PickerFooterAction
                        note={
                          session.role === "orchestrator"
                            ? "오케스트레이터는 다른 프로바이더에서도 실행할 수 있어요."
                            : "프로젝트 매니저는 다른 프로바이더에서도 실행할 수 있어요."
                        }
                        action="프로바이더 바꾸기"
                        onClick={() => {
                          close();
                          void navigate({
                            to: "/settings/$section",
                            params: { section: "providers" },
                          });
                        }}
                      />
                    </div>
                  )}
                </div>
              )
            : undefined
        }
        value={{
          provider: session.provider,
          accountId: session.accountId,
          model: session.model,
          effort: session.effort,
          serviceTier: session.serviceTier ?? null,
        }}
        sessionAccount={{
          disabled: running || sending || account.isPending || update.isPending,
          select: (id) => {
            if (
              !running &&
              !sending &&
              !account.isPending &&
              !update.isPending &&
              id !== (session.accountId ?? null)
            )
              account.start(id, undefined);
          },
        }}
        permissions={
          role === "agent"
            ? {
                value: requested,
                effective: autonomy,
                readOnlySupported: supportsReadOnly(providerInfo),
                lockedReason: isReadOnlyChat(session) ? t("composer.readOnlyChat") : undefined,
                onChange: (next) => {
                  if (next !== requested) save({ autonomy: next });
                },
              }
            : undefined
        }
        shortcut
        effortShortcutLabel={running || sending ? null : getEffortShortcutLabel()}
        showServiceTier
        openRequest={pickerRequest}
        onChange={(next) => {
          const patch: UpdateSessionRequest = {};
          if (next.model !== session.model) patch.model = next.model;
          if (next.effort !== session.effort) patch.effort = next.effort;
          if (
            next.serviceTier !== undefined &&
            (next.serviceTier ?? null) !== (session.serviceTier ?? null)
          ) {
            patch.serviceTier = next.serviceTier;
          }
          if (
            patch.model !== undefined ||
            patch.effort !== undefined ||
            patch.serviceTier !== undefined
          ) {
            save(patch);
          }
        }}
      />
    </>
  );
}
