import type { Project } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  FolderGit2,
  MessageSquarePlus,
  MoreHorizontal,
  RotateCcw,
  Search,
  Settings2,
  ShieldCheck,
} from "lucide-react";
import { useLayoutEffect } from "react";
import {
  AfScopeHeaderBadge,
  type AfScopeHeaderInfo,
  type AfScopeStatus,
} from "@/components/af/af-scope-badge";
import { AutonomyModeButton } from "@/components/factory/autonomy-dialog";
import { OpenFactoryViewButton } from "@/components/factory/factory-actions";
import {
  useRegisterUnifiedThreadHeader,
  useWorkspaceBarState,
} from "@/components/shell/ambient-bar";
import { MobileBackButton } from "@/components/shell/mobile-nav";
import { ProjectTitleMenu } from "@/components/shell/project-title-menu";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { useUiStore } from "@/stores/ui";

export interface ProjectDiagnosticsState {
  readonly check: (() => Promise<unknown>) | null;
  readonly checking: boolean;
  readonly failed: boolean;
}

export function ProjectShellFallbackHeader({
  loading = false,
  title,
}: {
  readonly loading?: boolean;
  readonly title?: string;
}) {
  return (
    <header
      data-slot="page-header"
      data-project-header="true"
      data-mobile-topbar="true"
      className="flex min-h-[calc(var(--sz-control-lg)+var(--s2u))] shrink-0 items-center gap-[var(--s2u)] border-b border-[var(--line)] bg-[var(--paper)] px-[var(--s3u)] py-[var(--s1_5u)] md:px-[var(--s6u)]"
    >
      <MobileBackButton className="ml-0" fallbackTo="/projects" />
      {loading ? (
        <Skeleton className="h-[var(--s5u)] w-[min(12rem,55%)] rounded-[var(--r-sm)]" />
      ) : (
        <h1 className="min-w-0 flex-1 truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
          {title}
        </h1>
      )}
    </header>
  );
}

