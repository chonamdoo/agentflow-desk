import {
  isSideChatSession,
  searchTerms,
  type TranscriptSearchHit,
  type TranscriptSearchRole,
} from "@codeden/contracts";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import { ArrowLeft, Filter, Loader2, Pin, Search, SearchX, TextSearch, X } from "lucide-react";
import type * as React from "react";
import { useEffect, useId, useRef, useState } from "react";
import { EmptyState, Hotkey, ProviderMark } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { NaraSheet } from "@/components/nara";
import { OwnerSearchResults } from "@/components/recall/recall-panels";
import { SnippetText } from "@/components/search/snippet-text";
import {
  usePendingToolApprovals,
  withToolApprovals,
} from "@/components/shell/sidebar/sidebar-bots";
import { UnauthorizedScreen } from "@/components/shell/unauthorized";
import { FilterChip } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { ageShort, ago } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";
import { useProject, useSession, useSessionLookups, useSnapshotData } from "@/lib/queries";
import { getRecallCopy } from "@/lib/recall";
import {
  hitKindLabel,
  hitLinkSearch,
  roleBadge,
  sessionMatchesSearchStatus,
  type TranscriptSearchFilters,
  type TranscriptSearchStatusFilter,
  useDebouncedValue,
  useTranscriptSearchPages,
} from "@/lib/search";
import { isSessionPinned } from "@/lib/session-filter";
import { glassDialogStyle, shellMetrics } from "@/lib/shell-metrics";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useSessionReadStore } from "@/stores/session-read";
import { useResolvedTheme } from "@/stores/theme";
import { PageHeader } from "./page-header";

const PAGE = 50;
const ALL = "all";
const ROLES: { value: TranscriptSearchRole; labelKey: MessageKey }[] = [
  { value: "agent", labelKey: "search.roleAgents" },
  { value: "pm", labelKey: "search.rolePms" },
  { value: "orchestrator", labelKey: "search.roleOrchestrator" },
];

const STATUS_OPTIONS: { value: TranscriptSearchStatusFilter; labelKey: MessageKey }[] = [
  { value: "running", labelKey: "nav.filterRunning" },
  { value: "waiting", labelKey: "nav.filterWaiting" },
  { value: "unread", labelKey: "nav.filterUnread" },
];

function useSearchProviderOptions() {
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const labels = new Map(providers.map((p) => [p.id, p.displayName]));
  for (const s of sessions) {
    if (s.provider && !labels.has(s.provider)) labels.set(s.provider, s.provider);
  }
  return Array.from(labels, ([id, label]) => ({ id, label }));
}

function useWaitingSessionIds(): Set<string> {
  const inbox = useSnapshotData((s) => s.inbox, []);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const toolApprovals = usePendingToolApprovals().data ?? [];
  const waitingIds = new Set<string>();
  for (const item of withToolApprovals(inbox, toolApprovals, sessions)) {
    if (item.sessionId && item.status === "open") {
      waitingIds.add(item.sessionId);
    }
  }
  return waitingIds;
}

function localizeSessionTitle(
  session: { title?: string | null; purpose: string; role: string } | undefined,
  fallback: string,
  newChatLabel: string,
): string {
  if (!session) return fallback;
  const raw = session.title?.trim() || session.purpose.trim();
  if (!raw || raw.toLowerCase() === "orchestrator session") return newChatLabel;
  return raw;
}

