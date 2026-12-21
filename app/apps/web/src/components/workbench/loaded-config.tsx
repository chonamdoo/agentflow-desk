import type {
  AgentConfigFile,
  AgentConfigScope,
  AgentSkill,
  McpServerLiveState,
  ResponseStylePreset,
  Session,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Bot, FileText, Plug, Sparkles, Webhook } from "lucide-react";
import type { ReactNode } from "react";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { type McpRow, mcpRows, mcpStateDot, mcpStatusSupported } from "@/lib/mcp-status";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { hookNotices, hookRows, type LoadedRow, type TranslateFn } from "./loaded-hooks";

const RESPONSE_STYLE_PATH = "settings.json#responseStyle";

const SCOPE_KEYS: Record<AgentConfigScope, MessageKey> = {
  user: "details.loaded.scope.user",
  project: "details.loaded.scope.project",
  local: "details.loaded.scope.local",
};

const MCP_STATE_KEYS: Record<McpServerLiveState, MessageKey> = {
  connected: "details.loaded.mcpState.connected",
  starting: "details.loaded.mcpState.starting",
  failed: "details.loaded.mcpState.failed",
  needs_sign_in: "details.loaded.mcpState.needs_sign_in",
  disabled: "details.loaded.mcpState.disabled",
};

type ActiveResponseStylePreset = Exclude<ResponseStylePreset, "none">;

const RESPONSE_STYLE_PRESET_KEYS: Record<ActiveResponseStylePreset, MessageKey> = {
  default: "settings.responseStyle.preset.default.label",
  concise: "settings.responseStyle.preset.concise.label",
  friendly: "settings.responseStyle.preset.friendly.label",
  custom: "settings.responseStyle.preset.custom.label",
};

function isResponseStyleFile(file: AgentConfigFile): boolean {
  return (
    file.root === "agentflow" &&
    file.provider === "all" &&
    file.scope === "user" &&
    file.kind === "instructions" &&
    file.role === "response_style" &&
    file.path === RESPONSE_STYLE_PATH &&
    !file.projectId
  );
}

function resolveResponseStylePreset(
  file: Pick<AgentConfigFile, "isDefault">,
  snapshotPreset?: ResponseStylePreset,
): ActiveResponseStylePreset | undefined {
  if (snapshotPreset === "custom") {
    return file.isDefault === true ? undefined : "custom";
  }
  if (
    snapshotPreset === "default" ||
    snapshotPreset === "concise" ||
    snapshotPreset === "friendly"
  ) {
    return file.isDefault === false ? undefined : snapshotPreset;
  }
  if (snapshotPreset === "none") {
    return undefined;
  }
  return file.isDefault === false ? "custom" : undefined;
}

function fileRow(f: AgentConfigFile, t: TranslateFn): LoadedRow {
  const scope = t(SCOPE_KEYS[f.scope]);
  const detail = f.onDemand ? `${scope} · ${t("details.loaded.onDemand")}` : scope;
  return {
    key: `${f.root}:${f.projectId ?? ""}:${f.path}:${f.absolutePath}`,
    label: f.kind === "skill" || f.kind === "subagent" ? f.name : f.path,
    detail,
    title: f.absolutePath,
  };
}

function memoryFileRow(
  f: AgentConfigFile,
  t: TranslateFn,
  responseStylePreset?: ResponseStylePreset,
): LoadedRow {
  const base = fileRow(f, t);
  if (!isResponseStyleFile(f)) return base;
  const preset = resolveResponseStylePreset(f, responseStylePreset);
  const label = preset
    ? t("details.loaded.responseStyleName", {
        title: t("settings.responseStyle.title"),
        preset: t(RESPONSE_STYLE_PRESET_KEYS[preset]),
      })
    : t("settings.responseStyle.title");
  const title = f.absolutePath.includes(f.path) ? f.absolutePath : `${f.absolutePath}\n${f.path}`;
  return {
    ...base,
    label,
    plainLabel: true,
    sub: f.path,
    title,
  };
}

