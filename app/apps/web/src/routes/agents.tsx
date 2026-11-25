import { useNavigate } from "@tanstack/react-router";
import { SlidersHorizontal } from "lucide-react";
import { HooksList } from "@/components/agents/hooks-list";
import { McpServers } from "@/components/agents/mcp-servers";
import { MemoryEditor, SkillsView, SubagentsView } from "@/components/agents/memory-editor";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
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
        icon={<SlidersHorizontal />}
        title="Agent configuration"
        meta="Native files are the source of truth — edits show up in the CLI too"
        actions={
          <Select
            value={scope ?? "global"}
            onValueChange={(v) => go({ project: v === "global" ? null : v })}
          >
            <SelectTrigger size="sm" className="w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="global">Global only</SelectItem>
              {projects.map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
      <div className="flex min-h-0 flex-1 flex-col">
        <div className="flex shrink-0 items-center gap-0.5 border-b border-[var(--line,var(--border))] px-4 scroll-thin max-md:overflow-x-auto sm:px-6">
          {AGENT_TABS.map((t) => {
            const active = tab === t.id;
            return (
              <button
                key={t.id}
                ref={active ? revealTab : undefined}
                type="button"
                aria-current={active ? "page" : undefined}
                onClick={() => go({ tab: t.id })}
                style={
                  active ? { boxShadow: "inset 0 -2px 0 var(--ember, var(--primary))" } : undefined
                }
                className={cn(
                  "shrink-0 px-3.5 py-2.5 text-[12.5px] whitespace-nowrap transition-colors hover:text-foreground",
                  active ? "font-semibold text-foreground" : "font-normal text-muted-foreground",
                )}
              >
                {t.label}
              </button>
            );
          })}
        </div>
        <div className="flex min-h-0 flex-1 flex-col px-4 pt-4 pb-4 sm:px-6">
          {tab === "memory" && <MemoryEditor projectId={scope} />}
          {tab === "skills" && <SkillsView projectId={scope} />}
          {tab === "subagents" && <SubagentsView projectId={scope} />}
          {tab === "mcp" && (
            <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
              <div className="mx-auto max-w-4xl">
                <McpServers projectId={scope} />
              </div>
            </div>
          )}
          {tab === "hooks" && (
            <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
              <div className="mx-auto max-w-4xl">
                <HooksList projectId={scope} />
              </div>
            </div>
          )}
        </div>
        <footer className="flex h-7 shrink-0 items-center border-t border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-4 font-mono text-[10px] text-muted-foreground sm:px-6">
          네이티브 파일을 그 자리에서 고칩니다 · 저장 전 Diff, 덮어쓰기 전 백업
        </footer>
      </div>
    </>
  );
}
