import type { AfCard, Automation, InboxItem, Project, Session } from "@codeden/contracts";
import { isKnownInboxItemKind } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  AlertOctagon,
  AlertTriangle,
  Archive,
  BookOpen,
  Bot,
  CalendarClock,
  CheckCircle2,
  ChevronRight,
  Coins,
  Compass,
  FolderGit2,
  GitBranch,
  GitPullRequest,
  Lightbulb,
  Link2,
  Monitor,
  PauseCircle,
  Pin,
  PinOff,
  RotateCcw,
  Settings2,
  Shield,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Square,
} from "lucide-react";
import { useState } from "react";
import { AfHoldButton, useAfProjectHold } from "@/components/af/af-hold-banner";
import {
  type AfScopeHeaderInfo,
  type AfScopeStatus,
  BEST_EFFORT_NOTICE,
  isBestEffortGrade,
} from "@/components/af/af-scope-badge";
import type { TaskDetailTrigger } from "@/components/af/af-task-navigation";
import { SectionLabel } from "@/components/common/bits";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { TodayUsageLink, useWorkspaceBarState } from "@/components/shell/ambient-bar";
import { waitsForConfirmation } from "@/components/shell/sidebar/sidebar-bots";
import {
  ActionSheetDialog,
  Button,
  type KeyValueItem,
  KeyValueList,
} from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { useProjectActions } from "@/lib/project-actions";
import { runnerStatusText } from "@/lib/runner-status";
import { cn } from "@/lib/utils";
import { useUiStore } from "@/stores/ui";
import type { ProjectDiagnosticsState } from "./project-header";

export interface ProjectDecisionItem {
  readonly id: string;
  readonly title: string;
  readonly subtitle: string;
  readonly kind: "inbox" | "session" | "card";
  readonly inboxKind?: InboxItem["kind"];
  readonly inboxId?: string;
  readonly sessionId?: string;
  readonly runId?: string;
  readonly cardKey?: string;
}

function readAfPayloadStrings(item: InboxItem): { cardKey: string | null; run: string | null } {
  const afPayload = (item.resolution as unknown as { af?: Record<string, unknown> })?.af;
  const body = (afPayload?.body as Record<string, unknown>) ?? null;
  const cardKey =
    typeof afPayload?.cardKey === "string"
      ? afPayload.cardKey
      : typeof body?.card_id === "string"
        ? body.card_id
        : null;
  const run =
    typeof afPayload?.run === "string"
      ? afPayload.run
      : typeof body?.run_id === "string"
        ? body.run_id
        : null;
  return { cardKey, run };
}

export function ProjectSectionLabel({
  children,
  className,
}: {
  readonly children: string;
  readonly className?: string;
}) {
  return (
    <SectionLabel
      className={cn(
        "font-sans text-[length:var(--t-2xs)] font-semibold tracking-normal text-[var(--fg3)] normal-case",
        className,
      )}
    >
      {children}
    </SectionLabel>
  );
}

export function collectProjectDecisions({
  projectId,
  inbox,
  activeSessions,
  cards,
}: {
  readonly projectId: string;
  readonly inbox: readonly InboxItem[];
  readonly activeSessions: readonly Session[];
  readonly cards: readonly AfCard[];
}): ProjectDecisionItem[] {
  const items: ProjectDecisionItem[] = [];
  const seenSessions = new Set<string>();
  const seenCardKeys = new Set<string>();
  const seenRuns = new Set<string>();

  for (const item of inbox) {
    if (item.projectId !== projectId || !waitsForConfirmation(item)) continue;
    if (item.sessionId) seenSessions.add(item.sessionId);
    const { cardKey, run } = readAfPayloadStrings(item);
    if (cardKey) seenCardKeys.add(cardKey);
    if (run) seenRuns.add(run);
    items.push({
      id: `inbox:${item.id}`,
      title: item.title,
      subtitle: item.body?.trim() ?? "",
      kind: "inbox",
      inboxKind: item.kind,
      inboxId: item.id,
    });
  }

  for (const session of activeSessions) {
    if (session.status !== "waiting" || seenSessions.has(session.id)) continue;
    items.push({
      id: `session:${session.id}`,
      title: session.title ?? session.purpose,
      subtitle: session.progress?.text?.trim() || session.workKey,
      kind: "session",
      sessionId: session.id,
    });
  }

  for (const card of cards) {
    if (card.card_state.toUpperCase() !== "NEEDS_YOU") continue;
    if (seenCardKeys.has(card.key) || (card.run && seenRuns.has(card.run))) continue;
    items.push({
      id: `card:${card.key}`,
      title: card.title?.trim() || card.origin?.trim() || card.key,
      subtitle: card.run ? `run ${card.run}` : "",
      kind: "card",
      runId: card.run ?? undefined,
      cardKey: card.key,
    });
  }

  return items;
}