function HitRow({
  hit,
  terms,
  onOpen,
}: {
  hit: TranscriptSearchHit;
  terms: string[];
  onOpen?: () => void;
}) {
  const session = useSession(hit.sessionId);
  const project = useProject(session?.projectId);
  const viewport = useViewport();
  const { lang, t } = useI18n();
  const displayTitle = localizeSessionTitle(
    session,
    t("search.sessionFallback"),
    t("role.newChat"),
  );
  if (viewport.phone) {
    return (
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: hit.sessionId }}
        search={hitLinkSearch(hit)}
        onClick={(event) => {
          if (
            !event.ctrlKey &&
            !event.metaKey &&
            !event.shiftKey &&
            !event.altKey &&
            event.button === 0
          )
            onOpen?.();
        }}
        className="grid w-full grid-cols-[minmax(0,1fr)_auto_20px] items-center gap-3 border-0 bg-transparent px-4 py-3 no-underline shadow-none hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-none"
      >
        <div className="min-w-0">
          <span className="inline-block max-w-full truncate rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] leading-4 text-[var(--fg3)]">
            {project?.name ?? t("nav.generalChats")}
          </span>
          <div className="mt-1 line-clamp-2 text-[length:var(--t-title)] leading-5 font-medium text-[var(--fg)]">
            {displayTitle}
          </div>
          <div className="mt-0.5 flex min-w-0 items-start gap-1.5 text-[length:var(--t-ui)] leading-snug text-[var(--fg3)]">
            <span
              data-testid={`search-hit-kind-${hit.itemId}`}
              className="mt-0.5 shrink-0 rounded-[var(--r-sm)] bg-[var(--s2)] px-1.5 text-[length:var(--t-2xs)] leading-4 font-medium text-[var(--fg2)]"
            >
              {hitKindLabel(hit, lang)}
            </span>
            <span className="line-clamp-2 min-w-0 flex-1">
              <SnippetText
                text={hit.snippet}
                terms={terms}
                className="text-[length:var(--t-ui)] text-[var(--fg3)]"
              />
            </span>
          </div>
        </div>
        <span className="shrink-0 text-right text-[length:var(--t-2xs)] leading-4 text-[var(--fg3)] tabular-nums">
          {ago(hit.createdAt, lang)}
        </span>
        <span className="grid size-5 shrink-0 place-items-center">
          {session && isSessionPinned(session) ? (
            <Pin
              data-testid={`search-hit-pin-${hit.sessionId}`}
              aria-label={t("nav.pinned")}
              className="size-4 fill-current text-[var(--fg3)]"
            />
          ) : session ? (
            <ProviderMark provider={session.provider} className="size-5" />
          ) : null}
        </span>
      </Link>
    );
  }
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: hit.sessionId }}
      search={hitLinkSearch(hit)}
      onClick={(event) => {
        if (
          !event.ctrlKey &&
          !event.metaKey &&
          !event.shiftKey &&
          !event.altKey &&
          event.button === 0
        )
          onOpen?.();
      }}
      className="flex min-h-12 items-start gap-3 rounded-[var(--r-md)] border-0 bg-transparent px-2 py-2 no-underline shadow-none transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-none"
    >
      <span className="mt-0.5 grid size-5 shrink-0 place-items-center">
        {session ? (
          <ProviderMark provider={session.provider} className="size-5" />
        ) : (
          <StatusDot status="idle" />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-1.5 text-[length:var(--t-body)]">
          <span className="min-w-0 truncate font-medium text-[var(--fg)]">{displayTitle}</span>
          {session && isSessionPinned(session) && (
            <Pin
              data-testid={`search-hit-pin-${hit.sessionId}`}
              aria-label={t("nav.pinned")}
              className="size-3.5 shrink-0 fill-current text-[var(--fg3)]"
            />
          )}
        </div>
        <div className="mt-0.5 line-clamp-1 text-[length:var(--t-ui)] text-[var(--fg3)]">
          <SnippetText
            text={hit.snippet}
            terms={terms}
            className="text-[length:var(--t-ui)] text-[var(--fg3)]"
          />
        </div>
      </div>
      <span
        className="shrink-0 pl-2 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums"
        title={hit.createdAt}
      >
        {ago(hit.createdAt, lang)}
      </span>
    </Link>
  );
}

