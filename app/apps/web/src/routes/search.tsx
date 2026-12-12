import type { Role, TranscriptSearchHit } from "@codeden/contracts";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import { Loader2, SearchX, TextSearch } from "lucide-react";
import type * as React from "react";
import { useEffect, useRef, useState } from "react";
import { EmptyState, Hotkey } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { SnippetText } from "@/components/search/snippet-text";
import { FilterChip } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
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
import { ago } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useProject, useSession, useSnapshotData } from "@/lib/queries";
import {
  canSearchTranscripts,
  hitKindLabel,
  hitLinkSearch,
  roleBadge,
  type TranscriptSearchFilters,
  useDebouncedValue,
  useTranscriptSearchPages,
} from "@/lib/search";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { PageHeader } from "./page-header";

const PAGE = 50;
const ALL = "all";
const ROLES: { value: Role; labelKey: MessageKey }[] = [
  { value: "agent", labelKey: "search.roleAgents" },
  { value: "pm", labelKey: "search.rolePms" },
  { value: "orchestrator", labelKey: "search.roleOrchestrator" },
];

const SEARCHABLE_LOCATIONS = [
  "Message",
  "Reply",
  "Command",
  "File",
  "Tool",
  "Plan",
  "Approval",
  "Question",
] as const;

function HitBadge({ children }: { children: string }) {
  return (
    <span
      className="badge plain shrink-0"
      style={{ "--tone": "var(--idle)" } as React.CSSProperties}
    >
      {children}
    </span>
  );
}

function HitRow({ hit }: { hit: TranscriptSearchHit }) {
  const session = useSession(hit.sessionId);
  const project = useProject(session?.projectId);
  const { t } = useI18n();
  const locationLabel = hitKindLabel(hit);
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: hit.sessionId }}
      search={hitLinkSearch(hit)}
      data-search-hit=""
      className="lrow block px-4 py-3.5 no-underline focus-visible:bg-[var(--s2,var(--accent))]/65 focus-visible:outline-none"
    >
      <div className="flex min-w-0 items-center gap-2 text-[12.5px]">
        {session && <StatusDot status={session.status} />}
        <span className="min-w-0 truncate font-semibold text-foreground">
          {session ? (session.title ?? session.purpose) : t("search.sessionFallback")}
        </span>
        {project && (
          <span className="min-w-0 truncate font-mono text-3xs text-muted-foreground">
            {project.name}
          </span>
        )}
        <HitBadge>{(session && roleBadge(session.role)) ?? t("search.agentFallback")}</HitBadge>
        {session?.archivedAt && <HitBadge>{t("search.archived")}</HitBadge>}
        <span
          className="ml-auto shrink-0 pl-2 font-mono text-3xs text-muted-foreground tabular-nums"
          title={hit.ts}
        >
          {ago(hit.ts)}
        </span>
      </div>
      <div className="mt-2 flex min-w-0 items-center gap-2.5 text-2xs leading-relaxed">
        <span className="chip shrink-0 font-mono text-3xs uppercase">{locationLabel}</span>
        <SnippetText
          parts={hit.snippet}
          className="line-clamp-2 font-mono text-2xs text-muted-foreground"
        />
      </div>
    </Link>
  );
}

