import {
  type OwnerItemSource,
  type OwnerTranscriptSearchHit,
  quoteRefOf,
  type RecallMemory,
  type RecallSkippedMemory,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Loader2, SearchX } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { SnippetText } from "@/components/search/snippet-text";
import { SettingsSection } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession, useSessionLookups } from "@/lib/queries";
import {
  getRecallCopy,
  type OwnerSearchFilters,
  QUOTE_CAPABILITY,
  type QuoteCheck,
  type RecallBlockReason,
  type RecallCopy,
  recallErrorReason,
  sameMemoryRevision,
  useOwnerSearchPages,
  useOwnerSource,
  useRecallGate,
  useRecallMemories,
} from "@/lib/recall";
import { sessionMatchesSearchStatus, type TranscriptSearchStatusFilter } from "@/lib/search";
import { useNewSessionStore } from "@/stores/new-session";
import { useSessionReadStore } from "@/stores/session-read";

function useCopy(): RecallCopy {
  const { lang } = useI18n();
  return getRecallCopy(lang);
}

function Reason({
  reason,
  testId,
  copy,
}: {
  reason: RecallBlockReason;
  testId: string;
  copy: RecallCopy;
}) {
  return (
    <p
      role="status"
      data-testid={testId}
      data-reason={reason}
      className="text-xs text-[var(--needs)]"
    >
      {copy.reasons[reason]}
    </p>
  );
}

function When({ at }: { at: string }) {
  const { lang } = useI18n();
  const date = new Date(at);
  const label = Number.isNaN(date.getTime()) ? at : date.toLocaleString();
  return (
    <time
      dateTime={at}
      title={at}
      className="font-mono text-3xs text-muted-foreground tabular-nums"
    >
      {label} · {ago(at, lang)}
    </time>
  );
}

function SourceText({ text, testId }: { text: string; testId: string }) {
  return (
    <pre
      data-testid={testId}
      className="max-h-64 overflow-y-auto whitespace-pre-wrap break-words rounded-[var(--r-sm,6px)] bg-[var(--sunk,var(--muted))] px-3 py-2 text-left font-sans text-xs text-[var(--fg)]"
    >
      {text}
    </pre>
  );
}