function skillStateText(
  s: Pick<AgentSkill, "enabled" | "visibility">,
  t: TranslateFn,
): string | null {
  if (!s.enabled) return t("details.loaded.skillState.off");
  if (s.visibility === "name-only") return t("details.loaded.skillState.nameOnly");
  if (s.visibility === "user-invocable-only") return t("details.loaded.skillState.userOnly");
  return null;
}

function skillStateTooltip(
  s: Pick<AgentSkill, "enabled" | "visibility" | "setIn">,
  t: TranslateFn,
): string {
  const state = !s.enabled
    ? t("details.loaded.skillTitle.off")
    : s.visibility === "name-only"
      ? t("details.loaded.skillTitle.nameOnly")
      : s.visibility === "user-invocable-only"
        ? t("details.loaded.skillTitle.userOnly")
        : t("details.loaded.skillTitle.on");
  return s.setIn ? t("details.loaded.skillTitle.setIn", { state, path: s.setIn }) : state;
}

function skillRow(s: AgentSkill, t: TranslateFn): LoadedRow {
  const scope = t(SCOPE_KEYS[s.scope]);
  const state = skillStateText(s, t);
  return {
    ...fileRow(s.file, t),
    label: s.name,
    detail: state ? `${scope} · ${state}` : scope,
    title: `${s.file.absolutePath}\n${skillStateTooltip(s, t)}`,
    dim: !s.enabled,
  };
}

function mcpScopeLabel(scope: string | undefined, t: TranslateFn): string | undefined {
  if (!scope) return undefined;
  if (scope === "built in") return t("details.loaded.scope.builtIn");
  if (scope === "user" || scope === "project" || scope === "local") {
    return t(SCOPE_KEYS[scope]);
  }
  return scope;
}

function mcpRowTooltip(row: McpRow, t: TranslateFn): string | undefined {
  const lines = [
    row.file,
    row.live && !row.file ? t("details.loaded.mcpReportedOnly") : undefined,
    row.live?.error,
  ].filter(Boolean);
  return lines.length > 0 ? lines.join("\n") : undefined;
}

function mcpRow(m: McpRow, t: TranslateFn): LoadedRow {
  const detail = mcpScopeLabel(m.scope, t);
  const title = mcpRowTooltip(m, t);
  return {
    key: m.key,
    label: m.name,
    ...(detail ? { detail } : {}),
    ...(title ? { title } : {}),
    ...(m.live
      ? {
          state: {
            label: t(MCP_STATE_KEYS[m.live.state]),
            dot: mcpStateDot[m.live.state],
          },
        }
      : {}),
  };
}