function Results({ q, filters }: { q: string; filters: TranscriptSearchFilters }) {
  const { t } = useI18n();
  const { hits, query, error, paused, searching, hasMore, loadingMore, loadMore } =
    useTranscriptSearchPages(q, { ...filters, limit: PAGE });
  const [locationState, setLocationState] = useState<{ q: string; value: string }>({
    q,
    value: ALL,
  });
  const locationFilter = locationState.q === q ? locationState.value : ALL;
  const setLocationFilter = (value: string) => setLocationState({ q, value });

  if (!q.trim()) {
    return (
      <div className="space-y-4">
        <EmptyState icon={<TextSearch />} title={t("search.emptyTitle")} className="py-16">
          {t("search.emptyBody")}
        </EmptyState>
        <div
          className="flex flex-wrap items-center justify-center gap-1.5"
          data-testid="search-location-chips"
        >
          {SEARCHABLE_LOCATIONS.map((label) => (
            <span key={label} className="chip font-mono text-3xs">
              {label}
            </span>
          ))}
        </div>
      </div>
    );
  }
  if (!canSearchTranscripts(q)) {
    return (
      <EmptyState icon={<TextSearch />} title={t("search.keepTypingTitle")} className="py-16">
        {t("search.keepTypingBody")}
      </EmptyState>
    );
  }
  if (error || paused) {
    return (
      <EmptyState icon={<SearchX />} title={t("search.errorTitle")} className="py-16">
        {error?.message ?? t("search.offline")}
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
  if (hits.length === 0 && !hasMore) {
    const filtered = Boolean(
      filters.projectId || filters.role || filters.includeArchived === false,
    );
    return (
      <EmptyState icon={<SearchX />} title={t("search.noMatchesTitle")} className="py-16">
        {filtered ? t("search.noMatchesFiltered", { query }) : t("search.noMatchesAll", { query })}
      </EmptyState>
    );
  }

  const locationCounts = new Map<string, number>();
  for (const hit of hits) {
    const label = hitKindLabel(hit);
    locationCounts.set(label, (locationCounts.get(label) ?? 0) + 1);
  }
  const activeLocation =
    locationFilter !== ALL && locationCounts.has(locationFilter) ? locationFilter : ALL;
  const visibleHits =
    activeLocation === ALL ? hits : hits.filter((hit) => hitKindLabel(hit) === activeLocation);

  return (
    <div className={searching ? "opacity-70 transition-opacity" : undefined}>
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
      <div data-testid="search-results-list" className="lst">
        {visibleHits.map((hit) => (
          <HitRow key={`${hit.sessionId}:${hit.itemId}`} hit={hit} />
        ))}
      </div>
      {hasMore && (
        <div className="flex justify-center pt-4">
          <Button variant="outline" size="sm" onClick={loadMore} disabled={loadingMore}>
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
  };
}

function Filters({
  filters,
  onChange,
}: {
  filters: TranscriptSearchFilters;
  onChange: (next: TranscriptSearchFilters) => void;
}) {
  const projects = useSnapshotData((s) => s.projects, []);
  const { t } = useI18n();
  return (
    <div className="mb-4 flex flex-wrap items-center gap-2">
      <Select
        value={filters.projectId ?? ALL}
        onValueChange={(v) => onChange({ ...filters, projectId: v === ALL ? undefined : v })}
      >
        <SelectTrigger size="sm" className="w-44" aria-label={t("search.projectAria")}>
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
        value={filters.role ?? ALL}
        onValueChange={(v) => onChange({ ...filters, role: v === ALL ? undefined : (v as Role) })}
      >
        <SelectTrigger size="sm" className="w-36" aria-label={t("search.roleAria")}>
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
      <span className="ml-1 flex items-center gap-2">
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
  const { t } = useI18n();
  const router = useRouter({ warn: false });
  const back = () => {
    if (router?.history?.canGoBack()) router.history.back();
    else void navigate({ to: "/" });
  };
  const input = useRef<HTMLInputElement>(null);
  const moveFocus = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing || event.defaultPrevented) return;
    const target = event.target;
    if (!(target instanceof HTMLElement) || (target !== input.current && !target.hasAttribute("data-search-hit"))) return;
    if (event.key === "Escape") {
      event.preventDefault();
      if (target !== input.current) input.current?.focus();
      else back();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const hits = event.currentTarget.querySelectorAll<HTMLAnchorElement>("[data-search-hit]");
    if (!hits.length) return;
    event.preventDefault();
    const index = Array.prototype.indexOf.call(hits, target);
    if (event.key === "ArrowUp" && index === 0) input.current?.focus();
    else hits[index < 0 && event.key === "ArrowUp" ? hits.length - 1 : index + (event.key === "ArrowUp" ? -1 : 1)]?.focus();
  };
  const [text, setText] = useState(q);
  const textRef = useRef(text);
  textRef.current = text;
  const settled = useDebouncedValue(text, 250);
  const lastSettled = useRef(settled);

  useEffect(() => {
    if (settled === lastSettled.current) return;
    lastSettled.current = settled;
    if (settled.trim() === q) return;
    void navigate({ to: "/search", search: toSearch(settled.trim(), filters), replace: true });
  }, [settled, q, filters, navigate]);

  useEffect(() => {
    if (q !== textRef.current.trim()) setText(q);
  }, [q]);

  return (
    <>
      <PageHeader icon={<TextSearch />} title={t("search.title")} meta={t("search.meta")} onBack={back} />
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin" onKeyDown={moveFocus}>
        <div className="mx-auto w-full max-w-3xl px-4 pt-5 pb-14 sm:px-6 sm:pt-6 sm:pb-14">
          <div className="relative mb-3.5">
            <TextSearch className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              ref={input}
              autoFocus
              type="search"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={t("search.placeholder")}
              aria-label={t("search.title")}
              className="h-11 rounded-[var(--r-md,9px)] border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--muted))] pr-16 pl-10 text-sm"
            />
            <span className="pointer-events-none absolute top-1/2 right-3 -translate-y-1/2">
              <Hotkey keys={formatCombo(shortcut("palette").combo)} />
            </span>
          </div>
          <Filters
            filters={filters}
            onChange={(next) =>
              navigate({ to: "/search", search: toSearch(text.trim(), next), replace: true })
            }
          />
          {text.trim() === q.trim() ? (
            <Results q={q} filters={filters} />
          ) : (
            <Skeleton className="h-16 w-full" />
          )}
        </div>
      </div>
    </>
  );
}