function RememberAction({ source, copy }: { source: OwnerItemSource; copy: RecallCopy }) {
  const client = useClient();
  const memoryGate = useRecallGate("sessions.approved_recall");
  const queryClient = useQueryClient();
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<RecallBlockReason | null>(null);
  const approve = async () => {
    if (!memoryGate.ok || !client.recall) return;
    setBusy(true);
    setFailure(null);
    try {
      const result = await client.recall.approveMemory({
        ...quoteRefOf(source),
        targetKind: "new_session",
      });
      toast(result.duplicate ? copy.rememberedDuplicate : copy.remembered);
      setConfirming(false);
      void queryClient.invalidateQueries({ queryKey: ["recall", "memories"] });
    } catch (error) {
      setFailure(recallErrorReason(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-1.5">
      <Button
        variant="outline"
        size="sm"
        disabled={!memoryGate.ok || busy}
        onClick={() => setConfirming(true)}
      >
        {copy.remember}
      </Button>
      {!memoryGate.ok && (
        <Reason reason={memoryGate.reason} testId="recall-remember-reason" copy={copy} />
      )}
      {confirming && memoryGate.ok && (
        <div
          role="dialog"
          aria-label={copy.rememberConfirmTitle}
          data-testid="recall-remember-confirm"
          className="flex flex-col gap-2 rounded-[var(--r-md,9px)] border border-[var(--line-2,var(--border))] p-3"
        >
          <p className="text-sm font-semibold">{copy.rememberConfirmTitle}</p>
          <SourceText text={source.text} testId="recall-remember-exact" />
          <p className="text-xs text-muted-foreground">{copy.rememberConfirmBody}</p>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" disabled={busy} onClick={() => void approve()}>
              {busy && <Loader2 className="animate-spin" />}
              {copy.rememberConfirm}
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => setConfirming(false)}>
              {copy.cancel}
            </Button>
          </div>
        </div>
      )}
      {failure && <Reason reason={failure} testId="recall-remember-failure" copy={copy} />}
    </div>
  );
}

function OwnerSourcePanel({ hit, copy }: { hit: OwnerTranscriptSearchHit; copy: RecallCopy }) {
  const navigate = useNavigate();
  const { quoteGate, source } = useOwnerSource(hit.sessionId, hit.itemId);
  if (!quoteGate.ok)
    return <Reason reason={quoteGate.reason} testId="recall-source-reason" copy={copy} />;
  if (source.isError) {
    return (
      <Reason reason={recallErrorReason(source.error)} testId="recall-source-reason" copy={copy} />
    );
  }
  if (!source.data) {
    return (
      <p className="flex items-center gap-2 text-xs text-muted-foreground">
        <Loader2 className="size-3 animate-spin" />
        {copy.sourceLoading}
      </p>
    );
  }
  const data = source.data;
  const projectId = data.projectId;
  return (
    <div className="flex flex-col gap-2" data-testid="recall-source">
      <div className="flex flex-wrap items-center gap-2 text-3xs text-muted-foreground">
        <span className="chip font-mono">{copy.author}</span>
        <When at={data.createdAt} />
        <span className="chip font-mono">{copy.revision(data.contentRevision)}</span>
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: data.sessionId }}
          search={{ item: data.itemId }}
          className="underline"
        >
          {data.sessionId}
        </Link>
      </div>
      <SourceText text={data.text} testId="recall-source-text" />
      <div className="flex flex-wrap items-start gap-2">
        <div className="flex flex-col gap-1">
          <Button
            size="sm"
            disabled={projectId === null}
            title={copy.quoteOnceHint}
            onClick={() => {
              if (projectId === null) return;
              useNewSessionStore.getState().addQuoteRef(projectId, quoteRefOf(data));
              void navigate({ to: "/projects/$projectId/new", params: { projectId } });
            }}
          >
            {copy.quoteOnce}
          </Button>
          <span className="max-w-[32ch] text-3xs text-muted-foreground">{copy.quoteOnceHint}</span>
          {projectId === null && (
            <Reason reason="cross_scope_recall_forbidden" testId="recall-quote-scope" copy={copy} />
          )}
        </div>
        <RememberAction source={data} copy={copy} />
      </div>
    </div>
  );
}

function OwnerHitRow({
  hit,
  terms,
  copy,
}: {
  hit: OwnerTranscriptSearchHit;
  terms: string[];
  copy: RecallCopy;
}) {
  const session = useSession(hit.sessionId);
  const project = useProject(hit.projectId ?? session?.projectId);
  const [open, setOpen] = useState(false);
  return (
    <div className="lrow block px-4 py-3.5" data-testid={`recall-owner-hit-${hit.itemId}`}>
      <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs">
        {session && <StatusDot status={session.status} />}
        <span className="min-w-0 truncate font-semibold text-foreground">
          {session ? (session.title ?? session.purpose) : hit.sessionId}
        </span>
        {project && (
          <span className="min-w-0 truncate font-mono text-3xs text-muted-foreground">
            {project.name}
          </span>
        )}
        <span className="chip shrink-0 font-mono text-3xs">{copy.author}</span>
        <span className="ml-auto shrink-0 pl-2">
          <When at={hit.createdAt} />
        </span>
      </div>
      <div className="mt-2 flex min-w-0 items-center gap-2.5 text-2xs leading-relaxed">
        <SnippetText
          text={hit.snippet}
          terms={terms}
          className="line-clamp-2 min-w-0 flex-1 font-mono text-2xs text-muted-foreground"
        />
        <Button variant="outline" size="sm" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          {open ? copy.hideSource : copy.showSource}
        </Button>
      </div>
      {open && (
        <div className="mt-3">
          <OwnerSourcePanel hit={hit} copy={copy} />
        </div>
      )}
    </div>
  );
}

