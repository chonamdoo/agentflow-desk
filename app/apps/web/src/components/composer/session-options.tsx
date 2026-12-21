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
import { t } from "@/lib/i18n";
import { sessionRecordKey, snapshotKey, useEnabledProviders } from "@/lib/queries";
import { NOT_A_REPO_ACTION_REASON, useHandoffBlocked } from "@/lib/session-actions";
import { useUiStore } from "@/stores/ui";
import { ChecksToggle } from "./checks-toggle";
import { ComposerContext, ContextWindow } from "./context-window";
import { PickerFooterAction } from "./model-picker/footer";
import { roleSwitchHint } from "./model-picker/logic";
import { ModelPicker } from "./model-picker/model-picker";
import { AutonomyPicker, PlanToggle } from "./pickers";
import { applySession, confirmAccount } from "./session-account";

function changeSummary(patch: UpdateSessionRequest): string {
  if (patch.planMode !== undefined)
    return t(patch.planMode ? "composer.planOn" : "composer.planOff");
  if (patch.untilChecksPass === false) return "Keep going until checks pass: off";
  if (patch.untilChecksPass !== undefined || patch.checkRounds !== undefined) {
    return `Keep going until checks pass${patch.checkRounds ? `, up to ${patch.checkRounds} ${patch.checkRounds === 1 ? "round" : "rounds"}` : ""}`;
  }
  if (patch.autonomy !== undefined)
    return `${t("composer.permissions")}: ${t(`composer.level.${patch.autonomy}`)}`;
  if (patch.model !== undefined && patch.effort !== undefined) return "Model and effort changed";
  return patch.model !== undefined ? "Model changed" : "Effort changed";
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
  if (patch.untilChecksPass !== undefined || patch.checkRounds !== undefined) {
    return "Applies when this turn ends.";
  }
  const live = patch.autonomy !== undefined || patch.planMode !== undefined;
  if (live && liveAutonomy) return "Applies from the next tool call.";
  return "Applies from the next turn.";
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
  const handoffBlocked = useHandoffBlocked(session);
  const role = session.role;
  const roleChat = role === "orchestrator" || role === "pm";
  const scope = { id: `session-options-${session.id}` };
  const account = useMutation({
    scope,
    mutationKey: ["session-account", session.id],
    networkMode: "always",
    retry: false,
    mutationFn: async (id: string) => {
      const sessionId = session.id;
      const outcome = await client.setSessionAccount(sessionId, id).then(
        (updated) => ({ ok: true as const, updated }),
        (error: unknown) => ({ ok: false as const, error }),
      );
      if (outcome.ok) {
        if (outcome.updated.id === sessionId) {
          applySession(queryClient, outcome.updated);
          await confirmAccount(client, queryClient, sessionId);
        } else {
          queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
            s
              ? {
                  ...s,
                  sessions: s.sessions.some((entry) => entry.id === outcome.updated.id)
                    ? s.sessions.map((entry) =>
                        entry.id === outcome.updated.id ? outcome.updated : entry,
                      )
                    : [outcome.updated, ...s.sessions],
                }
              : s,
          );
          queryClient.setQueryData<Session | null>(
            sessionRecordKey(outcome.updated.id),
            outcome.updated,
          );
        }
        return outcome.updated;
      }
      await confirmAccount(client, queryClient, sessionId);
      throw outcome.error;
    },
    onSuccess: (updated, id) => {
      if (updated.id !== session.id) {
        toast.success("새 계정으로 대화를 열었습니다. 기존 대화와 초안은 원래 계정에 보존됩니다.");
        void navigate({ to: "/sessions/$sessionId", params: { sessionId: updated.id } });
        return;
      }
      const current =
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.sessions.find((x) => x.id === session.id) ??
        queryClient.getQueryData<Session>(sessionRecordKey(session.id));
      if (current?.accountId === id) toast.success("이 세션의 계정을 변경했습니다.");
      else toast.warning("다른 변경이 있습니다. 전송 전에 현재 계정을 확인해 주세요.");
    },
    onError: (e) => {
      toast.error("전송 전에 세션 계정을 다시 확인해 주세요.", { description: e.message });
    },
  });
  const update = useMutation({
    scope,
    mutationKey: ["session-options", session.id],
    mutationFn: (patch: UpdateSessionRequest) => client.updateSession(session.id, patch),
    onSuccess: (updated, patch) => {
      applySession(queryClient, updated);
      toast.success(changeSummary(patch), {
        id: `session-options-${session.id}`,
        description: appliesFrom(patch, running, liveAutonomy),
      });
    },
    onError: (e) => toast.error("Couldn't change the session", { description: e.message }),
  });
  const save = (patch: UpdateSessionRequest) => update.mutate(patch);

  return (
    <>
      {session.role === "agent" && (
        <div className="message-settings">
          <AutonomyPicker
            value={session.autonomy}
            readOnlySupported={supportsReadOnly(providerInfo)}
            onChange={(autonomy) => {
              if (autonomy !== session.autonomy) save({ autonomy });
            }}
          />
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
          {session.checks &&
            session.checks.commands.length > 0 &&
            session.autonomy !== "read_only" && (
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
        align={roleChat ? "end" : "start"}
        lockedProvider={session.provider}
        handoff={
          session.role === "agent" && !isEverydaySession(session)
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
          !roleChat
            ? undefined
            : (close) => (
                <div className="flex w-full flex-col gap-(--s2u) px-(--s2u) py-(--s1u)">
                  <ContextWindow key={session.id} session={session} />
                  {providers.length >= 2 && (
                    <div className="border-t border-border pt-(--s1_5u)">
                      <PickerFooterAction
                        note={`${session.role === "orchestrator" ? "The orchestrator" : "Project managers"} can run on another provider.`}
                        action="Change provider"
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
        }
        value={{
          provider: session.provider,
          accountId: session.accountId,
          model: session.model,
          effort: session.effort,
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
              account.mutate(id);
          },
        }}
        shortcut
        onChange={(next) => {
          const patch: UpdateSessionRequest = {};
          if (next.model !== session.model) patch.model = next.model;
          if (next.effort !== session.effort) patch.effort = next.effort;
          if (patch.model !== undefined || patch.effort !== undefined) save(patch);
        }}
      />
      {!roleChat && <ComposerContext key={session.id} session={session} />}
    </>
  );
}