function RecentConversations({
  filters,
  provider,
  onOpen,
}: {
  filters: TranscriptSearchFilters;
  provider?: string;
  onOpen?: () => void;
}) {
  const { lang, t } = useI18n();
  const projects = useSnapshotData((s) => s.projects, []);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const waitingIds = useWaitingSessionIds();
  const baselineMs = useSessionReadStore((s) => s.baselineMs);
  const seenUpdatedAt = useSessionReadStore((s) => s.seenUpdatedAt);
  const readState = { baselineMs, seenUpdatedAt };
  const projectNames = new Map(projects.map((p) => [p.id, p.name]));
  const activeProvider = provider ?? filters.provider;

  const viewport = useViewport();
  const recent = sessions
    .filter((s) => {
      if (s.role === "orchestrator") {
        const raw = s.title?.trim() || s.purpose.trim();
        if (!raw || raw.toLowerCase() === "orchestrator session") return false;
      }
      if (isSideChatSession(s) || isWorkTaskSession(s)) return false;
      if (filters.includeArchived === false && s.archivedAt) return false;
      if (filters.projectId && s.projectId !== filters.projectId) return false;
      if (filters.role && s.role !== filters.role) return false;
      if (activeProvider && s.provider !== activeProvider) return false;
      if (!sessionMatchesSearchStatus(s, filters.status, waitingIds, readState)) return false;
      return true;
    })
    .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))
    .slice(0, 30);

  if (recent.length === 0) {
    return <EmptyState icon={<SearchX />} title={t("search.noRecent")} className="py-12" />;
  }

  return (
    <div data-testid="search-recent-list" className="flex flex-col gap-0.5">
      <div className="sr-only">{t("search.recentTitle")}</div>
      {recent.map((session) => {
        const projectName = session.projectId ? projectNames.get(session.projectId) : undefined;
        const waiting = session.status === "waiting" || waitingIds.has(session.id);
        const displayTitle = localizeSessionTitle(
          session,
          t("search.sessionFallback"),
          t("role.newChat"),
        );
        if (viewport.phone) {
          return (
            <Link
              key={session.id}
              to="/sessions/$sessionId"
              params={{ sessionId: session.id }}
              data-testid={`search-recent-row-${session.id}`}
              onClick={(event) => {
                if (
                  !event.ctrlKey &&
                  !event.metaKey &&
                  !event.shiftKey &&
                  !event.altKey &&
                  event.button === 0
                )
                  onOpen?.();
              }}
              className="grid w-full grid-cols-[minmax(0,1fr)_auto_20px] items-center gap-3 border-0 bg-transparent px-4 py-3 no-underline shadow-none hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-none"
            >
              <div className="min-w-0">
                <span className="inline-block max-w-full truncate rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] leading-4 text-[var(--fg3)]">
                  {projectName ?? t("nav.generalChats")}
                </span>
                <div className="mt-1 line-clamp-2 text-[length:var(--t-title)] leading-5 font-medium text-[var(--fg)]">
                  {displayTitle}
                </div>
              </div>
              <span
                className={cn(
                  "shrink-0 text-right text-[length:var(--t-2xs)] leading-4 tabular-nums",
                  waiting ? "font-medium text-[var(--needs)]" : "text-[var(--fg3)]",
                )}
              >
                {waiting ? t("nav.filterWaiting") : ageShort(session.updatedAt, lang)}
              </span>
              <span className="grid size-5 shrink-0 place-items-center">
                {isSessionPinned(session) ? (
                  <Pin
                    data-testid={`search-hit-pin-${session.id}`}
                    aria-label={t("nav.pinned")}
                    className="size-4 fill-current text-[var(--fg3)]"
                  />
                ) : (
                  <ProviderMark provider={session.provider} className="size-5" />
                )}
              </span>
            </Link>
          );
        }
        return (
          <Link
            key={session.id}
            to="/sessions/$sessionId"
            params={{ sessionId: session.id }}
            data-testid={`search-recent-row-${session.id}`}
            onClick={(event) => {
              if (
                !event.ctrlKey &&
                !event.metaKey &&
                !event.shiftKey &&
                !event.altKey &&
                event.button === 0
              )
                onOpen?.();
            }}
            className="flex min-h-12 items-center gap-3 rounded-[var(--r-md)] border-0 bg-transparent px-2 py-2 no-underline shadow-none transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-none"
          >
            <span className="grid size-5 shrink-0 place-items-center">
              <ProviderMark provider={session.provider} className="size-5" />
            </span>
            <div className="min-w-0 flex-1">
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="min-w-0 truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                  {displayTitle}
                </span>
                {isSessionPinned(session) && (
                  <Pin
                    data-testid={`search-hit-pin-${session.id}`}
                    aria-label={t("nav.pinned")}
                    className="size-3.5 shrink-0 fill-current text-[var(--fg3)]"
                  />
                )}
              </div>
              <div className="truncate text-[length:var(--t-ui)] text-[var(--fg3)]">
                {projectName ?? t("nav.generalChats")}
              </div>
            </div>
            <span
              className={cn(
                "shrink-0 text-[length:var(--t-2xs)] tabular-nums",
                waiting ? "font-medium text-[var(--needs)]" : "text-[var(--fg4)]",
              )}
            >
              {waiting ? t("nav.filterWaiting") : ageShort(session.updatedAt, lang)}
            </span>
          </Link>
        );
      })}
    </div>
  );
}

