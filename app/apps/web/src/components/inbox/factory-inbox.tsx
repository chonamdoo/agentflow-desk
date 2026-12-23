import type { InboxItem, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Factory, FileCheck, Newspaper, ShieldAlert } from "lucide-react";
import { toast } from "sonner";
import { InboxSpecDecision } from "@/components/factory/spec-approval";
import { Markdown } from "@/components/thread/markdown";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import { PrReviewStatus } from "./inbox-actions";
import { SettledLine } from "./settled-line";

const WAITING = "border-status-waiting/20 bg-status-waiting/[0.06] text-status-waiting";
const SETTLED = "border-border text-muted-foreground";

const DIGEST = "inbox:factory-digest:";
const SERVER_ITEM = "factory:";

/** Which factory inbox item this is (§10.1), from the ids the factory gives them. */
export function factoryInboxKind(item: InboxItem): "digest" | "escalated" | "spec" | null {
  if (item.id.startsWith(DIGEST)) return "digest";
  if (!item.id.startsWith(SERVER_ITEM)) return null;
  if (item.kind === "spec_approval") return "spec";
  if (item.kind === "conflict") return "escalated";
  return null;
}

export function isFactoryNotice(item: InboxItem): boolean {
  return item.id.startsWith("factory:");
}

function Header({ icon, label, tone }: { icon: React.ReactNode; label: string; tone: string }) {
  return (
    <div className={`flex items-center gap-2 border-b px-4 py-2 text-2xs ${tone}`}>
      {icon}
      <span className="font-semibold tracking-wider uppercase">{label}</span>
    </div>
  );
}

/** The daily factory digest: shipped, rejected, spend against budget and what waits on you. */
function DigestCard({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const open = item.status === "open";
  const done = useMutation({
    mutationFn: () => client.resolveInbox(item.id, { status: "resolved" }),
    onSuccess: () => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s
          ? {
              ...s,
              inbox: s.inbox.map((entry) =>
                entry.id === item.id ? { ...entry, status: "resolved" } : entry,
              ),
            }
          : s,
      );
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      toast.success("Digest read");
    },
  });
  return (
    <div
      className="rounded-[var(--r-xl,16px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-1,0_1px_2px_oklch(0_0_0/22%)),inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
      data-testid="factory-digest"
    >
      <Header
        icon={<Newspaper className="size-3.5" />}
        label="Factory digest"
        tone="border-border text-muted-foreground"
      />
      <div className="space-y-3 px-4 py-3">
        <h3 className="text-[14px] font-medium">{item.title.replace(/^Factory digest: /, "")}</h3>
        {item.body && (
          <div className="max-h-80 overflow-y-auto rounded-lg border border-border bg-surface px-3 py-2 text-[13px] scroll-thin">
            <Markdown>{item.body}</Markdown>
          </div>
        )}
        <div className="flex items-center gap-1.5">
          {item.projectId && (
            <Button size="sm" variant="outline" asChild>
              <Link to="/projects/$projectId" params={{ projectId: item.projectId }}>
                <Factory /> Factory panel
              </Link>
            </Button>
          )}
          {open && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => done.mutate()}
              disabled={done.isPending}
            >
              Mark read
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

/** Work the factory held back (a protected path, a red check, a budget): you decide. */
function EscalationCard({ item }: { item: InboxItem }) {
  const { t } = useI18n();
  const open = item.status === "open";
  return (
    <div
      className="rounded-[var(--r-xl,16px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_34%,transparent)] bg-[var(--s1,var(--card))] shadow-[var(--lift-2,0_6px_18px_-6px_oklch(0_0_0/42%)),inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
      data-testid="factory-escalation"
    >
      <Header
        icon={<ShieldAlert className="size-3.5" />}
        label={t(open ? "inbox.factory.held" : "inbox.factory.heldSettled")}
        tone={open ? WAITING : SETTLED}
      />
      <div className="space-y-3 px-4 py-3">
        <h3 className="t-body font-medium">{item.title}</h3>
        {item.body && (
          <p className="t-ui leading-relaxed whitespace-pre-wrap text-muted-foreground">
            {item.body}
          </p>
        )}
        {open ? <PrReviewStatus item={item} /> : <SettledLine item={item} />}
        <div className="flex flex-wrap items-center gap-1.5">
          {item.pr && (
            <Button size="sm" variant="outline" asChild>
              <a href={item.pr.url} target="_blank" rel="noreferrer">
                {t("inbox.factory.openPr")}
              </a>
            </Button>
          )}
          {item.projectId && item.itemId && (
            <Button size="sm" variant="ghost" asChild>
              <Link
                to="/projects/$projectId/factory/$itemId"
                params={{ projectId: item.projectId, itemId: item.itemId }}
              >
                {t("inbox.factory.openItem")}
              </Link>
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

/** A feature's spec waiting for your approval before it is built (spec approval on). */
function SpecCard({ item }: { item: InboxItem }) {
  const { t } = useI18n();
  const open = item.status === "open";
  return (
    <div
      className="rounded-[var(--r-xl,16px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_34%,transparent)] bg-[var(--s1,var(--card))] shadow-[var(--lift-2,0_6px_18px_-6px_oklch(0_0_0/42%)),inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
      data-testid="factory-spec-approval"
    >
      <Header
        icon={<FileCheck className="size-3.5" />}
        label={t(open ? "inbox.factory.spec" : "inbox.factory.specSettled")}
        tone={open ? WAITING : SETTLED}
      />
      <div className="space-y-3 px-4 py-3">
        <h3 className="text-[14px] font-medium">{item.title.replace(/^Approve the spec: /, "")}</h3>
        {item.body && (
          <div className="max-h-80 overflow-y-auto rounded-lg border border-border bg-surface px-3 py-2 text-[13px] scroll-thin">
            <Markdown>{item.body}</Markdown>
          </div>
        )}
        {open && item.projectId && item.itemId && (
          <InboxSpecDecision projectId={item.projectId} itemId={item.itemId} />
        )}
        {!open && <SettledLine item={item} />}
        {item.projectId && item.itemId && (
          <Button size="sm" variant="ghost" asChild>
            <Link
              to="/projects/$projectId/factory/$itemId"
              params={{ projectId: item.projectId, itemId: item.itemId }}
            >
              Open the work item
            </Link>
          </Button>
        )}
      </div>
    </div>
  );
}

/**
 * Factory inbox items (§10.1, §11.1): the daily digest, protected-area escalations and specs
 * waiting for approval.
 */
export function FactoryInboxCard({ item }: { item: InboxItem }) {
  const kind = factoryInboxKind(item);
  if (kind === "digest") return <DigestCard item={item} />;
  if (kind === "spec") return <SpecCard item={item} />;
  return <EscalationCard item={item} />;
}