export function ProjectHeader({
  project,
  isPhone,
  isSettingsView,
  factory,
  scopeHeaderInfo,
  scopeStatus,
  needsDiagnostics,
  diagnostics,
  stateRootMismatch,
  onOpenWork,
  onToggleSettings,
  onOpenMore,
  onOpenScopeDetails,
}: {
  readonly project: Project;
  readonly isPhone: boolean;
  readonly isSettingsView: boolean;
  readonly factory: boolean;
  readonly scopeHeaderInfo: AfScopeHeaderInfo;
  readonly scopeStatus: AfScopeStatus;
  readonly needsDiagnostics: boolean;
  readonly diagnostics: ProjectDiagnosticsState;
  readonly stateRootMismatch: boolean;
  readonly onOpenWork: () => void;
  readonly onToggleSettings: () => void;
  readonly onOpenMore: () => void;
  readonly onOpenScopeDetails: () => void;
}) {
  const { t } = useI18n();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const registerUnifiedHeader = useRegisterUnifiedThreadHeader();
  useLayoutEffect(() => {
    if (!registerUnifiedHeader) return;
    registerUnifiedHeader(1);
    return () => registerUnifiedHeader(-1);
  }, [registerUnifiedHeader]);
  const { estopActive, confirmCount, afHold } = useWorkspaceBarState();
  const showScopeStrip = scopeStatus !== "unchecked";

  return (
    <>
      <header
        data-slot="page-header"
        data-project-header="true"
        data-mobile-topbar="true"
        data-testid={isPhone ? undefined : "ambient-bar"}
        data-estop={estopActive ? "active" : "idle"}
        className={cn(
          "flex min-h-[calc(var(--sz-control-lg)+var(--s2u))] shrink-0 items-center gap-[var(--s1_5u)] border-b px-[var(--s2u)] py-[var(--s1_5u)] md:gap-[var(--s2u)] md:px-[var(--s6u)]",
          estopActive
            ? "border-[var(--halt-line)] bg-[var(--halt-bg)]"
            : "border-[var(--line)] bg-[var(--paper)]",
        )}
      >
        <MobileBackButton className="ml-0" fallbackTo="/projects" />
        <div className="flex min-w-0 flex-1 items-center gap-[var(--s2u)] overflow-hidden">
          <ProjectTile
            project={project}
            className="hidden size-5 text-[length:var(--t-2xs)] lg:inline-flex"
          />
          <h1 className="min-w-0 max-w-full flex-1 lg:flex-initial">
            <ProjectTitleMenu project={project} className="min-w-0 max-w-full shrink" />
          </h1>
          <span className="hidden shrink-0 items-center gap-[var(--s1_5u)] text-[length:var(--t-2xs)] text-[var(--fg4)] lg:inline-flex">
            {project.kind === "github" ? (
              <span>{t("project.githubConnected")}</span>
            ) : (
              <span className="inline-flex items-center gap-[var(--s1u)]">
                <FolderGit2 className="size-3.5" aria-hidden="true" />
                {t("project.localFolder")}
              </span>
            )}
          </span>
          {project.kind === "github" && project.remoteWarning && (
            <button
              type="button"
              onClick={onOpenWork}
              title={t("project.remoteMissingTitle")}
              aria-label={t("project.remoteMissingAria")}
              className="inline-flex shrink-0 items-center justify-center rounded-[var(--r-sm)] p-[var(--s1u)] text-[var(--needs)] hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)]"
            >
              <AlertTriangle className="size-3.5" aria-hidden="true" />
            </button>
          )}
          {estopActive && (
            <span
              role="status"
              data-testid="ambient-estop-latched"
              aria-label={t("ambient.estopLatched")}
              title={t("ambient.estopLatched")}
              className="inline-flex shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--halt-line)] bg-[var(--halt-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--halt-ink)] max-md:px-[var(--s1_5u)] max-md:py-[var(--s1u)]"
            >
              <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
              <span className="max-md:sr-only">{t("ambient.estopLatched")}</span>
            </span>
          )}
          {confirmCount > 0 && (
            <Link
              to="/inbox"
              data-testid="ambient-needs-you"
              className="ds-press hidden shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--warn)] tabular-nums sm:inline-flex"
            >
              <ShieldCheck className="size-3 shrink-0" aria-hidden="true" />
              <span>{t("ambient.needsYou", { count: confirmCount })}</span>
            </Link>
          )}
          {afHold && (
            <span
              data-testid="ambient-hold-chip"
              className="hidden shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--warn)] lg:inline-flex"
            >
              {t("ambient.hold", { mode: afHold.mode })}
            </span>
          )}
        </div>

        <div className="ml-auto flex shrink-0 items-center gap-[var(--s1_5u)] sm:gap-[var(--s2u)]">
          <div className="hidden lg:inline-flex">
            <AutonomyModeButton project={project} />
          </div>
          {factory && (
            <div className="hidden lg:inline-flex">
              <OpenFactoryViewButton projectId={project.id} />
            </div>
          )}
          <Button
            type="button"
            size="icon"
            variant="ghost"
            data-testid="ambient-palette-trigger"
            aria-label={t("nav.search")}
            title={t("nav.search")}
            className="size-[var(--sz-control-md)] max-md:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
            onClick={(event) => openPalette(true, event.currentTarget)}
          >
            <Search aria-hidden="true" />
          </Button>
          <Button
            size="sm"
            variant={isSettingsView ? "secondary" : "ghost"}
            data-testid="project-settings-btn"
            aria-label={t("project.settingsBtn")}
            className="max-sm:hidden max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)] px-[var(--s2_5u)]"
            onClick={onToggleSettings}
          >
            <Settings2 aria-hidden="true" />
            <span className="hidden lg:inline">{t("project.settingsBtn")}</span>
          </Button>
          <Button
            size="sm"
            className="max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)] bg-[var(--action)] px-[var(--s2_5u)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] sm:px-[var(--s3u)]"
            asChild
          >
            <Link
              to="/projects/$projectId/new"
              params={{ projectId: project.id }}
              aria-label={t("project.newSession")}
            >
              <MessageSquarePlus aria-hidden="true" />
              <span className="hidden sm:inline">{t("project.newSession")}</span>
            </Link>
          </Button>
          <Button
            type="button"
            size="icon"
            variant="ghost"
            data-testid="project-more-btn"
            data-opens-stop-all={estopActive ? "" : undefined}
            aria-label={t("project.more")}
            className="size-[var(--sz-control-md)] max-md:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
            onClick={onOpenMore}
          >
            <MoreHorizontal aria-hidden="true" />
          </Button>
        </div>
      </header>

      {showScopeStrip && (
        <div
          data-testid="project-scope-strip"
          data-scope-status={scopeStatus}
          className={cn(
            "flex shrink-0 flex-wrap items-center justify-between gap-[var(--s2u)] border-b border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)] md:px-[var(--s6u)]",
            scopeStatus === "problem"
              ? "bg-[color-mix(in_oklch,var(--needs)_8%,var(--paper))]"
              : "bg-[var(--paper)]",
          )}
        >
          <AfScopeHeaderBadge
            info={scopeHeaderInfo}
            status={scopeStatus}
            stateRootMismatch={stateRootMismatch}
          />
          <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
            {needsDiagnostics && diagnostics.check && (
              <Button
                size="sm"
                variant="ghost"
                disabled={diagnostics.checking}
                pending={diagnostics.checking}
                className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s2_5u)]"
                onClick={() => void diagnostics.check?.()}
              >
                <RotateCcw aria-hidden="true" />
                {t(diagnostics.failed ? "project.retryScope" : "project.checkScope")}
              </Button>
            )}
            <Button
              type="button"
              size="sm"
              variant="link"
              data-testid="project-scope-more-link"
              className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s2_5u)] text-[length:var(--t-2xs)] text-[var(--fg2)]"
              onClick={onOpenScopeDetails}
            >
              {t("project.scopeOpenDetails")}
            </Button>
          </div>
        </div>
      )}
    </>
  );
}
