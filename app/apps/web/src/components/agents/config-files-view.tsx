import {
  type AgentConfigFile,
  type AgentConfigKind,
  type AgentConfigListResponse,
  agentConfigFeatures,
  isUnifiedInstructionsFile,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FilePlus2, FileText, FolderOpen, Plus } from "lucide-react";
import { type ReactNode, useState } from "react";
import { EmptyState, ProviderMark } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { providerName } from "./agent-config-labels";
import { CLI_GUIDES_KEY, CliGuides } from "./cli-guides";
import { type ConfigFileEdit, ConfigFileEditor } from "./config-file-editor";
import type { NewConfigKind } from "./config-templates";
import { NewConfigFileDialog } from "./new-config-file-dialog";

const scopeOrder = { user: 0, project: 1, local: 2 };
const scopeTone = { user: "text-chart-2", project: "text-primary", local: "text-chart-4" };
const scopeLabel = { user: "user", project: "project", local: "local" };

export const fileKey = (f: Pick<AgentConfigFile, "root" | "projectId" | "path">) =>
  `${f.root}:${f.projectId ?? ""}:${f.path}`;

/** Extras a tab adds to a file's row (the Skills tab's switch). */
export interface RowAddon {
  /** Shown dimmed (a skill that is switched off). */
  muted?: boolean;
  /** Under the scope label. */
  chip?: ReactNode;
  /** A control at the row's end, outside its select button. */
  end?: ReactNode;
}

export function useAgentConfigAuthScope() {
  const epoch = useComposerDraftAuthEpoch();
  const auth = useConnectionStore((s) => s.auth);
  const host = useConnectionStore((s) => s.hostInstanceId);
  const account = useConnectionStore((s) => s.accountScope);
  const verified = useConnectionStore((s) => s.draftScope);
  const checking = useConnectionStore((s) => s.checkingDrafts);
  const identity = JSON.stringify([epoch, account, verified]);
  return {
    unauthorized: auth === "unauthorized",
    checking,
    identity,
    authScope: JSON.stringify([identity, host, checking]),
  };
}

export function agentConfigFilesQueryKey(projectId: string | null, authScope: string) {
  return ["agent-config-files", projectId, authScope] as const;
}

/** The agent-config file list for a project (or the user's home only), shared by the tabs. */
export function useAgentConfigFiles(projectId: string | null) {
  const client = useClient();
  const { unauthorized, authScope, checking, identity } = useAgentConfigAuthScope();
  const [editorScope, setEditorScope] = useState(identity);
  if (!checking && identity !== editorScope) setEditorScope(identity);
  const files = useQuery({
    queryKey: agentConfigFilesQueryKey(projectId, authScope),
    queryFn: () => client.agentConfig.list({ projectId: projectId ?? undefined }),
    enabled: !unauthorized && !checking,
  });
  return { files, authScope, editorScope, checking };
}

/**
 * Master-detail view of native agent-config files of some kinds (§12.4): grouped by provider,
 * edited in place with a diff preview. `create` adds a "New" button for skills or subagents;
 * `rowAddon` adds a control to rows, and `onFilesChanged` runs after a file is written,
 * created or deleted here. On phones (§13) the list and the open file take turns at full
 * width: picking a file opens it, and Back returns to the list.
 */
export function ConfigFilesView(props: ConfigFilesProps) {
  const query = useAgentConfigFiles(props.projectId);
  return <ConfigFilesPanel key={query.editorScope} {...props} {...query} />;
}

interface ConfigFilesProps {
  projectId: string | null;
  kinds: AgentConfigKind[];
  create?: NewConfigKind;
  placeholder?: string;
  emptyText: string;
  selectOnClickOnly?: boolean;
  selectPrompt?: string;
  addonsPending?: boolean;
  rowAddon?: (file: AgentConfigFile) => RowAddon | undefined;
  onFilesChanged?: () => void;
  hideQueryError?: boolean;
}

