import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { HooksList } from "@/components/agents/hooks-list";
import { McpServers } from "@/components/agents/mcp-servers";
import { MemoryEditor, SkillsView, SubagentsView } from "@/components/agents/memory-editor";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import { DsIcon } from "@/components/ui/design-system";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { AGENT_TABS, type AgentTab } from "./agent-tabs";
import { PageHeader } from "./page-header";

const GLOBAL = "global";

/**
 * The tab strip scrolls sideways on phones: a tab that becomes the open one (e.g. from a link
 * to Hooks) is scrolled into view. A stable ref callback, so it runs only then.
 */
function revealTab(el: HTMLButtonElement | null) {
  el?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

/** Agent configuration (§12.4): each provider's native files, edited in place. */
export function AgentsPage({ tab, projectId }: { tab: AgentTab; projectId: string | null }) {
  const navigate = useNavigate();
  const { t } = useI18n();
  const [mcpSubTab, setMcpSubTab] = useState<"marketplace" | "manual">("marketplace");
  const projects = useSnapshotData((s) => s.projects, []);
  // `?project=global` keeps "Global only" selected; no param means the first project.
  const scope =
    projectId === GLOBAL
      ? null
      : (projects.find((p) => p.id === projectId)?.id ?? projects[0]?.id ?? null);
  const go = (next: { tab?: AgentTab; project?: string | null }) =>
    void navigate({
      to: "/agents",
      search: {
        tab: next.tab ?? tab,
        project: next.project === undefined ? (scope ?? GLOBAL) : (next.project ?? GLOBAL),
      },
      replace: true,
    });

  return (
    <>
      <PageHeader
        icon={<DsIcon name="controller" />}
        title={t("agents.title")}
        meta={t("agents.meta")}
        actions={
          <Select
            value={scope ?? "global"}
            onValueChange={(v) => go({ project: v === "global" ? null : v })}
          >
            <SelectTrigger size="sm" className="w-[min(12rem,42vw)] max-w-48 sm:w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="global">{t("agents.globalOnly")}</SelectItem>
              {projects.map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
      <div className="flex min-h-0 flex-1 flex-col" data-testid="agents-page">
        <div
          className="flex shrink-0 items-center gap-0.5 border-b border-line px-4 scroll-thin max-md:overflow-x-auto sm:px-6"
          data-testid="agents-tab-strip"
        >
          {AGENT_TABS.map((item) => {
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                ref={active ? revealTab : undefined}
                type="button"
                aria-current={active ? "page" : undefined}
                onClick={() => go({ tab: item.id })}
                style={active ? { boxShadow: "inset 0 -2px 0 var(--ember)" } : undefined}
                className={cn(
                  "shrink-0 px-3.5 py-2.5 text-[length:var(--t-ui)] whitespace-nowrap transition-colors hover:text-fg",
                  active ? "font-semibold text-fg" : "font-normal text-fg3",
                )}
              >
                {t(`agents.tab.${item.id}`)}
              </button>
            );
          })}
        </div>
        <div className="flex min-h-0 flex-1 flex-col px-4 pt-4 pb-6 sm:px-6">
          {tab === "memory" && <MemoryEditor projectId={scope} />}
          {tab === "skills" && <SkillsView projectId={scope} />}
          {tab === "subagents" && <SubagentsView projectId={scope} />}
          {tab === "mcp" && (
            <div className="min-h-0 flex-1 overflow-y-auto pb-12 scroll-pb-12 scroll-thin">
              <div className="mx-auto flex max-w-4xl flex-col gap-4">
                <div className="flex items-center gap-2 border-b border-line pb-2">
                  <button
                    type="button"
                    data-testid="agents-mcp-subtab-marketplace"
                    onClick={() => setMcpSubTab("marketplace")}
                    className={cn(
                      "chip cursor-pointer",
                      mcpSubTab === "marketplace"
                        ? "border-fg/30 bg-s3 font-semibold text-fg"
                        : "bg-s2 text-fg3",
                    )}
                  >
                    {t("agents.mcp.subtab.marketplace")}
                  </button>
                  <button
                    type="button"
                    data-testid="agents-mcp-subtab-manual"
                    onClick={() => setMcpSubTab("manual")}
                    className={cn(
                      "chip cursor-pointer",
                      mcpSubTab === "manual"
                        ? "border-fg/30 bg-s3 font-semibold text-fg"
                        : "bg-s2 text-fg3",
                    )}
                  >
                    {t("agents.mcp.subtab.manual")}
                  </button>
                </div>
                {mcpSubTab === "marketplace" ? (
                  <McpMarketplaceView
                    projectId={scope}
                    onManageChannels={() => void navigate({ to: "/channels" })}
                  />
                ) : (
                  <McpServers projectId={scope} />
                )}
              </div>
            </div>
          )}
          {tab === "hooks" && (
            <div className="min-h-0 flex-1 overflow-y-auto pb-12 scroll-pb-12 scroll-thin">
              <div className="mx-auto max-w-4xl">
                <HooksList projectId={scope} />
              </div>
            </div>
          )}
        </div>
        <footer className="flex h-7 shrink-0 items-center border-t border-line bg-s1 px-4 font-mono text-3xs text-fg4 sm:px-6">
          {t("agents.footer")}
        </footer>
      </div>
    </>
  );
}
