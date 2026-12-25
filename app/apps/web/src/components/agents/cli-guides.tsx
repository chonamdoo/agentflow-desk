import type {
  AgentConfigCliDiffItem,
  AgentConfigProvider,
  ResponseStyleSettings,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { Chip } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ApiRequestError, type CodeDenClient, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { PROVIDER_LABELS } from "./agent-config-labels";
import { PatchView } from "./patch-dialog";

export const CLI_GUIDES_KEY = ["agent-config-cli-diff"];

const TONES = {
  same: "done",
  differs: "needs",
  missing: "needs",
  left: "needs",
  unknown: undefined,
} as const;

const OUTCOMES = ["synced", "cleaned", "unchanged", "skipped", "error"] as const;

const addsNothing = (style: ResponseStyleSettings | undefined) =>
  style?.preset === "none" || (style?.preset === "custom" && !style.customText.trim());

const NO_PROVIDERS: SnapshotProviderDescriptor[] = [];

async function readGuides(client: CodeDenClient, queryClient: QueryClient) {
  const common = async () => {
    const { files } = await queryClient.ensureQueryData({
      queryKey: ["agent-config-files", null],
      queryFn: () => client.agentConfig.list({}),
    });
    const file = files.find((f) => f.root === "agentflow");
    if (!file?.exists) return "";
    return (
      await queryClient.ensureQueryData({
        queryKey: ["agent-config-file", file.root, file.projectId ?? "", file.path],
        queryFn: () => client.agentConfig.read({ root: file.root, path: file.path }),
      })
    ).content;
  };
  const [{ items }, text] = await Promise.all([
    client.agentConfig.cliDiff(),
    common().catch(() => null),
  ]);
  return { items, blank: text !== null && !text.trim() };
}

function stateOf(item: AgentConfigCliDiffItem | undefined, empty: boolean) {
  if (!item) return "unknown";
  if (!item.changed) return "same";
  if (empty) return "left";
  return item.exists ? "differs" : "missing";
}

export function CliGuides({ onSynced }: { onSynced: () => void }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const [asking, setAsking] = useState(false);
  const style = useSnapshotData((s) => s.settings.responseStyle, undefined);
  const diff = useQuery({
    queryKey: [...CLI_GUIDES_KEY, style],
    queryFn: () => readGuides(client, queryClient),
  });
  const providers = useSnapshotData((s) => s.providers, undefined) ?? NO_PROVIDERS;
  const labelOf = (root: string) =>
    providers.find((p) => p.id === root)?.displayName ??
    PROVIDER_LABELS[root as AgentConfigProvider] ??
    root;
  const items = diff.data?.items ?? [];
  const changed = items.filter((item) => item.changed);
  const known = providers.filter((p) => p.cliSyncSupported).map((p) => p.id);
  const unchecked = known.filter((id) => !items.some((item) => item.root === id));
  const empty = diff.data?.blank === true && addsNothing(style);
  const unread = diff.isError;
  const everyTool = unread || unchecked.length > 0;
  const sync = useMutation({
    mutationFn: () =>
      client.agentConfig.syncCli(everyTool ? {} : { targets: changed.map((item) => item.root) }),
    onSettled: () => {
      setAsking(false);
      void queryClient.invalidateQueries({ queryKey: CLI_GUIDES_KEY });
    },
    onSuccess: onSynced,
  });
  const action = t(empty && !unread ? "agents.guides.clean" : "agents.guides.run");
  const idle =
    !diff.data || unread || changed.length > 0
      ? null
      : empty
        ? "empty"
        : items.length > 0
          ? "allSame"
          : unchecked.length > 0
            ? null
            : "none";
  const rows =
    idle === "empty" ? unchecked : [...new Set([...known, ...items.map((item) => item.root)])];
  const canSync = everyTool || changed.length > 0;

  return (
    <div data-testid="cli-guides" className="space-y-2 border-b border-line px-3.5 py-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-2xs font-semibold text-fg3">{t("agents.guides.title")}</span>
        {!diff.isPending && canSync && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="agent-config-sync-cli-btn"
            onClick={() => {
              sync.reset();
              void diff.refetch();
              setAsking(true);
            }}
          >
            {action}
          </Button>
        )}
      </div>
      {diff.isPending && <p className="text-2xs text-fg4">{t("agents.guides.checking")}</p>}
      {diff.isError && (
        <div role="alert" className="flex items-center justify-between gap-2 text-2xs">
          <span className="min-w-0 text-[var(--failed)]">
            {t("agents.guides.failed")} {diff.error.message}
          </span>
          <Button type="button" size="sm" variant="ghost" onClick={() => void diff.refetch()}>
            <RefreshCw className="size-3.5" /> {t("agents.guides.retry")}
          </Button>
        </div>
      )}
      {diff.data && !unread && rows.length > 0 && (
        <ul className="space-y-1.5">
          {rows.map((root) => {
            const item = items.find((candidate) => candidate.root === root);
            const state = stateOf(item, empty);
            return (
              <li key={root} data-testid={`cli-guide-${root}`} className="flex items-center gap-2">
                <ProviderMark provider={root} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-xs text-fg">{labelOf(root)}</span>
                  <span className="block text-2xs text-fg4">
                    {!item
                      ? t("agents.guides.unknownWhy")
                      : item.changed
                        ? t("agents.guides.lines", { add: item.additions, del: item.deletions })
                        : item.path}
                  </span>
                </span>
                <Chip tone={TONES[state]}>{t(`agents.guides.${state}`)}</Chip>
              </li>
            );
          })}
        </ul>
      )}
      {idle && (
        <p data-testid="cli-guides-idle" className="text-2xs text-fg3">
          {t(`agents.guides.${idle}`)}
        </p>
      )}
      {sync.isError && (
        <p
          role="alert"
          data-testid="agent-config-sync-cli-error"
          className="text-2xs text-[var(--failed)]"
        >
          {sync.error instanceof ApiRequestError && sync.error.code === "instructions_not_found"
            ? t("agents.guides.empty")
            : `${t("agents.guides.error")}: ${sync.error.message}`}
        </p>
      )}
      {sync.data && (
        <ul
          role="status"
          data-testid="agent-config-sync-cli-outcomes"
          className="space-y-1 text-2xs text-fg3"
        >
          {sync.data.outcomes.map((o) => {
            const known = OUTCOMES.find((status) => status === o.status);
            return (
              <li
                key={`${o.root}:${o.path}`}
                className={o.status === "error" ? "text-[var(--failed)]" : undefined}
              >
                {labelOf(o.root)}: {known ? t(`agents.guides.${known}`) : o.status}
                {o.status === "error" && o.reason ? ` (${o.reason})` : ""}
                {o.backupPath && (
                  <span className="block break-all text-fg4">
                    {t("agents.guides.kept", { name: o.backupPath.split(/[\\/]/).pop() ?? "" })}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}
      <Dialog open={asking} onOpenChange={(open) => !sync.isPending && setAsking(open)}>
        <DialogContent className="sm:max-w-3xl" data-testid="cli-guides-dialog">
          <DialogHeader>
            <DialogTitle>{action}</DialogTitle>
            <DialogDescription>
              {[
                unread && t("agents.guides.confirmUnread"),
                !unread &&
                  changed.length > 0 &&
                  t(empty ? "agents.guides.confirmClean" : "agents.guides.confirm", {
                    count: changed.length,
                  }),
                !unread &&
                  unchecked.length > 0 &&
                  t(empty ? "agents.guides.confirmRestClean" : "agents.guides.confirmRest", {
                    names: unchecked.map(labelOf).join(", "),
                  }),
                !canSync && idle && t(`agents.guides.${idle}`),
                t("agents.guides.backup"),
              ]
                .filter(Boolean)
                .join(" ")}
            </DialogDescription>
          </DialogHeader>
          <div className="max-h-[55dvh] space-y-3 overflow-y-auto scroll-thin">
            {(unread ? [] : changed).map((item) => (
              <section key={item.root} className="space-y-1.5">
                <h3 className="flex flex-wrap items-center gap-2 text-xs text-fg">
                  <ProviderMark provider={item.root} /> {labelOf(item.root)}
                  <span className="text-2xs text-fg4">
                    {t("agents.guides.lines", { add: item.additions, del: item.deletions })}
                  </span>
                </h3>
                <div className="term overflow-x-auto p-0 scroll-thin">
                  <PatchView patch={item.patch} />
                </div>
              </section>
            ))}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              disabled={sync.isPending}
              onClick={() => setAsking(false)}
            >
              {t("agents.guides.cancel")}
            </Button>
            <Button
              type="button"
              data-testid="agent-config-sync-cli-confirm-btn"
              disabled={sync.isPending || diff.isFetching || !canSync}
              onClick={() => sync.mutate()}
            >
              {t(sync.isPending ? "agents.guides.applying" : "agents.guides.apply")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