function Results({
  q,
  filters,
  provider,
  onOpen,
}: {
  q: string;
  filters: TranscriptSearchFilters;
  provider?: string;
  onOpen?: () => void;
}) {
  const { lang, t } = useI18n();
  const activeProvider = provider ?? filters.provider;
  const activeStatus = filters.status;
  const waitingIds = useWaitingSessionIds();
  const baselineMs = useSessionReadStore((s) => s.baselineMs);
  const seenUpdatedAt = useSessionReadStore((s) => s.seenUpdatedAt);
  const readState = { baselineMs, seenUpdatedAt };
  const {
    hits: pageHits,
    query,
    error,
    offline,
    unauthorized,
    searching,
    hasMore,
    loadingMore,
    loadMore,
  } = useTranscriptSearchPages(q, { ...filters, limit: PAGE });
  const needsLookup = Boolean(activeProvider || activeStatus);
  const records = useSessionLookups(
    needsLookup && pageHits ? pageHits.map((hit) => hit.sessionId) : [],
  );
  const hits = needsLookup
    ? pageHits?.filter((hit) => {
        const rec = records.get(hit.sessionId);
        if (activeProvider && rec?.provider !== activeProvider) return false;
        if (activeStatus && !sessionMatchesSearchStatus(rec, activeStatus, waitingIds, readState)) {
          return false;
        }
        return true;
      })
    : pageHits;
  const unresolvedProvider =
    Boolean(activeProvider) &&
    Boolean(pageHits?.some((hit) => !records.get(hit.sessionId)?.provider));
  const unresolvedStatus =
    Boolean(activeStatus) && Boolean(pageHits?.some((hit) => !records.get(hit.sessionId)));
  const unresolved = unresolvedProvider || unresolvedStatus;
  const scopeKey = `${activeProvider ?? ""}\0${activeStatus ?? ""}\0${q}\0${filters.projectId ?? ""}\0${filters.role ?? ""}\0${filters.includeArchived === false ? "0" : "1"}`;
  const [locationState, setLocationState] = useState<{ scopeKey: string; value: string }>({
    scopeKey,
    value: ALL,
  });
  const locationFilter = locationState.scopeKey === scopeKey ? locationState.value : ALL;
  const setLocationFilter = (value: string) => setLocationState({ scopeKey, value });

  if (!q.trim()) {
    return <RecentConversations filters={filters} provider={provider} onOpen={onOpen} />;
  }
  if (unauthorized) return <UnauthorizedScreen />;
  if (offline) {
    return (
      <EmptyState
        icon={<SearchX />}
        title={t("ambient.offline")}
        className="py-[calc(var(--s7u)+var(--s7u))]"
      />
    );
  }
  if (error) {
    return (
      <EmptyState icon={<SearchX />} title={t("search.errorTitle")} className="py-16">
        {error.message}
      </EmptyState>
    );
  }
  if (!hits) {
    return (
      <div className="space-y-4 px-3 pt-2">
        {[0, 1, 2].map((i) => (
          <div key={i} className="space-y-2">
            <Skeleton className="h-4 w-1/2" />
            <Skeleton className="h-3 w-5/6" />
          </div>
        ))}
      </div>
    );
  }
  if (hits.length === 0 && !hasMore && !unresolved) {
    const filtered = Boolean(
      activeProvider ||
        activeStatus ||
        filters.projectId ||
        filters.role ||
        filters.includeArchived === false,
    );
    return (
      <EmptyState icon={<SearchX />} title={t("search.noMatchesTitle")} className="py-16">
        {filtered ? t("search.noMatchesFiltered", { query }) : t("search.noMatchesAll", { query })}
      </EmptyState>
    );
  }

  const locationCounts = new Map<string, number>();
  for (const hit of hits) {
    const label = hitKindLabel(hit, lang);
    locationCounts.set(label, (locationCounts.get(label) ?? 0) + 1);
  }
  const activeLocation =
    locationFilter !== ALL && locationCounts.has(locationFilter) ? locationFilter : ALL;
  const terms = searchTerms(query);
  const visibleHits =
    activeLocation === ALL
      ? hits
      : hits.filter((hit) => hitKindLabel(hit, lang) === activeLocation);

  return (
    <div className={searching ? "opacity-70 transition-opacity" : undefined}>
      {Boolean(activeProvider || activeStatus) && hasMore && (
        <p role="status" className="text-xs text-fg3">
          {t("search.loadedOnly")}
        </p>
      )}
      {unresolved && (
        <p role="status" className="text-xs text-fg3">
          {unresolvedProvider ? t("search.unknownProvider") : t("search.unknownSession")}
        </p>
      )}
      {locationCounts.size > 0 && (
        <div
          className="mb-3 flex flex-wrap items-center gap-1.5"
          data-testid="search-location-chips"
        >
          <FilterChip pressed={activeLocation === ALL} onClick={() => setLocationFilter(ALL)}>
            {t("search.allLocations", { count: hits.length })}
          </FilterChip>
          {[...locationCounts.entries()].map(([label, count]) => (
            <FilterChip
              key={label}
              pressed={activeLocation === label}
              onClick={() => setLocationFilter(label)}
            >
              {label} · {count}
            </FilterChip>
          ))}
        </div>
      )}
      <div data-testid="search-results-list" className="flex flex-col gap-0.5">
        {visibleHits.map((hit) => (
          <HitRow key={`${hit.sessionId}:${hit.itemId}`} hit={hit} terms={terms} onOpen={onOpen} />
        ))}
      </div>
      {hasMore && (
        <div className="flex justify-center pt-4">
          <Button
            variant="outline"
            size="sm"
            onClick={loadMore}
            disabled={loadingMore || searching}
          >
            {loadingMore && <Loader2 className="animate-spin" />}
            {hits.length === 0 ? t("search.olderTranscripts") : t("search.loadMore")}
          </Button>
        </div>
      )}
    </div>
  );
}