const NARA_STATIC_ROW_CLASS =
  "flex min-h-[var(--sz-control-lg)] w-full items-center gap-[var(--s3u)] border-b border-[var(--line)] px-[var(--s4u)] py-[var(--s3u)] text-left text-[length:var(--t-body)] last:border-b-0";

const NARA_ROW_CLASS = `${NARA_STATIC_ROW_CLASS} transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)]`;

export function ProjectDecideSection({
  items,
  onSelectRun,
}: {
  readonly items: readonly ProjectDecisionItem[];
  readonly onSelectRun: (runId: string, trigger?: TaskDetailTrigger) => void;
}) {
  const { t } = useI18n();
  if (items.length === 0) return null;

  return (
    <section
      data-testid="project-section-decide"
      aria-label={t("project.sectionDecide")}
      className="space-y-[var(--s2u)]"
    >
      <div className="flex items-center gap-[var(--s2u)]">
        <ProjectSectionLabel>{t("project.sectionDecide")}</ProjectSectionLabel>
        <span className="rounded-[var(--r-pill)] bg-[color-mix(in_oklch,var(--needs)_14%,transparent)] px-[var(--s2u)] py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)] font-semibold text-[var(--needs)] tabular-nums">
          {items.length}
        </span>
      </div>
      <div className="lst">
        {items.map((item) => {
          const fallbackLabel =
            item.kind === "inbox" && item.inboxKind
              ? isKnownInboxItemKind(item.inboxKind)
                ? t(`inbox.kindName.${item.inboxKind}`)
                : t("inbox.badgeNotice")
              : t("project.sectionDecide");
          const subtitle = item.subtitle || fallbackLabel;
          const content = (
            <>
              <span className="flex size-[var(--s5u)] shrink-0 items-center justify-center text-[var(--needs)]">
                <AlertTriangle className="size-4" aria-hidden="true" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium text-[var(--fg)]">{item.title}</span>
                <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  {subtitle}
                </span>
              </span>
              <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
            </>
          );

          if (item.kind === "inbox" && item.inboxId) {
            return (
              <Link
                key={item.id}
                to="/inbox"
                search={{ item: item.inboxId }}
                className={NARA_ROW_CLASS}
              >
                {content}
              </Link>
            );
          }

          if (item.kind === "session" && item.sessionId) {
            return (
              <Link
                key={item.id}
                to="/sessions/$sessionId"
                params={{ sessionId: item.sessionId }}
                className={NARA_ROW_CLASS}
              >
                {content}
              </Link>
            );
          }

          if (item.runId) {
            const runId = item.runId;
            return (
              <button
                key={item.id}
                type="button"
                className={NARA_ROW_CLASS}
                onClick={(event) =>
                  onSelectRun(runId, {
                    cardKey: item.cardKey ?? item.id,
                    runId,
                    control: "run",
                    element: event.currentTarget,
                  })
                }
              >
                {content}
              </button>
            );
          }

          return (
            <div key={item.id} className={NARA_STATIC_ROW_CLASS}>
              {content}
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function ProjectPmRow({
  providerLabel,
  onOpenChat,
}: {
  readonly providerLabel: string | null;
  readonly onOpenChat: () => void;
}) {
  const { t } = useI18n();
  const description = providerLabel
    ? `${t("project.sectionPmDesc")} · ${providerLabel}`
    : t("project.sectionPmDesc");

  return (
    <section data-testid="project-section-pm" aria-label={t("project.sectionPm")} className="lst">
      <button
        type="button"
        data-testid="project-open-pm-chat"
        onClick={onOpenChat}
        className={NARA_ROW_CLASS}
      >
        <span
          aria-hidden="true"
          className="flex size-[var(--s6u)] shrink-0 items-center justify-center rounded-full bg-[var(--s3)] text-[length:var(--t-2xs)] font-semibold text-[var(--fg)]"
        >
          P
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium text-[var(--fg)]">
            {t("project.sectionPm")}
          </span>
          <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {description}
          </span>
        </span>
        <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
      </button>
    </section>
  );
}

export function ProjectWorkSummaryRows({
  project,
  factory,
  hideGithubEntry = false,
  issuesCount,
  prsCount,
  githubLoading,
  githubError,
  automations,
  onOpenGithub,
}: {
  readonly project: Project;
  readonly factory: boolean;
  readonly hideGithubEntry?: boolean;
  readonly issuesCount: number;
  readonly prsCount: number;
  readonly githubLoading: boolean;
  readonly githubError: boolean;
  readonly automations: readonly Automation[];
  readonly onOpenGithub: () => void;
}) {
  const { t } = useI18n();
  const enabledAutomations = automations.filter((item) => item.enabled).length;
  const scheduleSummary =
    enabledAutomations > 0
      ? t("project.rowSchedulesCount", { count: enabledAutomations })
      : t("project.rowSchedulesNone");

  const githubSummary = githubError
    ? t("project.unknown")
    : githubLoading
      ? t("project.rowIssuesPrsLoading")
      : t("project.rowIssuesPrsCount", { prs: prsCount, issues: issuesCount });

  return (
    <div className="lst" data-testid="project-work-summary">
      {project.kind === "github" && !hideGithubEntry && (
        <button type="button" onClick={onOpenGithub} className={NARA_ROW_CLASS}>
          <GitPullRequest className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block truncate font-medium text-[var(--fg)]">
              {t("project.rowIssuesPrs")}
            </span>
            <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {githubSummary}
            </span>
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </button>
      )}
      <Link
        to="/projects/$projectId/review"
        params={{ projectId: project.id }}
        className={NARA_ROW_CLASS}
      >
        <Shield className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium text-[var(--fg)]">
            {t("project.rowReview")}
          </span>
          <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t("project.rowReviewDesc")}
          </span>
        </span>
        <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
      </Link>
      <Link
        to="/projects/$projectId/automations"
        params={{ projectId: project.id }}
        className={NARA_ROW_CLASS}
      >
        <CalendarClock className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium text-[var(--fg)]">
            {t("project.rowSchedules")}
          </span>
          {scheduleSummary && (
            <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {scheduleSummary}
            </span>
          )}
        </span>
        <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
      </Link>
      {factory && (
        <Link
          to="/projects/$projectId/factory/view"
          params={{ projectId: project.id }}
          className={NARA_ROW_CLASS}
        >
          <Sparkles className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block truncate font-medium text-[var(--fg)]">
              {t("project.rowFactory")}
            </span>
            <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {t(`project.mode.${project.autonomyMode}`)}
            </span>
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
      )}
    </div>
  );
}

export function ProjectAssetsSection({
  project,
  onOpenSettings,
  onOpenIssues,
}: {
  readonly project: Project;
  readonly onOpenSettings: () => void;
  readonly onOpenIssues: () => void;
}) {
  const { t } = useI18n();

  return (
    <section
      data-testid="project-section-assets"
      aria-label={t("project.sectionAssets")}
      className="space-y-[var(--s2u)]"
    >
      <ProjectSectionLabel>{t("project.sectionAssets")}</ProjectSectionLabel>
      <div className="lst">
        <div className={NARA_STATIC_ROW_CLASS}>
          <FolderGit2 className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block font-medium text-[var(--fg)]">{t("project.rowPath")}</span>
            <span className="block font-mono text-[length:var(--t-2xs)] text-[var(--fg3)] [overflow-wrap:anywhere]">
              {project.path}
            </span>
          </span>
        </div>
        {project.kind === "github" && (
          <div className={NARA_STATIC_ROW_CLASS}>
            <GitBranch className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1">
              <span className="block font-medium text-[var(--fg)]">{t("project.rowRepo")}</span>
              <span
                data-testid="project-github-repo"
                className="flex items-center gap-[var(--s1_5u)] font-mono text-[length:var(--t-2xs)] text-[var(--fg3)] [overflow-wrap:anywhere]"
              >
                <span>
                  {project.github.owner}/{project.github.repo}
                </span>
                {project.remoteWarning && (
                  <button
                    type="button"
                    onClick={onOpenIssues}
                    title={t("project.remoteMissingTitle")}
                    aria-label={t("project.remoteMissingAria")}
                    className="inline-flex items-center text-[var(--needs)] hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)]"
                  >
                    <AlertTriangle className="size-3.5" aria-hidden="true" />
                  </button>
                )}
              </span>
            </span>
          </div>
        )}
        <Link
          to="/projects/$projectId/vision"
          params={{ projectId: project.id }}
          className={NARA_ROW_CLASS}
        >
          <Compass className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">{t("project.vision")}</span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
        <Link to="/agents" search={{ project: project.id }} className={NARA_ROW_CLASS}>
          <BookOpen className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
            {t("project.rowInstructions")}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
        <button type="button" onClick={onOpenSettings} className={NARA_ROW_CLASS}>
          <Settings2 className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
            {t("project.rowSettings")}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </button>
      </div>
    </section>
  );
}

function buildScopeKeyValues(
  info: AfScopeHeaderInfo,
  status: AfScopeStatus,
  stateRootMismatch: boolean,
  t: ReturnType<typeof useI18n>["t"],
): KeyValueItem[] {
  const missingText = status === "unchecked" ? t("project.scopeUnchecked") : t("project.unknown");
  const timerText =
    info.timer === null ? missingText : t(info.timer ? "project.timerOn" : "project.timerOff");
  const items: KeyValueItem[] = [
    { key: "grade", label: t("project.scopeGrade"), value: info.grade ?? missingText },
    {
      key: "containment",
      label: t("project.containment"),
      value: info.containment ?? missingText,
    },
    { key: "timer", label: t("project.recoveryTimer"), value: timerText },
  ];
  if (stateRootMismatch) {
    items.push({
      key: "state-root",
      label: t("project.scopeDetailsTitle"),
      value: t("project.scopeStateRootMismatch"),
    });
  }
  return items;
}

function ProjectScopeDetailBlock({
  info,
  status,
  stateRootMismatch,
  needsDiagnostics,
  diagnostics,
  disconnected,
  showCheckButton,
  testId = "project-scope-details",
}: {
  readonly info: AfScopeHeaderInfo;
  readonly status: AfScopeStatus;
  readonly stateRootMismatch: boolean;
  readonly needsDiagnostics: boolean;
  readonly diagnostics: ProjectDiagnosticsState;
  readonly disconnected: boolean;
  readonly showCheckButton: boolean;
  readonly testId?: string;
}) {
  const { t } = useI18n();
  const bestEffort = isBestEffortGrade(info.grade);
  const items = buildScopeKeyValues(info, status, stateRootMismatch, t);

  return (
    <div
      data-testid={testId}
      data-scope-status={status}
      className="space-y-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <div className="flex items-center gap-[var(--s2u)] font-medium text-[var(--fg)]">
          {status === "problem" ? (
            <ShieldAlert className="size-4 shrink-0 text-[var(--needs)]" aria-hidden="true" />
          ) : status === "known_ok" ? (
            <ShieldCheck className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          ) : (
            <Shield className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          )}
          <span className="text-[length:var(--t-body)]">{t("project.scopeDetailsTitle")}</span>
        </div>
        {showCheckButton && needsDiagnostics && diagnostics.check && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={diagnostics.checking}
            pending={diagnostics.checking}
            className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
            onClick={() => void diagnostics.check?.()}
          >
            <RotateCcw aria-hidden="true" />
            {t(diagnostics.failed ? "project.retryScope" : "project.checkScope")}
          </Button>
        )}
      </div>

      {status === "unreadable" && (
        <p role="status" className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {disconnected ? t("project.offlineNotice") : t("project.scopeUnreadable")}
        </p>
      )}
      {status === "unchecked" && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {t("project.scopeUnchecked")}
        </p>
      )}
      {bestEffort && (
        <p className="text-[length:var(--t-2xs)] leading-relaxed text-[var(--needs)]">
          {BEST_EFFORT_NOTICE}
        </p>
      )}

      <KeyValueList items={items} className="text-[length:var(--t-2xs)]" />
    </div>
  );
}

export function ProjectMoreSection({
  project,
  effectiveAfProjId,
  archivedCount,
  scopeHeaderInfo,
  scopeStatus,
  stateRootMismatch,
  needsDiagnostics,
  diagnostics,
  disconnected,
  readOnly,
  onOpenArchived,
  onRequestCancelHold,
}: {
  readonly project: Project;
  readonly effectiveAfProjId: string;
  readonly archivedCount: number;
  readonly scopeHeaderInfo: AfScopeHeaderInfo;
  readonly scopeStatus: AfScopeStatus;
  readonly stateRootMismatch: boolean;
  readonly needsDiagnostics: boolean;
  readonly diagnostics: ProjectDiagnosticsState;
  readonly disconnected: boolean;
  readonly readOnly: boolean;
  readonly onOpenArchived: () => void;
  readonly onRequestCancelHold: () => void;
}) {
  const { t } = useI18n();

  return (
    <section
      id="project-more-section"
      data-testid="project-section-more"
      aria-label={t("project.sectionMore")}
      className="space-y-[var(--s3u)]"
    >
      <ProjectSectionLabel>{t("project.sectionMore")}</ProjectSectionLabel>

      <div className="lst">
        <Link to="/bots" className={NARA_ROW_CLASS}>
          <Bot className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
            {t("project.rowBots")}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
        <Link to="/think" className={NARA_ROW_CLASS}>
          <Lightbulb className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
            {t("project.rowThink")}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
        <Link to="/reports" search={{ project: project.id }} className={NARA_ROW_CLASS}>
          <Coins className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
            {t("project.rowSpend")}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </Link>
        <button type="button" onClick={onOpenArchived} className={NARA_ROW_CLASS}>
          <Archive className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block font-medium text-[var(--fg)]">
              {t("project.rowArchivedChats")}
            </span>
          </span>
          <span className="shrink-0 font-sans text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
            {archivedCount}
          </span>
          <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </button>
      </div>

      <ProjectScopeDetailBlock
        info={scopeHeaderInfo}
        status={scopeStatus}
        stateRootMismatch={stateRootMismatch}
        needsDiagnostics={needsDiagnostics}
        diagnostics={diagnostics}
        disconnected={disconnected}
        showCheckButton={scopeStatus === "unchecked"}
      />

      <div
        data-testid="project-more-hold"
        className="space-y-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)]"
      >
        <div className="space-y-[var(--s1u)]">
          <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
            {t("project.holdSectionTitle")}
          </p>
          <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {disconnected
              ? t("project.offlineNotice")
              : readOnly
                ? t("project.readonlyNotice")
                : t("project.holdSectionDesc")}
          </p>
        </div>
        <AfHoldButton projectId={effectiveAfProjId} onRequestCancel={onRequestCancelHold} />
      </div>
    </section>
  );
}

export function ProjectMoreDialog({
  open,
  onOpenChange,
  project,
  effectiveAfProjId,
  scopeHeaderInfo,
  scopeStatus,
  stateRootMismatch,
  needsDiagnostics,
  diagnostics,
  disconnected,
  readOnly,
  onOpenGithub,
  hideGithubEntry = false,
  onOpenArchived,
  onOpenSettings,
  onRequestCancelHold,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly project: Project;
  readonly effectiveAfProjId: string;
  readonly scopeHeaderInfo: AfScopeHeaderInfo;
  readonly scopeStatus: AfScopeStatus;
  readonly stateRootMismatch: boolean;
  readonly needsDiagnostics: boolean;
  readonly diagnostics: ProjectDiagnosticsState;
  readonly disconnected: boolean;
  readonly readOnly: boolean;
  readonly onOpenGithub: () => void;
  readonly hideGithubEntry?: boolean;
  readonly onOpenArchived: () => void;
  readonly onOpenSettings: () => void;
  readonly onRequestCancelHold: () => void;
}) {
  const { t } = useI18n();
  const projectActions = useProjectActions();
  const openStopAll = useUiStore((s) => s.setStopAllOpen);
  const { socket, runner, estopActive, runningCount } = useWorkspaceBarState();
  const { projectHold, isGlobalOnly, busy, mutationsLocked, applyHold } =
    useAfProjectHold(effectiveAfProjId);
  const [pinBusy, setPinBusy] = useState(false);
  const [autonomyOpen, setAutonomyOpen] = useState(false);

  const handleTogglePin = async () => {
    if (pinBusy || disconnected || readOnly) return;
    setPinBusy(true);
    try {
      await projectActions.setPinned(project, !project.pinned);
    } finally {
      setPinBusy(false);
    }
  };

  const connectionText =
    socket === "closed"
      ? t("ambient.offline")
      : socket === "connecting"
        ? t("ambient.connecting")
        : runningCount > 0
          ? t("ambient.workingCount", { count: runningCount })
          : t("ambient.ready");

  return (
    <>
      <ActionSheetDialog
        open={open}
        onOpenChange={onOpenChange}
        title={t("project.moreTitle", { name: project.name })}
        testId="project-more-sheet"
      >
        <div className="lst">
          <button
            type="button"
            disabled={pinBusy || disconnected || readOnly}
            data-testid="project-more-pin"
            className={cn(NARA_ROW_CLASS, "disabled:opacity-50")}
            onClick={() => void handleTogglePin()}
          >
            {project.pinned ? (
              <PinOff className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            ) : (
              <Pin className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            )}
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {project.pinned ? t("project.unpinTop") : t("project.pinTop")}
            </span>
          </button>
          {project.kind === "github" && !hideGithubEntry && (
            <button
              type="button"
              className={NARA_ROW_CLASS}
              onClick={() => {
                onOpenChange(false);
                onOpenGithub();
              }}
            >
              <GitPullRequest className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
                {t("project.rowIssuesPrs")}
              </span>
              <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
            </button>
          )}
          <button
            type="button"
            className={NARA_ROW_CLASS}
            onClick={() => {
              onOpenChange(false);
              onOpenArchived();
            }}
          >
            <Archive className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {t("project.rowArchivedChats")}
            </span>
            <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
          </button>
          <button
            type="button"
            className={NARA_ROW_CLASS}
            onClick={() => {
              onOpenChange(false);
              onOpenSettings();
            }}
          >
            <Settings2 className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {t("project.rowSettings")}
            </span>
            <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
          </button>
          <button
            type="button"
            className={cn(NARA_ROW_CLASS, "lg:hidden")}
            onClick={() => {
              onOpenChange(false);
              setAutonomyOpen(true);
            }}
          >
            <SlidersHorizontal className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {t(`project.mode.${project.autonomyMode}`)}
            </span>
            <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
          </button>
          <div className={cn(NARA_STATIC_ROW_CLASS, "lg:hidden")}>
            <FolderGit2 className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {project.kind === "github" ? t("project.githubConnected") : t("project.localFolder")}
            </span>
          </div>
        </div>

        <ProjectScopeDetailBlock
          info={scopeHeaderInfo}
          status={scopeStatus}
          stateRootMismatch={stateRootMismatch}
          needsDiagnostics={needsDiagnostics}
          diagnostics={diagnostics}
          disconnected={disconnected}
          showCheckButton
          testId="project-more-scope-details"
        />

        <div className="space-y-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)]">
          <div className="space-y-[var(--s1u)]">
            <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
              {t("project.holdSectionTitle")}
            </p>
            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {disconnected
                ? t("project.offlineNotice")
                : readOnly
                  ? t("project.readonlyNotice")
                  : t("project.holdSectionDesc")}
            </p>
          </div>
          {isGlobalOnly ? (
            <div className="flex items-center gap-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--needs)]">
              <ShieldAlert className="size-3.5 shrink-0" aria-hidden="true" />
              <span>{t("project.holdGlobal")}</span>
            </div>
          ) : (
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              {projectHold ? (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy || mutationsLocked}
                  data-testid="project-more-hold-clear"
                  className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)] text-[var(--needs)]"
                  onClick={() => void applyHold("clear")}
                >
                  <CheckCircle2 className="size-3.5" aria-hidden="true" />
                  {t("project.holdClear")}
                </Button>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy || mutationsLocked}
                  data-testid="project-more-hold-pause"
                  className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
                  onClick={() => void applyHold("pause")}
                >
                  <PauseCircle className="size-3.5" aria-hidden="true" />
                  {t("project.holdPause")}
                </Button>
              )}
              {(!projectHold || projectHold.mode === "pause") && (
                <Button
                  type="button"
                  size="sm"
                  variant="destructive"
                  disabled={busy || mutationsLocked}
                  data-testid="project-more-hold-cancel"
                  className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
                  onClick={() => {
                    onOpenChange(false);
                    onRequestCancelHold();
                  }}
                >
                  <AlertOctagon className="size-3.5" aria-hidden="true" />
                  {t("project.holdStop")}
                </Button>
              )}
            </div>
          )}
        </div>

        <div className="space-y-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)]">
          <section
            data-testid="ambient-connection-menu"
            aria-label={t("ambient.connectionMenu")}
            className="flex flex-wrap items-center justify-between gap-[var(--s2u)] text-[length:var(--t-2xs)]"
          >
            <span className="font-medium text-[var(--fg)]">{connectionText}</span>
            <span className="rounded-[var(--r-pill)] bg-[var(--wash)] px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)] font-medium text-[var(--on-wash)]">
              {runnerStatusText(socket, runner).label}
            </span>
          </section>
          <TodayUsageLink
            enabled={open}
            data-testid="connection-today"
            onSelect={() => onOpenChange(false)}
          />
          <Link
            to="/settings/$section"
            params={{ section: "network" }}
            className={NARA_ROW_CLASS}
            onClick={() => onOpenChange(false)}
          >
            <Monitor className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {t("ambient.deviceSettings")}
            </span>
            <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
          </Link>
          <Link to="/channels" className={NARA_ROW_CLASS} onClick={() => onOpenChange(false)}>
            <Link2 className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 font-medium text-[var(--fg)]">
              {t("ambient.channelSettings")}
            </span>
            <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
          </Link>
          {estopActive ? (
            <div className="flex flex-wrap items-center gap-[var(--s2u)] pt-[var(--s1u)]">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid="ambient-estop-btn"
                className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)] text-[var(--halt-ink)]"
                onClick={() => {
                  onOpenChange(false);
                  openStopAll(true);
                }}
              >
                <Square className="size-3 fill-current" aria-hidden="true" />
                {t("ambient.releaseEstop")}
              </Button>
            </div>
          ) : null}
        </div>
      </ActionSheetDialog>

      <AutonomyDialog project={project} open={autonomyOpen} onOpenChange={setAutonomyOpen} />
    </>
  );
}