export function ConfigFilesPanel({
  files,
  authScope,
  checking,
  projectId,
  kinds,
  create,
  placeholder,
  emptyText,
  selectOnClickOnly = false,
  selectPrompt,
  addonsPending = false,
  rowAddon,
  onFilesChanged,
  hideQueryError = false,
}: ConfigFilesProps & ReturnType<typeof useAgentConfigFiles>) {
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const refresh = () => {
    void files.refetch();
    onFilesChanged?.();
  };
  const changed = () => {
    refresh();
    void queryClient.invalidateQueries({ queryKey: CLI_GUIDES_KEY });
  };
  const [prevProjectId, setPrevProjectId] = useState(projectId);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [fileOpen, setFileOpen] = useState(false);
  const [edits, setEdits] = useState<Readonly<Record<string, ConfigFileEdit | null>>>({});
  const edit = (key: string, next: (prev: ConfigFileEdit | null) => ConfigFileEdit | null) =>
    setEdits((all) => ({ ...all, [key]: next(all[key] ?? null) }));
  if (prevProjectId !== projectId) {
    setPrevProjectId(projectId);
    setSelectedKey(null);
    setFileOpen(false);
  }
  const [creating, setCreating] = useState(false);
  const { phone } = useViewport();
  const open = (key: string) => {
    setSelectedKey(key);
    setFileOpen(true);
  };
  const closeFile = () => {
    setFileOpen(false);
  };
  const deleted = (deletedFile: AgentConfigFile) => {
    const targetKey = fileKey(deletedFile);
    queryClient.setQueryData<AgentConfigListResponse>(
      agentConfigFilesQueryKey(projectId, authScope),
      (prev) =>
        prev ? { ...prev, files: prev.files.filter((f) => fileKey(f) !== targetKey) } : prev,
    );
    void queryClient.invalidateQueries({ queryKey: CLI_GUIDES_KEY });
    setSelectedKey(null);
    setFileOpen(false);
  };
  const list = (files.data?.files ?? [])
    .filter(
      (f) => kinds.includes(f.kind) || (kinds.includes("memory") && isUnifiedInstructionsFile(f)),
    )
    .sort((a, b) => scopeOrder[a.scope] - scopeOrder[b.scope] || a.path.localeCompare(b.path));
  const unifiedGroup = list.filter((f) => f.provider === "all" || isUnifiedInstructionsFile(f));
  const unifiedKeys = new Set(unifiedGroup.map(fileKey));
  const providers = useSnapshotData((s) => s.providers, undefined) ?? [];
  const newFileDialog = create && (
    <NewConfigFileDialog
      kind={create}
      projectId={projectId}
      open={creating && !checking}
      onOpenChange={setCreating}
      onCreated={(created) => {
        open(fileKey(created));
        changed();
      }}
    />
  );
  if (checking) {
    return (
      <div className="card flex min-h-0 flex-1 items-center justify-center">
        {newFileDialog}
        <span role="status">{t("hostReconnect.checking")}</span>
      </div>
    );
  }
  const providerIds = [
    ...new Set([
      ...(providers.length > 0 ? providers.map((p) => p.id) : Object.keys(agentConfigFeatures)),
      ...list.filter((f) => !unifiedKeys.has(fileKey(f))).map((f) => f.provider),
    ]),
  ];
  const current = selectOnClickOnly
    ? (list.find((f) => fileKey(f) === selectedKey) ?? null)
    : (list.find((f) => fileKey(f) === selectedKey) ??
      unifiedGroup[0] ??
      list.find((f) => f.exists) ??
      list[0] ??
      null);
  const showList = !phone || !fileOpen || !current;
  const showFile = !phone || !showList;
  const resolveAddon = (file: AgentConfigFile) => (addonsPending ? undefined : rowAddon?.(file));

  return (
    <div className="card flex min-h-0 flex-1 overflow-hidden">
      {newFileDialog}
      <aside
        hidden={!showList}
        className={cn(
          "flex flex-col bg-sunk",
          phone ? "min-w-0 flex-1" : "w-64 shrink-0 border-r border-line lg:w-80",
        )}
      >
        {create && (
          <div className="flex items-center justify-between gap-2 border-b border-line px-3.5 py-2.5">
            <span className="caps text-3xs font-bold text-fg4">
              {create === "skill" ? "Skills" : "Subagents"}
            </span>
            <Button size="sm" variant="outline" onClick={() => setCreating(true)}>
              <Plus /> New {create === "skill" ? "skill" : "subagent"}
            </Button>
          </div>
        )}
        {!phone && kinds.includes("memory") && (
          <CliGuides
            onSynced={() => {
              refresh();
              void queryClient.invalidateQueries({ queryKey: ["agent-config-file"] });
            }}
          />
        )}
        <div className="min-h-0 flex-1 overflow-y-auto p-3 scroll-thin">
          {files.isLoading && (
            <div className="space-y-2 p-2">
              {[0, 1, 2, 3].map((i) => (
                <Skeleton key={i} className="h-8" />
              ))}
            </div>
          )}
          {!hideQueryError && files.error && (
            <p
              role="alert"
              data-testid="config-files-error"
              className="p-(--s2u) text-xs text-[var(--failed)]"
            >
              {(files.error as Error).message}
            </p>
          )}
          {unifiedGroup.length > 0 && (
            <div className="mb-4 last:mb-0" data-testid="config-group-common">
              <div className="caps flex items-center gap-2 px-2 pb-1.5 text-3xs font-bold text-fg4">
                <FileText className="size-3.5" /> {t("agents.commonGroup")}
              </div>
              <div className="lst">
                {unifiedGroup.map((f) => (
                  <FileRow
                    key={fileKey(f)}
                    file={f}
                    active={current ? fileKey(current) === fileKey(f) : false}
                    onSelect={() => open(fileKey(f))}
                    addon={resolveAddon(f)}
                  />
                ))}
              </div>
            </div>
          )}
          {providerIds.map((id) => {
            const group = list.filter((f) => f.provider === id && !unifiedKeys.has(fileKey(f)));
            if (group.length === 0) return null;
            return (
              <div key={id} className="mb-4 last:mb-0">
                <div className="caps flex items-center gap-2 px-2 pb-1.5 text-3xs font-bold text-fg4">
                  <ProviderMark provider={id} /> {providerName(providers, id)}
                </div>
                <div className="lst">
                  {group.map((f) => (
                    <FileRow
                      key={fileKey(f)}
                      file={f}
                      active={current ? fileKey(current) === fileKey(f) : false}
                      onSelect={() => open(fileKey(f))}
                      addon={resolveAddon(f)}
                    />
                  ))}
                </div>
              </div>
            );
          })}
          {!files.error && files.data && list.length === 0 && Boolean(emptyText) && (
            <p data-testid="config-files-empty" className="p-(--s3u) text-xs text-fg3">
              {emptyText}
            </p>
          )}
          {files.data?.autoMemoryDir && kinds.includes("auto_memory") && (
            <p className="mt-3 flex items-start gap-1.5 px-2 font-mono text-3xs break-all text-fg4">
              <FolderOpen className="mt-px size-3 shrink-0" /> Auto memory:{" "}
              {files.data.autoMemoryDir}
            </p>
          )}
        </div>
      </aside>
      {current ? (
        <ConfigFileEditor
          key={fileKey(current)}
          authScope={authScope}
          file={current}
          edit={edits[fileKey(current)] ?? null}
          onEdit={(next) => edit(fileKey(current), next)}
          placeholder={placeholder}
          onChanged={changed}
          onDeleted={deleted}
          hidden={!showFile}
          onBack={phone ? closeFile : undefined}
        />
      ) : files.error && hideQueryError ? null : files.error ? (
        <div
          hidden={!showFile}
          data-testid="config-files-detail-error"
          className="flex flex-1 items-center justify-center"
        >
          <EmptyState icon={<FileText />} title="Failed to load">
            {(files.error as Error).message}
          </EmptyState>
        </div>
      ) : (
        <div hidden={!showFile} className="flex flex-1 items-center justify-center">
          <EmptyState icon={<FileText />} title="Nothing selected">
            {list.length > 0 && selectPrompt ? selectPrompt : emptyText}
          </EmptyState>
        </div>
      )}
    </div>
  );
}