const EMPTY_WAITING_IDS: ReadonlySet<string> = new Set();

export function OwnerSearchResults({
  q,
  filters,
  terms,
  provider,
  status,
  waitingIds,
}: {
  q: string;
  filters: OwnerSearchFilters;
  terms: string[];
  provider?: string;
  status?: TranscriptSearchStatusFilter;
  waitingIds?: ReadonlySet<string>;
}) {
  const copy = useCopy();
  const { t } = useI18n();
  const gate = useRecallGate(QUOTE_CAPABILITY);
  const pages = useOwnerSearchPages(q, filters, gate.ok);
  const baselineMs = useSessionReadStore((s) => s.baselineMs);
  const seenUpdatedAt = useSessionReadStore((s) => s.seenUpdatedAt);
  const readState = { baselineMs, seenUpdatedAt };
  const needsLookup = Boolean(provider || status);
  const records = useSessionLookups(
    needsLookup && pages.hits ? pages.hits.map((hit) => hit.sessionId) : [],
  );
  const activeWaitingIds = waitingIds ?? EMPTY_WAITING_IDS;
  const hits = needsLookup
    ? pages.hits?.filter((hit) => {
        const rec = records.get(hit.sessionId);
        if (provider && rec?.provider !== provider) return false;
        if (status && !sessionMatchesSearchStatus(rec, status, activeWaitingIds, readState)) {
          return false;
        }
        return true;
      })
    : pages.hits;
  const unresolvedProvider =
    Boolean(provider) && Boolean(pages.hits?.some((hit) => !records.get(hit.sessionId)?.provider));
  const unresolvedStatus =
    Boolean(status) && Boolean(pages.hits?.some((hit) => !records.get(hit.sessionId)));
  const unresolved = unresolvedProvider || unresolvedStatus;
  if (!gate.ok) {
    return (
      <div data-testid="recall-owner-unavailable" data-reason={gate.reason}>
        <EmptyState icon={<SearchX />} title={copy.unavailable} className="py-[var(--s8u)]">
          {copy.reasons[gate.reason]}
        </EmptyState>
      </div>
    );
  }
  if (pages.error) {
    return (
      <div data-testid="recall-owner-unavailable" data-reason={recallErrorReason(pages.error)}>
        <EmptyState icon={<SearchX />} title={t("search.errorTitle")} className="py-[var(--s8u)]">
          {copy.reasons[recallErrorReason(pages.error)]}
        </EmptyState>
      </div>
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
  if (hits.length === 0 && !pages.hasMore && !unresolved) {
    const filtered = Boolean(
      provider || status || filters.projectId || filters.includeArchived === false,
    );
    return (
      <EmptyState icon={<SearchX />} title={t("search.noMatchesTitle")} className="py-[var(--s8u)]">
        {filtered
          ? t("search.noMatchesFiltered", { query: q })
          : t("search.noMatchesAll", { query: q })}
      </EmptyState>
    );
  }
  return (
    <div>
      {needsLookup && pages.hasMore && (
        <p role="status" className="text-xs text-fg3">
          {t("search.loadedOnly")}
        </p>
      )}
      {unresolved && (
        <p role="status" className="text-xs text-fg3">
          {unresolvedProvider ? t("search.unknownProvider") : t("search.unknownSession")}
        </p>
      )}
      <div data-testid="recall-owner-results" className="lst">
        {hits.map((hit) => (
          <OwnerHitRow key={`${hit.sessionId}:${hit.itemId}`} hit={hit} terms={terms} copy={copy} />
        ))}
      </div>
      {pages.hasMore && (
        <div className="flex justify-center pt-4">
          <Button variant="outline" size="sm" onClick={pages.loadMore} disabled={pages.loadingMore}>
            {pages.loadingMore && <Loader2 className="animate-spin" />}
            {t("search.loadMore")}
          </Button>
        </div>
      )}
    </div>
  );
}

export function QuoteDraftBanner({
  projectId,
  checks,
  blocked,
  busy,
}: {
  projectId: string;
  checks: readonly QuoteCheck[];
  blocked: RecallBlockReason | null;
  busy: boolean;
}) {
  const copy = useCopy();
  if (checks.length === 0 && !blocked) return null;
  return (
    <div
      className="flex flex-col gap-2 px-[var(--s3u)] py-[var(--s2u)] text-xs"
      data-testid="recall-quote-banner"
    >
      {blocked && (
        <div role="alert" data-testid="recall-send-blocked" data-reason={blocked}>
          <p className="font-medium text-[var(--needs)]">{copy.sendBlocked}</p>
          <p className="text-[var(--fg2)]">{copy.reasons[blocked]}</p>
        </div>
      )}
      {checks.map((check) => (
        <div
          key={`${check.ref.sessionId}:${check.ref.itemId}`}
          data-testid={`recall-quote-${check.ref.itemId}`}
          data-state={check.state}
          className="flex flex-col gap-1"
        >
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium">{copy.quoteBannerTitle}</span>
            <span className="chip font-mono text-3xs">{copy.author}</span>
            {check.state === "ok" && <When at={check.source.createdAt} />}
            <button
              type="button"
              className="chip ml-auto min-h-11 px-3 text-xs"
              disabled={busy}
              onClick={() => useNewSessionStore.getState().removeQuoteRef(projectId, check.ref)}
            >
              {copy.removeQuote}
            </button>
          </div>
          {check.state === "ok" && (
            <>
              <SourceText text={check.source.text} testId="recall-quote-text" />
              <span className="text-3xs text-[var(--fg2)]">{copy.quoteBannerNote}</span>
            </>
          )}
          {check.state === "loading" && (
            <span className="text-3xs text-muted-foreground">{copy.sourceLoading}</span>
          )}
          {check.state === "blocked" && (
            <Reason reason={check.reason} testId="recall-quote-reason" copy={copy} />
          )}
        </div>
      ))}
    </div>
  );
}

function MemoryText({ memory, copy }: { memory: RecallMemory; copy: RecallCopy }) {
  const { quoteGate, source } = useOwnerSource(memory.sourceSessionId, memory.sourceItemId);
  if (!quoteGate.ok) {
    return <Reason reason={quoteGate.reason} testId="recall-memory-source-reason" copy={copy} />;
  }
  if (source.isError) {
    return (
      <Reason
        reason={recallErrorReason(source.error)}
        testId="recall-memory-source-reason"
        copy={copy}
      />
    );
  }
  if (!source.data)
    return <span className="text-3xs text-muted-foreground">{copy.sourceLoading}</span>;
  if (!sameMemoryRevision(memory, source.data)) {
    return <Reason reason="revision_changed" testId="recall-memory-source-reason" copy={copy} />;
  }
  return <SourceText text={source.data.text} testId="recall-memory-text" />;
}

type RecallMemoriesQuery = ReturnType<typeof useRecallMemories>["memories"];

function MemoryRetry({ memories }: { memories: RecallMemoriesQuery }) {
  const { t } = useI18n();
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="h-11 min-h-11 shrink-0"
      data-testid="recall-memory-retry"
      aria-disabled={memories.isFetching}
      onClick={() => {
        if (!memories.isFetching) void memories.refetch();
      }}
    >
      {memories.isFetching && <Loader2 className="size-3.5 animate-spin" />}
      {t("request.retry")}
    </Button>
  );
}

export function ExcludedMemoryHoldBanner({ memories }: { memories: RecallMemoriesQuery }) {
  const copy = useCopy();
  return (
    <div
      className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-xs"
      data-testid="recall-memory-send-held"
      data-state={memories.isError ? "error" : "loading"}
    >
      {memories.isError ? (
        <div role="alert" className="min-w-0 flex-1">
          <p className="font-medium text-[var(--needs)]">{copy.excludedUnchecked}</p>
          <p className="text-[var(--fg2)]">{copy.reasons[recallErrorReason(memories.error)]}</p>
        </div>
      ) : (
        <p role="status" className="min-w-0 flex-1 text-[var(--fg2)]">
          {copy.excludedChecking}
        </p>
      )}
      {memories.errorUpdateCount > 0 && <MemoryRetry memories={memories} />}
    </div>
  );
}

export function NextChatMemories({
  projectId,
  excluded,
  busy,
}: {
  projectId: string;
  excluded: readonly string[];
  busy: boolean;
}) {
  const copy = useCopy();
  const { gate, memories } = useRecallMemories(projectId);
  if (!gate.ok) {
    return (
      <div className="mt-[var(--s3u)] w-full text-left" data-testid="recall-memory-panel">
        <p className="text-3xs text-muted-foreground">
          {copy.memoriesTitle} · {copy.unavailable}
        </p>
        <Reason reason={gate.reason} testId="recall-memory-unavailable" copy={copy} />
      </div>
    );
  }
  const retrying = memories.isFetching && !memories.data && memories.errorUpdateCount > 0;
  if (memories.isError || (retrying && excluded.length === 0)) {
    return (
      <div
        className="mt-[var(--s3u)] flex w-full flex-col items-start gap-2 text-left"
        data-testid="recall-memory-panel"
      >
        {memories.isError && (
          <Reason
            reason={recallErrorReason(memories.error)}
            testId="recall-memory-unavailable"
            copy={copy}
          />
        )}
        {excluded.length === 0 && <MemoryRetry memories={memories} />}
      </div>
    );
  }
  const plan = memories.data?.nextSession;
  if (!memories.data || !plan) return null;
  const byId = new Map(memories.data.items.map((m) => [m.memoryId, m]));
  const excludedSet = new Set(excluded);
  const toggle = (memoryId: string) => {
    const next = excludedSet.has(memoryId)
      ? excluded.filter((id) => id !== memoryId)
      : [...excluded, memoryId];
    useNewSessionStore.getState().setExcludedMemoryIds(projectId, next);
  };
  return (
    <div
      className="mt-[var(--s3u)] flex w-full flex-col gap-2 text-left"
      data-testid="recall-memory-panel"
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-xs font-medium">{copy.memoriesTitle}</span>
        <span className="text-3xs text-muted-foreground">{copy.memoriesHint}</span>
        <Link
          to="/settings/$section"
          params={{ section: "memory" }}
          className="ml-auto text-3xs underline"
        >
          {copy.manage}
        </Link>
      </div>
      {plan.memoryIds.length === 0 && (
        <p className="text-3xs text-muted-foreground">{copy.memoriesEmpty}</p>
      )}
      {plan.memoryIds.map((memoryId) => {
        const memory = byId.get(memoryId);
        const out = excludedSet.has(memoryId);
        return (
          <div
            key={memoryId}
            data-testid={`recall-memory-${memoryId}`}
            data-excluded={out || undefined}
            className="flex flex-col gap-1 rounded-[var(--r-sm,6px)] border border-[var(--line)] p-2"
          >
            <div className="flex flex-wrap items-center gap-2">
              {memory && <When at={memory.approvedAt} />}
              {out && <span className="chip font-mono text-3xs">{copy.excludedOnce}</span>}
              <button
                type="button"
                className="chip ml-auto min-h-11 px-3 text-xs"
                disabled={busy}
                onClick={() => toggle(memoryId)}
              >
                {out ? copy.includeAgain : copy.excludeOnce}
              </button>
            </div>
            {memory && !out && <MemoryText memory={memory} copy={copy} />}
          </div>
        );
      })}
      {plan.skipped.map((skip: RecallSkippedMemory) => (
        <p
          key={skip.memoryId}
          data-testid={`recall-memory-skipped-${skip.memoryId}`}
          className="text-3xs text-muted-foreground"
        >
          {copy.skipped} · {skip.reasonCode}
        </p>
      ))}
    </div>
  );
}

function SettingsMemoryRow({
  memory,
  copy,
  onRevoked,
}: {
  memory: RecallMemory;
  copy: RecallCopy;
  onRevoked: (memory: RecallMemory) => void;
}) {
  const client = useClient();
  const gate = useRecallGate("sessions.approved_recall");
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<RecallBlockReason | null>(null);
  const [showSource, setShowSource] = useState(false);
  const revoke = async () => {
    if (!gate.ok || !client.recall) return;
    setBusy(true);
    setFailure(null);
    try {
      const result = await client.recall.revokeMemory(memory.memoryId);
      onRevoked(result.memory);
      setConfirming(false);
      toast(copy.revoked, { description: copy.revokedNote });
    } catch (error) {
      setFailure(recallErrorReason(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div
      data-testid={`recall-settings-memory-${memory.memoryId}`}
      data-status={memory.status}
      className="flex flex-col gap-2 px-[var(--s4u)] py-[var(--s3u)]"
    >
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="chip font-mono text-3xs">{copy.status[memory.status]}</span>
        <span className="text-3xs text-muted-foreground">{copy.approvedAt}</span>
        <When at={memory.approvedAt} />
        {memory.statusReason && (
          <span className="font-mono text-3xs text-muted-foreground">{memory.statusReason}</span>
        )}
        <span className="ml-auto flex flex-wrap gap-2">
          <Button
            variant="ghost"
            size="sm"
            disabled={!gate.ok}
            onClick={() => setShowSource((v) => !v)}
          >
            {showSource ? copy.hideSource : copy.showSource}
          </Button>
          {memory.status === "active" && !confirming && (
            <Button
              variant="outline"
              size="sm"
              disabled={!gate.ok || busy}
              onClick={() => setConfirming(true)}
            >
              {copy.revoke}
            </Button>
          )}
          {memory.status === "active" && confirming && (
            <>
              <Button
                variant="destructive"
                size="sm"
                disabled={!gate.ok || busy}
                onClick={() => void revoke()}
              >
                {busy && <Loader2 className="animate-spin" />}
                {copy.revokeConfirm}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => setConfirming(false)}
              >
                {copy.cancel}
              </Button>
            </>
          )}
        </span>
      </div>
      {showSource && gate.ok && <MemoryText memory={memory} copy={copy} />}
      {failure && <Reason reason={failure} testId="recall-settings-failure" copy={copy} />}
    </div>
  );
}

export function RecallMemorySettings() {
  const copy = useCopy();
  const queryClient = useQueryClient();
  const { gate, memories } = useRecallMemories();
  const visible = gate.ok || gate.reason === "offline" ? memories.data : undefined;
  const onRevoked = (next: RecallMemory) => {
    queryClient.setQueryData(
      ["recall", "memories", null],
      (prev: typeof memories.data) =>
        prev && {
          ...prev,
          items: prev.items.map((m) => (m.memoryId === next.memoryId ? next : m)),
        },
    );
  };
  return (
    <SettingsSection
      title={copy.settingsTitle}
      description={copy.settingsHint}
      testId="recall-settings"
    >
      {!gate.ok && (
        <div className="px-[var(--s4u)] py-[var(--s3u)]">
          <Reason reason={gate.reason} testId="recall-settings-unavailable" copy={copy} />
        </div>
      )}
      {gate.ok && memories.isError && (
        <div className="px-[var(--s4u)] py-[var(--s3u)]">
          <Reason
            reason={recallErrorReason(memories.error)}
            testId="recall-settings-unavailable"
            copy={copy}
          />
        </div>
      )}
      {visible?.items.length === 0 && (
        <p className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-muted-foreground">
          {copy.settingsEmpty}
        </p>
      )}
      {visible?.items.map((memory) => (
        <SettingsMemoryRow
          key={memory.memoryId}
          memory={memory}
          copy={copy}
          onRevoked={onRevoked}
        />
      ))}
    </SettingsSection>
  );
}
