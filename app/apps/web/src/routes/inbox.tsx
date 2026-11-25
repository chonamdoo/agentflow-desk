import type { InboxItem, InboxItemKind } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  AlertTriangle,
  ArrowDown,
  CheckCheck,
  CheckCircle2,
  Inbox,
  User,
} from "lucide-react";
import type * as React from "react";
import { type ReactNode, useEffect, useState } from "react";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { DismissView, useBulkDismiss } from "@/components/inbox/bulk-dismiss";
import {
  FOCUSED_ENTRY,
  INBOX_KIND_SPEC,
  InboxEntry,
  inboxEntryId,
} from "@/components/inbox/inbox-entry";
import { ConflictCard } from "@/components/project/conflict-card";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge } from "@/components/ui/badge";
import { BotCharacter } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import {
  groupInbox,
  type InboxFilter,
  inboxCounts,
  isAfInboxItem,
  splitForDismiss,
} from "@/lib/inbox";
import { useProject, useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

const NO_ITEMS: InboxItem[] = [];

const conflictFilters: ReadonlySet<InboxFilter> = new Set(["all", "asks"]);

const FILTERS: { id: InboxFilter; label: string; icon?: ReactNode }[] = [
  { id: "all", label: "All" },
  { id: "asks", label: "Needs an answer", icon: <User className="size-3.5" /> },
  { id: "reviews", label: "Reviews", icon: <CheckCircle2 className="size-3.5" /> },
  { id: "problems", label: "Problems", icon: <AlertCircle className="size-3.5" /> },
];

const CANONICAL_INBOX_KINDS: readonly InboxItemKind[] = [
  "pr_review",
  "approval",
  "spec_approval",
  "question",
  "run_failed",
  "conflict",
  "setup_change",
  "cleanup_failed",
  "message",
];

const failedRuns = (n: number) => `${n} failed run${n === 1 ? "" : "s"}`;

function DismissFailedRuns({ items }: { items: InboxItem[] }) {
  const dismiss = useBulkDismiss(failedRuns);
  const notices = splitForDismiss(items).dismiss;
  if (notices.length < 2) return null;
  return (
    <Button
      size="sm"
      variant="ghost"
      className="ml-auto h-6 px-2 text-2xs text-muted-foreground"
      onClick={() => dismiss.mutate(notices)}
      disabled={dismiss.isPending}
    >
      Dismiss all
    </Button>
  );
}

function InboxLoading() {
  return (
    <div role="status" aria-label="Loading the inbox" aria-busy className="space-y-5">
      <Skeleton className="h-3 w-28" />
      <Skeleton className="h-24 w-full rounded-xl" />
      <Skeleton className="h-24 w-full rounded-xl" />
      <Skeleton className="h-24 w-full rounded-xl" />
    </div>
  );
}

function InboxInspector({
  item,
  openItems,
  onSelectNext,
}: {
  item: InboxItem | undefined;
  openItems: InboxItem[];
  onSelectNext: () => void;
}) {
  const project = useProject(item?.projectId);
  const kindCounts = new Map<InboxItemKind, number>();
  for (const entry of openItems) {
    kindCounts.set(entry.kind, (kindCounts.get(entry.kind) ?? 0) + 1);
  }

  const spec = item ? INBOX_KIND_SPEC[item.kind] : null;
  const isAf = item ? isAfInboxItem(item) : false;
  const afPayload = item
    ? (item.resolution as unknown as { af?: Record<string, unknown> })?.af
    : undefined;
  const op = typeof afPayload?.op === "string" ? afPayload.op : null;

  const kvItems: KeyValueItem[] =
    item && spec
      ? [
          { key: "kind", label: "Kind", value: <span className="mono">{spec.label}</span> },
          {
            key: "source",
            label: "Source",
            value: isAf ? "af ledger · computed" : "agent notice",
          },
          { key: "project", label: "Project", value: project?.name ?? "Global" },
          { key: "status", label: "Status", value: item.status },
          { key: "priority", label: "Priority", value: item.priority },
          { key: "created", label: "Opened", value: ago(item.createdAt) },
          { key: "opens", label: "Opens on", value: spec.opensOn },
          { key: "resolves", label: "Resolves via", value: spec.resolvesVia },
          ...(op
            ? [{ key: "op", label: "Ledger op", value: <span className="mono">af {op}</span> }]
            : []),
          ...(item.pr
            ? [{ key: "pr", label: "PR", value: <span className="mono">#{item.pr.number}</span> }]
            : []),
          ...(item.issue
            ? [
                {
                  key: "issue",
                  label: "Issue",
                  value: <span className="mono">#{item.issue.number}</span>,
                },
              ]
            : []),
        ]
      : [];

  return (
    <aside
      data-testid="inbox-inspector"
      aria-label="Decision inspector"
      className="space-y-4 rounded-[var(--r-xl,16px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4 shadow-[var(--lift-1)] xl:sticky xl:top-5"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="t-kicker text-[var(--fg3)]">Decision inspector</span>
        <span
          data-testid="inbox-inspector-af-badge"
          className="badge plain"
          style={{ "--tone": "var(--idle)" } as React.CSSProperties}
        >
          af · read-only
        </span>
      </div>

      {item && spec ? (
        <div className="space-y-3">
          <div className="flex items-center gap-2.5">
            <BotCharacter state={spec.botState} silhouette={spec.silhouette} size={28} />
            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
              <Badge tone={spec.tone} icon={spec.icon}>
                {spec.label}
              </Badge>
              <span
                className="badge plain"
                style={{ "--tone": "var(--idle)" } as React.CSSProperties}
              >
                {isAf ? "af · computed" : "notice"}
              </span>
            </div>
          </div>

          <AuthoritySummary heading="Verified summary · ledger metadata" items={kvItems} />

          <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
            <span className="bh">Authority boundary</span>
            <p className="m-0">
              Bot text in the queue is untrusted context. Decisions rely on the verified summary
              fields above.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Button
              size="xs"
              variant="outline"
              onClick={() =>
                document
                  .getElementById(inboxEntryId(item.id))
                  ?.scrollIntoView({ block: "center", behavior: "smooth" })
              }
            >
              <ArrowDown className="size-3" />
              Focus in queue
            </Button>
            {openItems.length > 1 && (
              <Button size="xs" variant="ghost" onClick={onSelectNext}>
                Next waiting
              </Button>
            )}
          </div>
        </div>
      ) : (
        <p className="text-xs leading-relaxed text-[var(--fg3)]">
          Select an inbox item to inspect its verified ledger metadata and resolution rule.
        </p>
      )}

      <div
        className="border-t border-[var(--line,var(--border))] pt-3"
        data-testid="inbox-kind-breakdown"
      >
        <div className="mb-2 t-kicker text-[var(--fg4)]">9 inbox item kinds</div>
        <div className="flex flex-wrap gap-1.5">
          {CANONICAL_INBOX_KINDS.map((kind) => {
            const count = kindCounts.get(kind) ?? 0;
            const meta = INBOX_KIND_SPEC[kind];
            return (
              <span
                key={kind}
                data-inbox-kind={kind}
                className="chip"
                style={
                  count > 0
                    ? ({ "--tone": `var(--${meta.tone})` } as React.CSSProperties)
                    : undefined
                }
              >
                <span className="mono">{meta.label}</span>
                <span className="mono tabular-nums opacity-75">{count}</span>
              </span>
            );
          })}
        </div>
      </div>
    </aside>
  );
}

export function InboxPage({ focusItemId }: { focusItemId?: string }) {
  const client = useClient();
  const { data: snapshot } = useSnapshot();
  const loaded = snapshot !== undefined;
  const items = snapshot?.inbox ?? NO_ITEMS;
  const [filter, setFilter] = useState<InboxFilter>("all");
  const [selectedId, setSelectedId] = useState<string | null>(focusItemId ?? null);
  const conflicts = useQuery({ queryKey: ["conflicts"], queryFn: () => client.listConflicts() });
  const conflictList = conflicts.data ?? [];
  const groups = groupInbox(items, filter);
  const counts = inboxCounts(items, conflictList.length);
  const resolved = items.filter((i) => i.status !== "open").slice(0, 5);
  const countKnown = (f: InboxFilter) => loaded && !(conflictFilters.has(f) && conflicts.isPending);
  const conflictsShown = conflictFilters.has(filter);
  const showConflicts = conflictsShown && conflictList.length > 0;
  const nothingListed = groups.length === 0 && !showConflicts;
  const body =
    !loaded || (nothingListed && conflictsShown && conflicts.isPending)
      ? "loading"
      : !nothingListed
        ? "list"
        : conflictsShown && conflicts.isError
          ? "conflicts-error"
          : "empty";

  useEffect(() => {
    if (focusItemId) {
      setFilter("all");
      setSelectedId(focusItemId);
    }
  }, [focusItemId]);

  const viewItems = body === "list" ? groups.flatMap((g) => g.items) : NO_ITEMS;
  const openItems = items.filter((i) => i.status === "open");
  const inspectableItems = viewItems.length > 0 ? viewItems : resolved;
  const selectedItem =
    inspectableItems.find((i) => i.id === selectedId) ?? inspectableItems[0] ?? undefined;

  const focusRendered =
    focusItemId !== undefined &&
    [
      ...(body === "list" && showConflicts ? conflictList.map((c) => c.id) : []),
      ...(body === "list" ? groups.flatMap((g) => g.items.map((i) => i.id)) : []),
      ...resolved.map((i) => i.id),
    ].includes(focusItemId);

  useEffect(() => {
    if (!focusItemId || !focusRendered) return;
    const frame = requestAnimationFrame(() =>
      document
        .getElementById(inboxEntryId(focusItemId))
        ?.scrollIntoView({ block: "center", behavior: "smooth" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [focusItemId, focusRendered]);

  const viewConflicts =
    body === "list" && showConflicts
      ? conflictList.map((c) => ({ id: c.id, title: `Already running: ${c.request.purpose}` }))
      : [];

  const handleSelectNext = () => {
    if (viewItems.length === 0) return;
    const currentIndex = selectedItem
      ? viewItems.findIndex((entry) => entry.id === selectedItem.id)
      : -1;
    const next = viewItems[(currentIndex + 1) % viewItems.length];
    if (next) setSelectedId(next.id);
  };

  return (
    <>
      <PageHeader
        icon={<Inbox />}
        title="Inbox"
        meta={countKnown("all") ? `${counts.all} waiting on you` : "Loading…"}
        actions={<DismissView items={viewItems} alsoStaying={viewConflicts} />}
      />
      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
        <div className="mx-auto w-full max-w-6xl px-4 py-5 sm:px-6 sm:py-6">
          <div className="grid gap-6 xl:grid-cols-[minmax(0,1fr)_340px] xl:items-start">
            <div className="min-w-0">
              <div
                className="mb-4 flex flex-wrap items-center gap-2"
                data-testid="inbox-filter-bar"
              >
                {FILTERS.map((f) => {
                  const active = filter === f.id;
                  return (
                    <button
                      key={f.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() => setFilter(f.id)}
                      className={cn(
                        "chip h-8 px-3 text-2xs font-semibold whitespace-nowrap pointer-coarse:h-10",
                      )}
                    >
                      {f.icon}
                      <span>{f.label}</span>
                      {countKnown(f.id) && (
                        <span
                          className={cn(
                            "font-mono text-3xs tabular-nums",
                            active ? "opacity-80" : "opacity-70",
                          )}
                        >
                          {counts[f.id]}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
              {body === "list" && (
                <p className="mb-5 text-2xs text-muted-foreground">
                  Waiting causes stay separated by filter. Computed{" "}
                  <code className="font-mono text-3xs">af</code> items resolve only through{" "}
                  <code className="font-mono text-3xs">af</code> actions and cannot be dismissed.
                </p>
              )}

              {body === "loading" ? (
                <InboxLoading />
              ) : body === "conflicts-error" ? (
                <EmptyState
                  icon={<AlertTriangle />}
                  title="Couldn't check for merge conflicts"
                  className="py-24"
                  action={
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => void conflicts.refetch()}
                      disabled={conflicts.isFetching}
                    >
                      Try again
                    </Button>
                  }
                >
                  {conflicts.error?.message}
                </EmptyState>
              ) : body === "empty" ? (
                <EmptyState icon={<CheckCheck />} title="You're all caught up" className="py-24">
                  Questions, approvals, PRs ready for review and failed runs show up here.
                </EmptyState>
              ) : (
                <div className="space-y-9">
                  {showConflicts && (
                    <section>
                      <SectionLabel className="mb-3">
                        Conflicts · {conflictList.length}
                      </SectionLabel>
                      <div className="space-y-4">
                        {conflictList.map((c) => (
                          <div
                            key={c.id}
                            id={inboxEntryId(c.id)}
                            className={cn(c.id === focusItemId && FOCUSED_ENTRY)}
                            data-focused={c.id === focusItemId || undefined}
                          >
                            <ConflictCard conflict={c} />
                          </div>
                        ))}
                      </div>
                    </section>
                  )}
                  {groups.map((g) => (
                    <section key={g.id}>
                      <div className="mb-3 flex items-center gap-2">
                        <SectionLabel>
                          {g.title} · {g.items.length}
                        </SectionLabel>
                        {g.id === "run_failed" && <DismissFailedRuns items={g.items} />}
                      </div>
                      <div className="space-y-5">
                        {g.items.map((item) => (
                          <InboxEntry
                            key={item.id}
                            item={item}
                            focused={item.id === focusItemId}
                            selected={selectedItem?.id === item.id}
                            onSelect={() => setSelectedId(item.id)}
                          />
                        ))}
                      </div>
                    </section>
                  ))}
                </div>
              )}

              {resolved.length > 0 && (
                <section className="mt-12">
                  <SectionLabel className="mb-3">Recently resolved</SectionLabel>
                  <div className="space-y-3">
                    {resolved.map((item) => (
                      <InboxEntry
                        key={item.id}
                        item={item}
                        focused={item.id === focusItemId}
                        selected={selectedItem?.id === item.id}
                        onSelect={() => setSelectedId(item.id)}
                      />
                    ))}
                  </div>
                </section>
              )}
            </div>

            {loaded && (
              <InboxInspector
                item={selectedItem}
                openItems={openItems}
                onSelectNext={handleSelectNext}
              />
            )}
          </div>
        </div>
      </div>
    </>
  );
}
