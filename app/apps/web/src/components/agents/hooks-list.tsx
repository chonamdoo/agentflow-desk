import type { HookEntry, HookSource } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, Webhook } from "lucide-react";
import { EmptyState, ProviderMark } from "@/components/common/bits";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { hookSummary, providerName, SCOPE_LABELS } from "./agent-config-labels";

const chip = "chip px-2 py-px text-3xs";

const sourceKey = (s: Pick<HookSource, "provider" | "scope" | "projectId" | "file">) =>
  `${s.provider}:${s.scope}:${s.projectId ?? ""}:${s.file}`;
const hookKey = (h: HookEntry) =>
  h.shelfId ?? `${sourceKey(h)}:${h.event}:${h.groupIndex}:${h.handlerIndex}`;

export function HooksList({ projectId }: { projectId: string | null }) {
  const client = useClient();
  const providers = useSnapshotData((s) => s.providers, undefined) ?? [];
  const list = useQuery({
    queryKey: ["agent-config-hooks", projectId],
    queryFn: () => client.agentConfig.listHooks(projectId),
  });

  const sources = list.data?.sources ?? [];
  const hooks = list.data?.hooks ?? [];

  return (
    <div data-testid="hooks-list">
      <div className="mb-3 flex items-end justify-between gap-4">
        <div>
          <h2 className="text-[length:var(--t-title)] font-semibold tracking-tight">Hooks</h2>
          <p className="text-[length:var(--t-ui)] text-muted-foreground">
            Commands your agents run on lifecycle events, read from each provider settings file.
          </p>
        </div>
      </div>
      {list.isLoading && <Skeleton className="h-24 rounded-xl" />}
      {list.error && <p className="p-4 text-xs text-status-failed">{list.error.message}</p>}
      {list.data && hooks.length === 0 && sources.every((s) => !s.error) && (
        <div className="rounded-xl border border-border bg-card">
          <EmptyState icon={<Webhook />} title="No hooks configured">
            Configure lifecycle hooks directly in your provider settings files.
          </EmptyState>
        </div>
      )}
      <div className="space-y-4">
        {sources.map((source) => {
          const own = hooks.filter((h) => sourceKey(h) === sourceKey(source));
          const notice = source.error || source.disableAllHooks;
          if (own.length === 0 && !notice && hooks.length === 0) return null;
          return (
            <section key={sourceKey(source)} data-hook-source={source.scope} className="lst">
              <header className="flex items-center gap-2 border-b border-line bg-sunk px-4 py-2.5">
                <ProviderMark provider={source.provider} className="size-4" />
                <span className="t-ui font-medium text-fg">{SCOPE_LABELS[source.scope]}</span>
                <span className="min-w-0 flex-1 truncate font-mono text-3xs text-fg4">
                  {source.file}
                </span>
                <span className="hidden text-2xs text-fg3 lg:inline">
                  {providerName(providers, source.provider)}
                </span>
              </header>
              {source.error && (
                <p className="flex items-center gap-2 px-4 py-2 text-xs text-status-failed">
                  <AlertTriangle className="size-3.5 shrink-0" /> {source.error}
                </p>
              )}
              {source.disableAllHooks && (
                <p className="flex items-center gap-2 border-b border-border px-4 py-2 text-xs text-status-waiting">
                  <AlertTriangle className="size-3.5 shrink-0" /> This file sets disableAllHooks:
                  none of its hooks run.
                </p>
              )}
              {!source.error && own.length === 0 && (
                <p className="px-4 py-3 text-xs text-muted-foreground">
                  No hooks in this file{source.exists ? "" : " (it doesn't exist yet)"}.
                </p>
              )}
              {own.map((h) => (
                <HookRow key={hookKey(h)} hook={h} offByFile={source.disableAllHooks} />
              ))}
            </section>
          );
        })}
      </div>
    </div>
  );
}

function HookRow({ hook: h, offByFile }: { hook: HookEntry; offByFile: boolean }) {
  const off = !h.enabled || offByFile;
  return (
    <div data-hook={h.event} className="lrow">
      <Webhook className="g size-4 shrink-0 text-fg4" />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2 text-[length:var(--t-ui)] font-medium">
          <span className={cn(off ? "text-fg3" : "text-fg", !h.enabled && "line-through")}>
            {h.event}
          </span>
          <span className="rounded bg-s2 px-1.5 py-px font-mono text-3xs font-normal text-fg3">
            {h.matcher ?? "all"}
          </span>
          <span className={chip}>{h.handler.type}</span>
          {h.handler.timeout !== undefined && <span className={chip}>{h.handler.timeout}s</span>}
          {!h.enabled && <span className={chip}>disabled</span>}
        </div>
        <div className="truncate font-mono text-3xs text-fg4">{hookSummary(h.handler)}</div>
      </div>
    </div>
  );
}