function FileRow({
  file: f,
  active,
  onSelect,
  addon,
}: {
  file: AgentConfigFile;
  active: boolean;
  onSelect: () => void;
  addon?: RowAddon;
}) {
  const { t } = useI18n();
  const isUnified = isUnifiedInstructionsFile(f);
  const label = f.kind === "skill" || f.kind === "subagent" ? f.name : f.path;
  const subtitle = isUnified
    ? !f.exists
      ? t("agents.instructions.emptyRowDesc")
      : (f.description ?? t("agents.instructions.rowDesc"))
    : (f.description ?? (f.root === "home" ? `~/${f.path}` : f.path));
  return (
    <div
      style={{ gridTemplateColumns: addon?.end ? "minmax(0, 1fr) auto" : "minmax(0, 1fr)" }}
      className={cn("lrow gap-2 p-0 transition-colors hover:bg-s2/65", active && "bg-s2")}
      data-muted={addon?.muted ? "true" : undefined}
    >
      <button
        type="button"
        onClick={onSelect}
        data-config-path={f.path}
        aria-current={active ? "true" : undefined}
        className={cn(
          "flex min-w-0 flex-1 items-start gap-2.5 px-3.5 py-2.5 text-left",
          addon?.muted && "opacity-55",
        )}
      >
        {f.exists ? (
          <FileText className="mt-0.5 size-3.5 shrink-0 text-fg4" />
        ) : (
          <FilePlus2 className="mt-0.5 size-3.5 shrink-0 text-fg4/60" />
        )}
        <span className="min-w-0 flex-1">
          <span className={cn("t-ui block truncate", !f.exists ? "text-fg3" : "text-fg")}>
            {label}
          </span>
          <span className="mt-0.5 block truncate text-3xs text-fg4">{subtitle}</span>
        </span>
        <span className="mt-0.5 flex shrink-0 flex-col items-end gap-0.5 font-mono text-3xs">
          <span className={scopeTone[f.scope]}>{scopeLabel[f.scope]}</span>
          {isUnified && !f.exists && (
            <span className="text-fg4" data-testid="instructions-row-empty">
              {t("agents.instructions.emptyBadge")}
            </span>
          )}
          {f.onDemand && <span className="text-fg4">on demand</span>}
          {f.kind === "auto_memory" && <span className="text-fg4">auto</span>}
          {addon?.chip}
        </span>
      </button>
      {addon?.end && <span className="flex shrink-0 items-center py-2 pr-3">{addon.end}</span>}
    </div>
  );
}