function toSearch(q: string, f: TranscriptSearchFilters) {
  return {
    q: q || undefined,
    project: f.projectId,
    role: f.role,
    archived: f.includeArchived === false ? (false as const) : undefined,
    speaker: f.speaker,
    status: f.status,
    provider: f.provider,
  };
}

function Filters({
  filters,
  onChange,
  stacked = false,
}: {
  filters: TranscriptSearchFilters;
  onChange: (next: TranscriptSearchFilters) => void;
  stacked?: boolean;
}) {
  const projects = useSnapshotData((s) => s.projects, []);
  const providerOptions = useSearchProviderOptions();
  const { lang, t } = useI18n();
  const recallCopy = getRecallCopy(lang);
  const ownerOnly = filters.speaker === "owner";
  return (
    <div
      className={cn(
        stacked
          ? "flex flex-col items-stretch gap-3 pb-2"
          : "mb-4 flex flex-wrap items-center gap-2",
      )}
    >
      <FilterChip
        pressed={ownerOnly}
        title={recallCopy.ownerOnlyHint}
        data-testid="recall-owner-toggle"
        className={
          stacked
            ? cn(
                "min-h-11 w-full justify-start rounded-[var(--r-md)] border-0 px-3 shadow-none",
                ownerOnly
                  ? "bg-[var(--sel)] text-[var(--fg)]"
                  : "bg-transparent text-[var(--fg2)] hover:bg-[var(--hov)]",
              )
            : undefined
        }
        onClick={() =>
          onChange({ ...filters, speaker: ownerOnly ? undefined : "owner", role: undefined })
        }
      >
        {recallCopy.ownerOnly}
      </FilterChip>
      <Select
        value={filters.status ?? ALL}
        onValueChange={(v) =>
          onChange({
            ...filters,
            status: v === ALL ? undefined : (v as TranscriptSearchStatusFilter),
          })
        }
      >
        <SelectTrigger
          size="sm"
          data-testid="search-filter-status"
          className={
            stacked
              ? cn(
                  "min-h-11 w-full rounded-[var(--r-md)] border-0 px-3 shadow-none hover:bg-[var(--hov)]",
                  filters.status
                    ? "bg-[var(--sel)] text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg2)]",
                )
              : "w-36"
          }
          aria-label={t("search.statusAria")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={ALL}>{t("search.allStatuses")}</SelectItem>
          {STATUS_OPTIONS.map((opt) => (
            <SelectItem key={opt.value} value={opt.value}>
              {t(opt.labelKey)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Select
        value={filters.provider ?? ALL}
        onValueChange={(v) => onChange({ ...filters, provider: v === ALL ? undefined : v })}
      >
        <SelectTrigger
          size="sm"
          data-testid="search-filter-provider"
          className={
            stacked
              ? cn(
                  "min-h-11 w-full rounded-[var(--r-md)] border-0 px-3 shadow-none hover:bg-[var(--hov)]",
                  filters.provider
                    ? "bg-[var(--sel)] text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg2)]",
                )
              : "w-40"
          }
          aria-label={t("search.provider")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={ALL}>{t("search.allProviders")}</SelectItem>
          {providerOptions.map((opt) => (
            <SelectItem key={opt.id} value={opt.id}>
              {opt.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Select
        value={filters.projectId ?? ALL}
        onValueChange={(v) => onChange({ ...filters, projectId: v === ALL ? undefined : v })}
      >
        <SelectTrigger
          size="sm"
          className={
            stacked
              ? cn(
                  "min-h-11 w-full rounded-[var(--r-md)] border-0 px-3 shadow-none hover:bg-[var(--hov)]",
                  filters.projectId
                    ? "bg-[var(--sel)] text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg2)]",
                )
              : "w-44"
          }
          aria-label={t("search.projectAria")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={ALL}>{t("search.allProjects")}</SelectItem>
          {projects.map((p) => (
            <SelectItem key={p.id} value={p.id}>
              {p.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Select
        disabled={ownerOnly}
        value={filters.role ?? ALL}
        onValueChange={(v) =>
          onChange({ ...filters, role: v === ALL ? undefined : (v as TranscriptSearchRole) })
        }
      >
        <SelectTrigger
          size="sm"
          className={
            stacked
              ? cn(
                  "min-h-11 w-full rounded-[var(--r-md)] border-0 px-3 shadow-none hover:bg-[var(--hov)]",
                  filters.role
                    ? "bg-[var(--sel)] text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg2)]",
                )
              : "w-36"
          }
          aria-label={t("search.roleAria")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={ALL}>{t("search.allRoles")}</SelectItem>
          {ROLES.map((r) => (
            <SelectItem key={r.value} value={r.value}>
              {t(r.labelKey)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <span
        className={cn(
          "flex min-h-9 items-center gap-2",
          stacked && "min-h-11 rounded-[var(--r-md)] px-3",
          !stacked && "ml-1",
        )}
      >
        <Switch
          id="search-archived"
          checked={filters.includeArchived !== false}
          onCheckedChange={(includeArchived) => onChange({ ...filters, includeArchived })}
        />
        <label htmlFor="search-archived" className="text-xs text-muted-foreground">
          {t("search.archivedSessions")}
        </label>
      </span>
    </div>
  );
}

export function SearchPage({ q, filters }: { q: string; filters: TranscriptSearchFilters }) {
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const viewport = useViewport();
  const { t } = useI18n();
  const [text, setText] = useState(q);
  const [filterOpen, setFilterOpen] = useState(false);
  const textRef = useRef(text);
  textRef.current = text;
  const settled = useDebouncedValue(text, 250);
  const lastSettled = useRef(settled);
  const hasActiveFilter = Boolean(
    filters.projectId ||
      filters.role ||
      filters.status ||
      filters.provider ||
      filters.speaker === "owner" ||
      filters.includeArchived === false,
  );

  useEffect(() => {
    if (settled === lastSettled.current) return;
    lastSettled.current = settled;
    if (settled.trim() === q) return;
    void navigate({ to: "/search", search: toSearch(settled.trim(), filters), replace: true });
  }, [settled, q, filters, navigate]);

  useEffect(() => {
    if (q !== textRef.current.trim()) setText(q);
  }, [q]);

  const handleFilterChange = (next: TranscriptSearchFilters) =>
    navigate({ to: "/search", search: toSearch(q, next), replace: true });

  const handleBack = () => {
    if (router?.history.canGoBack()) {
      router.history.back();
      return;
    }
    void navigate({ to: "/" });
  };

  const waitingIds = useWaitingSessionIds();
  const resultsContent =
    q === text.trim() &&
    (filters.speaker === "owner" && q.trim() ? (
      <OwnerSearchResults
        q={q}
        filters={{ projectId: filters.projectId, includeArchived: filters.includeArchived }}
        terms={searchTerms(q)}
        provider={filters.provider}
        status={filters.status}
        waitingIds={waitingIds}
      />
    ) : (
      <Results q={q} filters={filters} />
    ));

  if (viewport.phone) {
    return (
      <>
        <header
          data-testid="mobile-search-bar"
          data-mobile-topbar="true"
          className="flex h-12 shrink-0 items-center gap-1 bg-[var(--bg)] px-2"
        >
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-11 shrink-0 text-fg2"
            aria-label={t("search.back")}
            data-testid="mobile-search-back"
            onClick={handleBack}
          >
            <ArrowLeft className="size-5" aria-hidden="true" />
          </Button>
          <div className="relative min-w-0 flex-1">
            <Search
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-[var(--fg3)]"
              aria-hidden="true"
            />
            <Input
              autoFocus
              type="search"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={t("search.mobilePlaceholder")}
              aria-label={t("search.title")}
              className="h-11 min-h-[var(--sz-control-lg)] rounded-[var(--r-pill)] border-0 bg-[var(--s1)] pr-3 pl-[calc(var(--s7u)+var(--s1u))] text-sm shadow-none placeholder:text-[var(--fg3)] focus-visible:border-0 focus-visible:bg-[var(--s2)] focus-visible:ring-0"
            />
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="relative size-11 shrink-0 text-fg2"
            aria-label={t("search.filters")}
            data-testid="mobile-search-filter-btn"
            onClick={() => setFilterOpen(true)}
          >
            <Filter className="size-5" aria-hidden="true" />
            {hasActiveFilter ? (
              <span
                data-testid="mobile-search-filter-dot"
                className="absolute top-2 right-2 size-1.5 rounded-full bg-[var(--fg)]"
                aria-hidden="true"
              />
            ) : null}
          </Button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-[calc(var(--s7u)+var(--s2u))] scroll-thin">
          <div className="px-0 pt-2 pb-[calc(var(--s7u)+var(--s2u))]">{resultsContent}</div>
        </div>
        <NaraSheet
          open={filterOpen}
          title={t("search.filters")}
          closeLabel={t("search.close")}
          onClose={() => setFilterOpen(false)}
        >
          <div data-testid="mobile-search-filter-sheet" className="pt-1 pb-4">
            <Filters filters={filters} onChange={handleFilterChange} stacked />
          </div>
        </NaraSheet>
      </>
    );
  }

  return (
    <>
      <header
        data-mobile-topbar="true"
        className={cn(
          "flex h-[52px] shrink-0 items-center gap-1 bg-[var(--bg)]",
          viewport.drawerNav ? "px-2" : "pr-3 pl-6",
        )}
      >
        {viewport.drawerNav && (
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-11 shrink-0 text-fg2"
            aria-label={t("search.back")}
            data-testid="mobile-search-back"
            onClick={handleBack}
          >
            <ArrowLeft className="size-5" aria-hidden="true" />
          </Button>
        )}
        <h1 className="min-w-0 flex-1 truncate pl-1 text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
          {t("search.title")}
        </h1>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-[calc(var(--s8u)+var(--s2u))] scroll-thin">
        <div className="mx-auto w-full max-w-[680px] px-6 pt-3 pb-[calc(var(--s8u)+var(--s2u))]">
          <div className="relative mb-4">
            <TextSearch className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-[var(--fg3)]" />
            <Input
              autoFocus
              type="search"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={t("search.placeholder")}
              aria-label={t("search.title")}
              className="h-10 rounded-[var(--r-md)] border-0 bg-[var(--well)] pr-3 pl-[calc(var(--s7u)+var(--s1u))] text-sm shadow-none focus-visible:border-0 focus-visible:bg-[var(--s2)] focus-visible:ring-0"
            />
          </div>
          <Filters filters={filters} onChange={handleFilterChange} />
          {resultsContent}
        </div>
      </div>
    </>
  );
}

function SearchFilter({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string | undefined;
  options: { id: string; label: string }[];
  onChange: (value: string | undefined) => void;
}) {
  const { t } = useI18n();
  return (
    <div className={fieldClass}>
      {label}
      <Select
        value={value ? `id:${value}` : ALL}
        onValueChange={(v) => onChange(v === ALL ? undefined : v.slice(3))}
      >
        <SelectTrigger
          aria-label={label}
          className="w-full min-w-0 border-line bg-bg ps-[calc(var(--s2_5u)+var(--border-hairline))] py-[calc(var(--s2u)+var(--border-hairline))] text-sm font-[number:var(--search-field-weight)] leading-[1.55] data-[size=default]:h-auto pointer-coarse:min-h-[var(--sz-control-lg)] [&>svg]:size-[var(--search-icon)] [&>svg]:text-fg2"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={ALL}>{t("search.any")}</SelectItem>
          {options.map(({ id, label }) => (
            <SelectItem key={id} value={`id:${id}`}>
              {label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

const fieldClass =
  "grid min-w-0 grid-cols-1 gap-[var(--search-field-gap)] text-[length:var(--search-label)] leading-[1.55] font-semibold";

export function TranscriptSearchDialog({
  onClose,
  trigger,
}: {
  onClose: () => void;
  trigger: React.RefObject<HTMLButtonElement | null>;
}) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const q = useDebouncedValue(text.trim(), 200);
  const inputId = useId();
  const [projectId, setProject] = useState<string>();
  const [provider, setProvider] = useState<string>();
  const projects = useSnapshotData((s) => s.projects, []);
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const labels = new Map(providers.map((p) => [p.id, p.displayName]));
  for (const s of sessions) {
    if (s.provider && !labels.has(s.provider)) labels.set(s.provider, s.provider);
  }
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const ready = text.trim() === q;
  function navigateResults(event: React.KeyboardEvent<HTMLDivElement>) {
    if (
      event.nativeEvent.isComposing ||
      event.defaultPrevented ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey ||
      !ready
    )
      return;
    const links = Array.from(list.current?.querySelectorAll<HTMLAnchorElement>("a[href]") ?? []);
    if (!links.length) return;
    const index = event.target instanceof HTMLAnchorElement ? links.indexOf(event.target) : -1;
    if (index === -1 && event.target !== input.current) return;
    if (event.key === "Enter" && index === -1) {
      event.preventDefault();
      links[0]?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next =
        event.key === "ArrowDown"
          ? (index + 1) % links.length
          : index <= 0
            ? links.length - 1
            : index - 1;
      links[next]?.focus();
    }
  }
  const sizes = shellMetrics.transcriptSearch;
  const theme = useResolvedTheme();
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        className="gap-0 overflow-x-hidden rounded-[var(--r-lg)] border border-line bg-bg p-0 pb-0 ring-0 sm:max-w-[min(var(--search-width),calc(100%-2rem))]"
        style={
          {
            ...glassDialogStyle(theme),
            "--search-width": `${sizes.width}px`,
            "--search-label": `${sizes.label}px`,
            "--search-field-weight": sizes.fieldWeight,
            "--search-icon": `${sizes.iconSize}px`,
            "--search-field-gap": `${sizes.labelGap}px`,
          } as React.CSSProperties
        }
        overlayStyle={{ backgroundColor: shellMetrics.glassDialog.scrim[theme] }}
        showCloseButton={false}
        aria-describedby={undefined}
        onKeyDown={navigateResults}
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          input.current?.focus();
        }}
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          trigger.current?.focus();
        }}
      >
        <DialogHeader className="flex-row items-center justify-between border-b border-line bg-s1 px-[var(--s5u)] py-[var(--s3_5u)]">
          <DialogTitle className="text-base font-bold">{t("search.dialogTitle")}</DialogTitle>
          <DialogClose asChild>
            <Button
              variant="ghost"
              size="icon"
              className="h-9 w-[var(--sz-control-lg)] pointer-coarse:h-[var(--sz-control-lg)]"
              aria-label={t("search.close")}
            >
              <X className="size-[var(--search-icon)]" strokeWidth={sizes.iconStroke} />
            </Button>
          </DialogClose>
        </DialogHeader>
        <div
          className="grid min-w-0 grid-cols-1 gap-[var(--s3_5u)]"
          style={{ padding: `${sizes.verticalInset}px ${sizes.horizontalInset}px` }}
        >
          <label htmlFor={inputId} className={fieldClass}>
            {t("search.dialogLabel")}
            <Input
              ref={input}
              id={inputId}
              type="search"
              maxLength={200}
              className="h-10 border-line bg-bg px-[calc(var(--s2_5u)+var(--border-hairline))] font-[number:var(--search-field-weight)] leading-[1.55] focus-visible:border-line focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-action focus-visible:outline-offset-1 focus-visible:ring-0 md:text-sm pointer-coarse:h-[var(--sz-control-lg)]"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={t("search.dialogPlaceholder")}
            />
          </label>
          <div className="grid min-w-0 grid-cols-2 gap-[calc(var(--s3u)+var(--border-hairline))]">
            <SearchFilter
              label={t("search.projectAria")}
              value={projectId}
              options={projects.map((p) => ({ id: p.id, label: p.name }))}
              onChange={setProject}
            />
            <SearchFilter
              label={t("search.provider")}
              value={provider}
              options={Array.from(labels, ([id, label]) => ({ id, label }))}
              onChange={setProvider}
            />
          </div>
          <div
            ref={list}
            className="min-w-0 overflow-y-auto"
            style={{ maxHeight: `${sizes.resultsViewportPercent}dvh` }}
          >
            {ready ? (
              <Results q={q} filters={{ projectId }} provider={provider} onOpen={onClose} />
            ) : (
              <Skeleton className="h-12 w-full" />
            )}
          </div>
          <small className="mt-[var(--s1u)] text-xs leading-[1.6] text-fg3">
            {t("search.dialogKeys")}
          </small>
        </div>
      </DialogContent>
    </Dialog>
  );
}