export function LoadedConfig({ session }: { session: Session }) {
  const { t } = useI18n();
  const client = useClient();
  const sessionId = session.id;
  const loaded = useQuery({
    queryKey: ["agent-config-loaded", sessionId],
    queryFn: () => client.agentConfig.loaded(sessionId),
  });
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const responseStylePreset = useSnapshotData((s) => s.settings.responseStyle.preset, undefined);
  const live = mcpStatusSupported(provider) ? session.mcpServers : null;
  const d = loaded.data;
  const project = session.projectId ?? "global";
  const hookRuns = provider?.capabilities.hookRuns === true;
  return (
    <section className="space-y-2" data-testid="loaded-config">
      <div className="flex items-baseline justify-between">
        <h3 className="text-2xs font-medium tracking-wider text-muted-foreground uppercase">
          {t("details.loaded.title")}
        </h3>
        <Link
          to="/agents"
          search={{ tab: "memory", project }}
          className="text-3xs text-muted-foreground hover:text-foreground"
        >
          {t("details.loaded.viewConfig")}
        </Link>
      </div>
      {loaded.error && (
        <p className="text-2xs text-status-failed">{(loaded.error as Error).message}</p>
      )}
      {d && (
        <p className="truncate font-mono text-3xs text-muted-foreground" title={d.cwd}>
          {t("details.loaded.sourceCwd", { provider: d.provider, cwd: d.cwd })}
        </p>
      )}
      <LoadedList
        icon={<FileText />}
        title={t("agents.tab.memory")}
        loading={loaded.isLoading}
        rows={(d?.memory ?? []).map((f) => memoryFileRow(f, t, responseStylePreset))}
        testId="loaded-memory"
      />
      <LoadedList
        icon={<Sparkles />}
        title={t("agents.tab.skills")}
        loading={loaded.isLoading}
        rows={(d?.skills ?? []).map((s) => skillRow(s, t))}
        testId="loaded-skills"
        action={
          <Link
            to="/agents"
            search={{ tab: "skills", project }}
            className="text-3xs hover:text-foreground"
          >
            {t("details.loaded.viewSkills")}
          </Link>
        }
      />
      <LoadedList
        icon={<Bot />}
        title={t("agents.tab.subagents")}
        loading={loaded.isLoading}
        rows={(d?.subagents ?? []).map((f) => fileRow(f, t))}
        testId="loaded-subagents"
      />
      <LoadedList
        icon={<Plug />}
        title={t("agents.tab.mcp")}
        loading={loaded.isLoading}
        rows={mcpRows(d?.mcpServers ?? [], live).map((m) => mcpRow(m, t))}
        testId="loaded-mcp"
      />
      {d?.hooks && (
        <LoadedList
          icon={<Webhook />}
          title={t("agents.tab.hooks")}
          loading={false}
          rows={hookRows(d.hooks, t)}
          notices={hookNotices(d.hooks, t)}
          hint={hookRuns ? t("details.loaded.hooksHint") : undefined}
          testId="loaded-hooks"
          action={
            <Link
              to="/agents"
              search={{ tab: "hooks", project }}
              className="text-3xs hover:text-foreground"
            >
              {t("details.loaded.viewHooks")}
            </Link>
          }
        />
      )}
    </section>
  );
}

function LoadedList({
  icon,
  title,
  rows,
  loading,
  notices,
  hint,
  action,
  testId,
}: {
  icon: ReactNode;
  title: string;
  rows: LoadedRow[];
  loading: boolean;
  notices?: ReactNode;
  hint?: string;
  action?: ReactNode;
  testId?: string;
}) {
  const { t } = useI18n();
  return (
    <div className="rounded-lg border border-border" data-testid={testId}>
      <div className="flex items-center gap-2 border-b border-border px-3 py-1.5 text-2xs text-muted-foreground [&_svg]:size-3.5">
        {icon} {title}
        <span className="ml-auto flex items-baseline gap-2">
          {action}
          <span className="tabular-nums">{loading ? "…" : rows.length}</span>
        </span>
      </div>
      {notices}
      <div className="px-3 py-1.5">
        {!loading && rows.length === 0 && (
          <div className="py-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
            {t("details.loaded.none")}
          </div>
        )}
        {rows.map((r) => (
          <div key={r.key} className={cn("py-0.5", r.dim && "opacity-50")} title={r.title}>
            <div className="flex items-baseline gap-2">
              <span
                className={cn(
                  "min-w-0 flex-1 truncate text-[length:var(--t-2xs)] text-foreground/80",
                  !r.plainLabel && "font-mono",
                )}
              >
                {r.label}
              </span>
              {r.detail && (
                <span className="shrink-0 text-3xs text-muted-foreground">{r.detail}</span>
              )}
              {r.state && (
                <span
                  className="inline-flex shrink-0 items-center gap-1 text-3xs text-muted-foreground"
                  data-testid="mcp-state"
                >
                  <span className={cn("size-1.5 rounded-full", r.state.dot)} />
                  {r.state.label}
                </span>
              )}
            </div>
            {r.sub && (
              <div className="truncate font-mono text-3xs text-muted-foreground">{r.sub}</div>
            )}
          </div>
        ))}
      </div>
      {hint && (
        <div className="border-t border-border px-3 py-1 text-3xs text-muted-foreground">
          {hint}
        </div>
      )}
    </div>
  );
}
