import type { AutonomyLevel, UserInputInit } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { FolderX, MessageSquareDashed } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { EmptyState } from "@/components/common/bits";
import { Composer } from "@/components/composer/composer";
import { DraftOptions } from "@/components/composer/draft-options";
import { NewSessionStarters } from "@/components/new-session-starters";
import { ConflictCard } from "@/components/project/conflict-card";
import { NewSessionHeader } from "@/components/project/new-session-header";
import { useDraftPolicy } from "@/components/project/use-draft-policy";
import { useStartDraft } from "@/components/project/use-start-draft";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { resolveDraftChoice } from "@/lib/new-session";
import {
  getStarterCopy,
  matchesProjectRepoIssueUrl,
  type SeededIssueRef,
} from "@/lib/new-session-starters";
import {
  useEnabledProviders,
  useProject,
  useProjectChecks,
  useSnapshot,
  useSnapshotData,
} from "@/lib/queries";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";

/**
 * New session (§13): a draft that looks and works like a session, with the session composer
 * (pickers, attachments, `@` and `/`, the send keys). Nothing exists until the first send starts
 * the session; the draft (text, options, work key) is kept in the browser until then.
 */
export function NewSessionPage({ projectId }: { projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const loaded = useSnapshot().data !== undefined;
  const project = useProject(projectId);
  const providers = useEnabledProviders();
  const { lang, t } = useI18n();
  const starterCopy = useMemo(() => getStarterCopy(lang), [lang]);
  const draftKey = newSessionDraftKey(projectId);
  const composerDraft = useComposerStore((s) => getDraft(s, draftKey));
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  // Settings → Providers → Agent sessions: provider, model and effort.
  const agent = useSnapshotData((s) => s.settings.providers.agent, null);
  const draft = useNewSessionStore((s) => getNewSessionDraft(s, projectId));
  const { setChoice, setWorkKey } = useNewSessionStore.getState();
  const resolved = useMemo(
    () =>
      resolveDraftChoice(draft.choice, {
        providers,
        project,
        agent,
        defaultAutonomy,
      }),
    [draft.choice, providers, project, agent, defaultAutonomy],
  );
  const policy = useDraftPolicy(
    projectId,
    resolved,
    draft.choice.provider ?? project?.defaultProvider ?? agent?.provider,
    !!project,
  );
  const start = useStartDraft(projectId, resolved, draft.workKey, policy);
  const checks = useProjectChecks(projectId);
  const [composingProjectId, setComposingProjectId] = useState<string | null>(null);
  const [seededIssue, setSeededIssue] = useState<SeededIssueRef | null>(null);
  const [issueSendBlocked, setIssueSendBlocked] = useState<{
    projectId: string;
    message: string;
  } | null>(null);
  const [verifyingProjectId, setVerifyingProjectId] = useState<string | null>(null);
  const activeProjectIdRef = useRef(projectId);
  const sendCheckSeqRef = useRef(0);
  const verifyingProjectRef = useRef<string | null>(null);
  activeProjectIdRef.current = projectId;

  const draftHasText = composerDraft.text.trim().length > 0;
  const activeComposing = composingProjectId === projectId;
  const activeSeededIssue =
    seededIssue && seededIssue.projectId === projectId && draftHasText ? seededIssue : null;
  const activeIssueSendBlocked =
    issueSendBlocked && issueSendBlocked.projectId === projectId && draftHasText
      ? issueSendBlocked.message
      : null;
  const verifyingIssueSend = verifyingProjectId === projectId;

  // Open ready to type, like a session.
  useEffect(() => useComposerStore.getState().focus(), []);

  const handleSend = async (input: UserInputInit) => {
    if (verifyingProjectRef.current === projectId) return;
    if (!activeSeededIssue) {
      start.send(input);
      return;
    }
    const targetProjectId = projectId;
    const issueNumber = activeSeededIssue.number;
    const offline =
      disconnected || (typeof navigator !== "undefined" && navigator.onLine === false);
    if (offline || !project || project.kind !== "github" || project.archivedAt) {
      setSeededIssue(null);
      setIssueSendBlocked({
        projectId: targetProjectId,
        message: starterCopy.issueSendBlockedUnverified(issueNumber),
      });
      return;
    }
    const seq = ++sendCheckSeqRef.current;
    verifyingProjectRef.current = targetProjectId;
    setVerifyingProjectId(targetProjectId);
    setIssueSendBlocked(null);
    try {
      const fresh = await client.github.issue(targetProjectId, issueNumber);
      if (sendCheckSeqRef.current !== seq || activeProjectIdRef.current !== targetProjectId) {
        return;
      }
      if (
        fresh.projectId !== targetProjectId ||
        fresh.state !== "open" ||
        fresh.closedAt !== null ||
        !matchesProjectRepoIssueUrl(
          fresh.url,
          project.github.owner,
          project.github.repo,
          issueNumber,
        )
      ) {
        setSeededIssue(null);
        setIssueSendBlocked({
          projectId: targetProjectId,
          message: starterCopy.issueSendBlockedClosed(issueNumber),
        });
        void queryClient.invalidateQueries({
          queryKey: ["github", "issues", targetProjectId, "open"],
        });
        return;
      }
      setSeededIssue(null);
      start.send(input);
    } catch {
      if (sendCheckSeqRef.current !== seq || activeProjectIdRef.current !== targetProjectId) {
        return;
      }
      setSeededIssue(null);
      setIssueSendBlocked({
        projectId: targetProjectId,
        message: starterCopy.issueSendBlockedUnverified(issueNumber),
      });
    } finally {
      if (sendCheckSeqRef.current === seq) {
        verifyingProjectRef.current = null;
        setVerifyingProjectId(null);
      }
    }
  };

  // Nothing until the snapshot has loaded, so a cold start never flashes "not found".
  if (!loaded) return null;
  if (!project) {
    return (
      <EmptyState icon={<FolderX />} title={t("newSession.notFoundTitle")} className="flex-1">
        {t("newSession.notFoundBody")}
      </EmptyState>
    );
  }

  const draftActionBlockedReason =
    policy.message ??
    (project.killSwitch
      ? starterCopy.blockedNotice
      : project.archivedAt
        ? starterCopy.blockedNotice
        : hostMode === "boot-hold"
          ? starterCopy.blockedNotice
          : resolved.provider === null
            ? starterCopy.blockedNotice
            : null);

  return (
    <div
      className="flex min-h-0 flex-1 flex-col"
      data-testid="new-session"
      onCompositionStart={() => setComposingProjectId(projectId)}
      onCompositionEnd={() => setComposingProjectId(null)}
    >
      <NewSessionHeader
        project={project}
        workKey={draft.workKey}
        onWorkKey={(key) => setWorkKey(projectId, key)}
      />
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-4 py-6 scroll-pb-6 scroll-thin sm:px-6">
        <div className="mx-auto mt-auto flex w-full max-w-[860px] flex-col items-center py-4 text-center">
          <div className="card mb-4 flex size-12 items-center justify-center text-[var(--fg3)]">
            <MessageSquareDashed className="size-5" />
          </div>
          <h2 className="t-display text-[var(--fg)]">{t("newSession.title")}</h2>
          <p className="t-body ink2 mt-2.5 max-w-[52ch]">
            {project.isGitRepo === false
              ? t("newSession.descRepoRoot")
              : resolved.workspace === "repo_root"
                ? t("newSession.descProjectFolder")
                : t("newSession.descWorktree")}
          </p>
          <div
            data-testid="new-session-preflight"
            className="mt-5 flex flex-wrap items-center justify-center gap-2"
          >
            <span className="chip t-3xs font-mono" data-preflight="location">
              {resolved.workspace === "repo_root"
                ? t("newSession.projectFolder")
                : t("newSession.newWorktree")}
            </span>
            <span className="chip t-3xs font-mono" data-preflight="model">
              {resolved.provider
                ? `${resolved.model ?? resolved.provider.displayName}${resolved.effort ? ` · ${resolved.effort}` : ""}`
                : t("newSession.noProvider")}
            </span>
            <span className="chip t-3xs font-mono" data-preflight="permission">
              {resolved.autonomy}
            </span>
            <span
              className={
                resolved.planMode
                  ? "chip t-3xs font-mono text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]"
                  : "chip t-3xs font-mono text-[var(--fg3)]"
              }
              data-preflight="plan"
              data-active={resolved.planMode || undefined}
            >
              {resolved.planMode ? t("newSession.planFirst") : t("newSession.planOff")}
            </span>
            <span
              className={
                resolved.untilChecksPass
                  ? "chip t-3xs font-mono text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]"
                  : "chip t-3xs font-mono text-[var(--fg3)]"
              }
              data-preflight="checks"
              data-active={resolved.untilChecksPass || undefined}
            >
              {resolved.untilChecksPass
                ? t("newSession.checksCount", { rounds: resolved.checkRounds })
                : t("newSession.checksOff")}
            </span>
          </div>
          <NewSessionStarters
            key={project.id}
            project={project}
            lang={lang}
            supportsSlashCommands={resolved.provider !== null}
            isComposing={activeComposing}
            hasConflict={Boolean(start.conflict)}
            sending={start.sending || verifyingIssueSend}
            draftActionBlockedReason={draftActionBlockedReason}
            issueSendBlockedMessage={activeIssueSendBlocked}
            onDismissIssueSendBlocked={() => setIssueSendBlocked(null)}
            onSeededIssueChange={setSeededIssue}
          />
        </div>
      </div>
      {start.conflict && (
        <div className="mx-auto w-full max-w-[860px] px-3 pb-4 sm:px-6">
          <ConflictCard
            conflict={start.conflict}
            decideWith={start.decide}
            onResolved={start.onConflictResolved}
            startBlocked={start.startBlocked}
            replace
          />
        </div>
      )}
      <Composer
        draftKey={newSessionDraftKey(projectId)}
        source={{ kind: "project", projectId, provider: resolved.provider?.id ?? null }}
        placeholder={t("newSession.placeholder")}
        options={
          <DraftOptions
            providers={providers}
            accounts={policy.accounts}
            choice={draft.choice}
            resolved={resolved}
            checks={checks}
            projectPath={project.path}
            onChange={(choice) => setChoice(projectId, choice)}
          />
        }
        pinnedBanner={
          policy.message ? (
            <div
              role="status"
              data-testid="draft-policy"
              className="flex max-h-32 flex-wrap items-center gap-2 overflow-y-auto px-3 py-2 text-sm"
            >
              <span>{policy.message}</span>
              {policy.candidates.map(({ provider, model, account }) => (
                <button
                  key={JSON.stringify([provider, account, model])}
                  type="button"
                  className="chip"
                  disabled={start.sending}
                  onClick={() =>
                    setChoice(projectId, {
                      ...draft.choice,
                      provider,
                      accountId: account === "default" ? null : account,
                      model,
                      effort: null,
                    })
                  }
                >
                  {provider} · {model} · {account}
                </button>
              ))}
              <button
                type="button"
                className="chip"
                disabled={policy.pending}
                onClick={policy.refresh}
              >
                다시 확인
              </button>
            </div>
          ) : null
        }
        sending={start.sending || !!policy.message || verifyingIssueSend}
        onSend={(input) => void handleSend(input)}
      />
    </div>
  );
}
