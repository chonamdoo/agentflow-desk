import {
  type AgentConfigDiff,
  type AgentConfigFile,
  type AgentConfigFileContent,
  type AgentConfigFileLocator,
  isUnifiedInstructionsFile,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, RotateCcw, Save, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { CodeEditor } from "@/components/on-demand";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiRequestError, useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { PatchDialog } from "./patch-dialog";

export const locatorOf = (f: AgentConfigFileLocator): AgentConfigFileLocator => ({
  root: f.root,
  projectId: f.projectId,
  path: f.path,
});

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

const DYNAMIC_CONFIG_KINDS = new Set<AgentConfigFile["kind"]>([
  "skill",
  "subagent",
  "rule",
  "auto_memory",
]);

export interface ConfigFileEdit {
  readonly draft: string;
  readonly baseContent: string;
  readonly baseSha256: string | null;
}

/**
 * Edit one native agent-config file in place (§12.4): CodeMirror, a server-side diff preview
 * before every write, optimistic concurrency on the file's hash, and delete with a backup.
 * Below `md` the toolbar wraps: Back and the path, then the actions.
 */
export function ConfigFileEditor({
  authScope,
  file,
  edit: localEdit,
  onEdit: setLocalEdit,
  placeholder,
  onChanged,
  onDeleted,
  hidden,
  onBack,
}: {
  authScope: string;
  file: AgentConfigFile;
  edit: ConfigFileEdit | null;
  onEdit: (next: (prev: ConfigFileEdit | null) => ConfigFileEdit | null) => void;
  placeholder?: string;
  /** Called after a save or delete so lists can refresh. */
  onChanged: () => void;
  onDeleted?: (file: AgentConfigFile) => void;
  /** Kept mounted but not shown (a phone showing the file list), so the draft survives. */
  hidden?: boolean;
  /** Adds a Back button that returns to the file list (phones). */
  onBack?: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const locator = locatorOf(file);
  const key = ["agent-config-file", locator.root, locator.projectId ?? "", locator.path, authScope];
  const isDynamicPath = DYNAMIC_CONFIG_KINDS.has(file.kind);
  const [deleted, setDeleted] = useState(false);
  const content = useQuery({
    queryKey: key,
    queryFn: () => client.agentConfig.read(locator),
    enabled: !(isDynamicPath && deleted),
  });
  const [reloadNonce, setReloadNonce] = useState(0);
  const [review, setReview] = useState(false);
  const [diff, setDiff] = useState<AgentConfigDiff | undefined>();
  const [diffError, setDiffError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const draft = localEdit ? localEdit.draft : (content.data?.content ?? "");
  const expectedSha256 = localEdit ? localEdit.baseSha256 : (content.data?.sha256 ?? null);
  const diskChangedWhileDirty = Boolean(
    localEdit &&
      content.data &&
      (content.data.content !== localEdit.baseContent ||
        content.data.sha256 !== localEdit.baseSha256),
  );
  const setDraft = (nextDraft: string) => {
    const loaded = content.data;
    if (!loaded) return;
    setLocalEdit((prev) => {
      if (!prev) {
        if (nextDraft === loaded.content) return null;
        return {
          draft: nextDraft,
          baseContent: loaded.content,
          baseSha256: loaded.sha256,
        };
      }
      if (nextDraft === loaded.content && prev.baseSha256 === loaded.sha256) {
        return null;
      }
      return {
        ...prev,
        draft: nextDraft,
      };
    });
  };
  const adoptLatest = () => {
    setLocalEdit(() => null);
    setReloadNonce((n) => n + 1);
  };
  const docKey = `${file.absolutePath}-${content.data?.sha256 ?? ""}-${reloadNonce}`;
  const stableDocKeyRef = useRef(docKey);
  if (!localEdit) stableDocKeyRef.current = docKey;
  const dirty = content.data !== undefined && draft !== content.data.content;

  const openReview = async () => {
    setDiff(undefined);
    setDiffError(null);
    setReview(true);
    try {
      setDiff(await client.agentConfig.diff({ ...locator, content: draft }));
    } catch (e) {
      setDiffError(errorText(e));
    }
  };

  const save = useMutation({
    mutationFn: (sent: { content: string; expectedSha256: string | null }) =>
      client.agentConfig.write({ ...locator, ...sent }),
    onSuccess: (res, sent) => {
      const updatedFile: AgentConfigFileContent = res.file ?? {
        ...locator,
        absolutePath: content.data?.absolutePath ?? file.absolutePath,
        exists: true,
        content: sent.content,
        sha256: "sha256" in res ? res.sha256 : null,
      };
      queryClient.setQueryData(key, updatedFile);
      setLocalEdit((prev) =>
        prev && prev.draft !== sent.content
          ? {
              draft: prev.draft,
              baseContent: updatedFile.content,
              baseSha256: updatedFile.sha256,
            }
          : null,
      );
      setReview(false);
      onChanged();
      toast.success(`Saved ${file.name}`, {
        description: res.backupPath ? `Backup: ${res.backupPath}` : "New file created",
      });
    },
    onError: (e) => {
      if (e instanceof ApiRequestError && e.code === "file_changed") {
        setReview(false);
        toast.error("The file changed on disk", {
          description: "Reload it to see the latest version; your draft is kept until you do.",
          action: {
            label: "Reload",
            onClick: () => {
              void content.refetch().then(() => {
                adoptLatest();
              });
            },
          },
        });
      } else toast.error("Not saved", { description: errorText(e) });
    },
  });

  const remove = useMutation({
    mutationFn: () => client.agentConfig.remove(locator, { folder: file.kind === "skill" }),
    onSuccess: (res) => {
      setConfirmDelete(false);
      setLocalEdit(() => null);
      if (isDynamicPath) {
        setDeleted(true);
        void queryClient.cancelQueries({ queryKey: key, exact: true });
        onDeleted?.(file);
      } else {
        void content.refetch();
      }
      onChanged();
      toast.success(`Deleted ${file.name}`, {
        description: res.backupPath ? `Backup: ${res.backupPath}` : undefined,
      });
    },
    onError: (e) => toast.error("Not deleted", { description: errorText(e) }),
  });

  const exists = content.data?.exists ?? file.exists;
  const isUnifiedInstructions = isUnifiedInstructionsFile(file);
  const showEmptyInstructionsHint =
    isUnifiedInstructions && Boolean(content.data) && !exists && draft.trim() === "";
  const effectivePlaceholder =
    placeholder ??
    (isUnifiedInstructions
      ? t("agents.instructions.emptyPlaceholder")
      : "Write instructions every session should follow…");
  return (
    <div hidden={hidden} className="flex min-w-0 flex-1 flex-col" data-testid="config-file-editor">
      <div className="flex min-h-12 shrink-0 flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-line bg-s1 px-4 py-1.5 max-md:h-auto max-md:px-2">
        {onBack && (
          <Button
            size="icon-sm"
            variant="ghost"
            onClick={onBack}
            aria-label="Back to files"
            title="Back to files"
          >
            <ArrowLeft />
          </Button>
        )}
        <code
          className="truncate font-mono text-2xs text-fg3 max-md:min-w-0 max-md:flex-1 max-md:break-all max-md:whitespace-normal"
          title={file.absolutePath}
        >
          {file.absolutePath}
        </code>
        {!exists && (
          <span
            className="chip shrink-0 px-2 py-0.5 font-mono text-3xs"
            data-testid={isUnifiedInstructions ? "instructions-empty-badge" : undefined}
          >
            {isUnifiedInstructions ? t("agents.instructions.emptyBadge") : "new file"}
          </span>
        )}
        {dirty && (
          <span
            className="size-1.5 shrink-0 rounded-full bg-[var(--needs)]"
            title="Unsaved changes"
          />
        )}
        <span aria-hidden className="hidden max-md:block max-md:basis-full" />
        <span className="ml-auto shrink-0 font-mono text-3xs text-fg4">
          {file.modifiedAt ? t("time.edited", { ago: ago(file.modifiedAt, lang) }) : ""}
        </span>
        <Button
          size="xs"
          variant="outline"
          disabled={!dirty && !diskChangedWhileDirty}
          onClick={adoptLatest}
        >
          <RotateCcw /> Revert
        </Button>
        {exists && (
          <Button
            size="xs"
            variant="outline"
            className="pointer-coarse:min-w-10"
            onClick={() => setConfirmDelete(true)}
            aria-label={`Delete ${file.name}`}
          >
            <Trash2 />
          </Button>
        )}
        <Button
          size="xs"
          disabled={!dirty}
          onClick={() => void openReview()}
          className="border-0 bg-action text-action-ink hover:opacity-90"
        >
          <Save /> Review & save
        </Button>
      </div>
      {diskChangedWhileDirty && content.data && (
        <div
          role="status"
          data-testid="config-file-disk-updated"
          className="flex shrink-0 flex-wrap items-center justify-between gap-(--s2u) border-b border-line bg-s1 px-(--s4u) py-(--s2u) text-2xs text-fg2"
        >
          <span>디스크의 스킬 본문이 동기화로 갱신되었습니다. 미저장 초안은 보존 중입니다.</span>
          <Button
            size="xs"
            variant="outline"
            data-testid="config-file-reload-latest-btn"
            onClick={adoptLatest}
          >
            최신 본문 불러오기
          </Button>
        </div>
      )}
      {showEmptyInstructionsHint && (
        <div
          data-testid="instructions-empty-hint"
          className="shrink-0 border-b border-line bg-s1/60 px-4 py-2 text-2xs leading-relaxed text-fg3"
        >
          {t("agents.instructions.emptyHint")}
        </div>
      )}
      <div className="min-h-0 flex-1 bg-sunk p-3">
        <div className="term h-full overflow-hidden p-0">
          {content.data ? (
            <CodeEditor
              docKey={stableDocKeyRef.current}
              path={file.path}
              value={draft}
              onChange={setDraft}
              onSave={() => dirty && void openReview()}
              placeholder={effectivePlaceholder}
            />
          ) : content.error ? (
            <p className="p-5 text-xs text-[var(--failed)]">{errorText(content.error)}</p>
          ) : (
            <div className="space-y-2 p-5">
              {[0, 1, 2].map((i) => (
                <Skeleton key={i} className="h-4" style={{ width: `${70 - i * 15}%` }} />
              ))}
            </div>
          )}
        </div>
      </div>
      <PatchDialog
        open={review}
        onOpenChange={setReview}
        title={`Review changes to ${file.name}`}
        diff={diff}
        error={diffError}
        onConfirm={() => save.mutate({ content: draft, expectedSha256 })}
        saving={save.isPending}
      />
      <AlertDialog open={confirmDelete} onOpenChange={setConfirmDelete}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete {file.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              {file.kind === "skill" ? "The whole skill folder is removed" : "The file is removed"}{" "}
              from <code className="font-mono text-2xs">{file.absolutePath}</code>. A backup copy is
              kept in Nara's backups folder.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("ambient.cancel")}</AlertDialogCancel>
            <AlertDialogAction onClick={() => remove.mutate()}>
              {t("common.delete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
