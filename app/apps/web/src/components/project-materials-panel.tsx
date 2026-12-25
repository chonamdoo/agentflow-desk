import type {
  Project,
  ProjectMaterialItem,
  ProjectMaterialPreviewResponse,
  ProjectMaterialsListResponse,
  UiLanguage,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Eye, FileText, RefreshCw, RotateCcw, Search } from "lucide-react";
import { useCallback, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { ago } from "@/lib/format";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  getStarterCopy,
  hasExistingDraftContent,
  sameAttachmentIds,
} from "@/lib/new-session-starters";
import { isClientDisconnected } from "@/lib/offline-guard";
import {
  type BlockedMaterialSend,
  buildMaterialDraftPrompt,
  classifyMaterialApiError,
  getProjectMaterialsCopy,
  isSameMaterialDraftRef,
  type MaterialDraftRef,
  type MaterialSendErrorKind,
  toMaterialDraftRef,
} from "@/lib/project-materials";
import { useSnapshotData } from "@/lib/queries";
import { useDebouncedValue } from "@/lib/search";
import { cn } from "@/lib/utils";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

interface PendingMaterialChoice {
  readonly projectId: string;
  readonly draftKey: string;
  readonly prompt: string;
  readonly material: MaterialDraftRef;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
}

interface MaterialUndoSnapshot {
  readonly projectId: string;
  readonly draftKey: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
  readonly previousMaterial: MaterialDraftRef | null;
}

function subscribeOnline(onStoreChange: () => void): () => void {
  window.addEventListener("online", onStoreChange);
  window.addEventListener("offline", onStoreChange);
  return () => {
    window.removeEventListener("online", onStoreChange);
    window.removeEventListener("offline", onStoreChange);
  };
}

function getOnlineSnapshot(): boolean {
  return typeof navigator === "undefined" ? true : navigator.onLine !== false;
}

function useBrowserOnline(): boolean {
  return useSyncExternalStore(subscribeOnline, getOnlineSnapshot, () => true);
}

export function ProjectMaterialsPanel({
  project,
  draftKey,
  lang,
  isComposing = false,
  disabled = false,
  selectedMaterial,
  onSelectMaterial,
  testIdPrefix = "project-materials",
  hideWhenEmpty = false,
}: {
  readonly project: Project;
  readonly draftKey: string;
  readonly lang: UiLanguage;
  readonly isComposing?: boolean;
  readonly disabled?: boolean;
  readonly selectedMaterial: MaterialDraftRef | null;
  readonly onSelectMaterial: (material: MaterialDraftRef | null) => void;
  readonly testIdPrefix?: string;
  readonly hideWhenEmpty?: boolean;
}) {
  const client = useClient();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const auth = useConnectionStore((s) => s.auth);
  const draftEpoch = useComposerDraftAuthEpoch();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore((s) => s.accountScope ?? "");
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;
  const materialsSupported =
    Boolean(client.projectMaterials) && isCapabilityAvailable(capabilities, "projects.materials");
  const copy = useMemo(() => getProjectMaterialsCopy(lang), [lang]);
  const starterCopy = useMemo(() => getStarterCopy(lang), [lang]);
  const draft = useComposerStore((s) => getDraft(s, draftKey));

  const [queryText, setQueryText] = useState("");
  const [previewState, setPreviewState] = useState<{
    readonly projectId: string;
    readonly preview: ProjectMaterialPreviewResponse;
  } | null>(null);
  const [previewError, setPreviewError] = useState<{
    readonly projectId: string;
    readonly materialId: string;
    readonly reason: MaterialSendErrorKind;
  } | null>(null);
  const [previewLoadingId, setPreviewLoadingId] = useState<{
    readonly projectId: string;
    readonly materialId: string;
    readonly seq: number;
  } | null>(null);
  const [pendingChoice, setPendingChoice] = useState<PendingMaterialChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<MaterialUndoSnapshot | null>(null);

  const reqSeqRef = useRef(0);
  const closeReasonRef = useRef<"confirm" | "cancel" | null>(null);
  const activeProjectIdRef = useRef(project.id);
  activeProjectIdRef.current = project.id;
  const mountedRef = useRef(false);
  const attachMountRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
  }, []);

  const shouldQuery =
    materialsSupported &&
    !offline &&
    auth !== "unauthorized" &&
    project.archivedAt === null &&
    Boolean(client.projectMaterials);

  const trimmedQuery = queryText.trim();
  const debouncedQuery = useDebouncedValue(trimmedQuery, 200);
  const settledQuery = trimmedQuery === "" ? "" : debouncedQuery;
  const materialsQuery = useQuery({
    queryKey: [
      "project-materials",
      project.id,
      settledQuery,
      draftEpoch,
      hostInstanceId,
      accountScope,
    ] as const,
    enabled: shouldQuery,
    staleTime: 30_000,
    gcTime: 60_000,
    placeholderData: (prev: ProjectMaterialsListResponse | undefined, prevQuery) => {
      const key = prevQuery?.queryKey;
      return key &&
        key[1] === project.id &&
        key[3] === draftEpoch &&
        key[4] === hostInstanceId &&
        key[5] === accountScope
        ? prev
        : undefined;
    },
    retry: false,
    networkMode: "always",
    queryFn: async ({ signal }) => {
      if (!client.projectMaterials) {
        throw new Error("Project materials API unavailable");
      }
      if (settledQuery) {
        return client.projectMaterials.list(project.id, { limit: 20, q: settledQuery }, { signal });
      }
      return client.projectMaterials.list(project.id, { limit: 20 });
    },
  });

  if (!materialsSupported) return null;

  const items = shouldQuery && !materialsQuery.isError ? (materialsQuery.data?.items ?? []) : [];
  const activePreview =
    previewState && previewState.projectId === project.id ? previewState.preview : null;
  const activePreviewError =
    previewError && previewError.projectId === project.id ? previewError : null;
  const loadingPreviewId =
    previewLoadingId && previewLoadingId.projectId === project.id
      ? previewLoadingId.materialId
      : null;

  const visiblePendingChoice =
    !isComposing &&
    !disabled &&
    pendingChoice !== null &&
    pendingChoice.projectId === project.id &&
    pendingChoice.draftKey === draftKey
      ? pendingChoice
      : null;

  const canUndo =
    !isComposing &&
    !disabled &&
    undoSnapshot !== null &&
    undoSnapshot.projectId === project.id &&
    undoSnapshot.draftKey === draftKey &&
    draft.text === undoSnapshot.appliedText &&
    sameAttachmentIds(draft.attachments, undoSnapshot.appliedAttachmentIds);

  const applyMaterialDraft = (
    prompt: string,
    material: MaterialDraftRef,
    mode: "fill" | "append" | "replace",
    expectedProjectId: string,
    expectedDraftKey: string,
  ) => {
    if (
      isComposing ||
      disabled ||
      expectedProjectId !== project.id ||
      expectedDraftKey !== draftKey
    ) {
      return;
    }
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applySuggestionDraftText(liveDraft.text, prompt, mode);
    if (mode === "append" || mode === "replace") {
      setUndoSnapshot({
        projectId: project.id,
        draftKey,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: attachmentIdsOf(liveDraft),
        previousMaterial: selectedMaterial,
      });
    } else {
      setUndoSnapshot(null);
    }
    store.setText(draftKey, nextText);
    onSelectMaterial(material);
    store.focus();
  };

  const requestMaterialDraft = (item: ProjectMaterialItem, triggerEl: HTMLButtonElement | null) => {
    if (isComposing || disabled) return;
    const prompt = buildMaterialDraftPrompt(lang, item);
    const materialRef = toMaterialDraftRef(item);
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (hasExistingDraftContent(liveDraft)) {
      closeReasonRef.current = null;
      setPendingChoice({
        projectId: project.id,
        draftKey,
        prompt,
        material: materialRef,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
      });
      return;
    }
    applyMaterialDraft(prompt, materialRef, "fill", project.id, draftKey);
  };

  const handleTogglePreview = async (item: ProjectMaterialItem) => {
    if (activePreview?.materialId === item.materialId) {
      setPreviewState(null);
      return;
    }
    const capturedProjectId = project.id;
    const seq = ++reqSeqRef.current;
    setPreviewError(null);
    if (offline || isClientDisconnected()) {
      setPreviewState(null);
      setPreviewError({
        projectId: capturedProjectId,
        materialId: item.materialId,
        reason: "offline",
      });
      return;
    }
    if (!client.projectMaterials) {
      setPreviewState(null);
      setPreviewError({
        projectId: capturedProjectId,
        materialId: item.materialId,
        reason: "unsupported",
      });
      return;
    }
    if (useConnectionStore.getState().auth === "unauthorized") {
      setPreviewState(null);
      return;
    }
    setPreviewLoadingId({ projectId: capturedProjectId, materialId: item.materialId, seq });
    try {
      const preview = await client.projectMaterials.preview(capturedProjectId, item.materialId, {
        forSend: false,
      });
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId ||
        useConnectionStore.getState().auth === "unauthorized"
      ) {
        return;
      }
      setPreviewState({ projectId: capturedProjectId, preview });
    } catch (error) {
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId
      ) {
        return;
      }
      setPreviewState(null);
      setPreviewError({
        projectId: capturedProjectId,
        materialId: item.materialId,
        reason: classifyMaterialApiError(error) ?? "request_failed",
      });
    } finally {
      setPreviewLoadingId((prev) => (prev?.seq === seq ? null : prev));
    }
  };

  if (
    hideWhenEmpty &&
    !queryText &&
    shouldQuery &&
    materialsQuery.isSuccess &&
    !items.length &&
    !canUndo &&
    !selectedMaterial &&
    !activePreview &&
    !visiblePendingChoice &&
    !activePreviewError
  )
    return null;
  const queryErrorReason = materialsQuery.isError
    ? classifyMaterialApiError(materialsQuery.error)
    : null;

  return (
    <div
      ref={attachMountRef}
      className="mt-[var(--s4u)] w-full text-left"
      data-testid={testIdPrefix}
      data-project-id={project.id}
    >
      {canUndo && (
        <div
          role="status"
          data-testid={`${testIdPrefix}-undo-banner`}
          className="mb-[var(--s3u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
        >
          <span>{starterCopy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid={`${testIdPrefix}-undo-replace`}
            className="h-11 min-h-11"
            onClick={() => {
              if (!undoSnapshot || isComposing || disabled) return;
              const store = useComposerStore.getState();
              const liveDraft = getDraft(store, draftKey);
              if (
                undoSnapshot.projectId === project.id &&
                undoSnapshot.draftKey === draftKey &&
                liveDraft.text === undoSnapshot.appliedText &&
                sameAttachmentIds(liveDraft.attachments, undoSnapshot.appliedAttachmentIds)
              ) {
                store.setText(draftKey, undoSnapshot.previousText);
                onSelectMaterial(undoSnapshot.previousMaterial);
                store.focus();
              }
              setUndoSnapshot(null);
            }}
          >
            <RotateCcw className="size-3.5" />
            {starterCopy.undoReplace}
          </Button>
        </div>
      )}

      <div className="rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)]">
        <div className="mb-[var(--s3u)] flex flex-wrap items-center justify-between gap-[var(--s2u)]">
          <p className="text-2xs font-medium text-[var(--fg3)]">{copy.sectionTitle}</p>
          <div className="relative w-full max-w-xs">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-[var(--fg3)]" />
            <Input
              type="search"
              value={queryText}
              onChange={(event) => setQueryText(event.target.value)}
              placeholder={copy.searchPlaceholder}
              aria-label={copy.searchPlaceholder}
              data-testid={`${testIdPrefix}-search`}
              className="h-9 pl-[var(--s7u)] text-xs"
            />
          </div>
        </div>

        {offline ? (
          <p data-testid={`${testIdPrefix}-offline`} className="text-xs text-[var(--fg3)]">
            {copy.offlineNotice}
          </p>
        ) : materialsQuery.isPending ? (
          <p data-testid={`${testIdPrefix}-loading`} className="text-xs text-[var(--fg3)]">
            {copy.loadingNotice}
          </p>
        ) : materialsQuery.isError ? (
          <div
            role="status"
            data-testid={`${testIdPrefix}-error`}
            data-error-code={queryErrorReason ?? "request_failed"}
            className="flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg2)]"
          >
            <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-[var(--needs)]" />
            <span>{queryErrorReason ? copy.errorNotices[queryErrorReason] : copy.errorNotice}</span>
          </div>
        ) : items.length === 0 ? (
          <p data-testid={`${testIdPrefix}-empty`} className="text-xs text-[var(--fg3)]">
            {copy.emptyNotice}
          </p>
        ) : (
          <div className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2 lg:grid-cols-3">
            {items.map((item) => {
              const isPreviewOpen = activePreview?.materialId === item.materialId;
              const isLinked = isSameMaterialDraftRef(selectedMaterial, toMaterialDraftRef(item));
              return (
                <article
                  key={item.materialId}
                  data-testid={`${testIdPrefix}-card-${item.materialId}`}
                  data-material-id={item.materialId}
                  data-material-kind={item.kind}
                  className={cn(
                    "flex min-w-0 flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border bg-[var(--s2)] p-[var(--s3u)]",
                    isPreviewOpen || isLinked
                      ? "border-[var(--line-2)] bg-[var(--s3)]"
                      : "border-[var(--line)]",
                  )}
                >
                  <div className="flex min-w-0 flex-col gap-[var(--s1u)]">
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                      <span className="inline-flex items-center gap-[var(--s1u)] rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s0_5u)] text-3xs text-[var(--fg3)]">
                        <FileText className="size-3 shrink-0" />
                        {copy.kindLabels[item.kind]}
                      </span>
                      {isLinked && (
                        <span
                          data-testid={`${testIdPrefix}-linked-badge-${item.materialId}`}
                          className="rounded-full border border-[var(--line-2)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s0_5u)] text-3xs font-medium text-[var(--fg)]"
                        >
                          {copy.linkedBadge}
                        </span>
                      )}
                    </div>
                    <p className="break-words text-sm font-medium leading-snug text-[var(--fg)]">
                      {item.title}
                    </p>
                    {item.title.trim() !== item.relPath.trim() && (
                      <p className="truncate font-mono text-3xs text-[var(--fg3)]">
                        {item.relPath}
                      </p>
                    )}
                    {item.excerpt && (
                      <p className="line-clamp-2 text-xs text-[var(--fg2)]">{item.excerpt}</p>
                    )}
                    <p className="text-3xs text-[var(--fg3)]">{ago(item.mtime, lang)}</p>
                  </div>
                  <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      data-testid={`${testIdPrefix}-preview-${item.materialId}`}
                      aria-expanded={isPreviewOpen}
                      disabled={loadingPreviewId === item.materialId}
                      className="h-11 min-h-11 flex-1 text-xs"
                      onClick={() => void handleTogglePreview(item)}
                    >
                      <Eye className="size-3.5 shrink-0" />
                      {copy.previewAction}
                    </Button>
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      disabled={disabled}
                      data-testid={`${testIdPrefix}-select-${item.materialId}`}
                      className="h-11 min-h-11 flex-1 text-xs"
                      onClick={(event) => requestMaterialDraft(item, event.currentTarget)}
                    >
                      {copy.useInDraftAction}
                    </Button>
                  </div>
                </article>
              );
            })}
          </div>
        )}

        {activePreview && (
          <section
            data-testid={`${testIdPrefix}-preview-pane`}
            data-material-id={activePreview.materialId}
            aria-label={copy.previewTitle}
            className="mt-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] p-[var(--s3u)]"
          >
            <div className="flex flex-wrap items-start justify-between gap-[var(--s2u)]">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                  <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s0_5u)] text-3xs text-[var(--fg3)]">
                    {copy.previewReadOnlyBadge}
                  </span>
                  <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s0_5u)] text-3xs text-[var(--fg3)]">
                    {copy.kindLabels[activePreview.kind]}
                  </span>
                </div>
                <h4 className="mt-[var(--s1u)] break-words text-sm font-medium text-[var(--fg)]">
                  {activePreview.title}
                </h4>
                {activePreview.title.trim() !== activePreview.relPath.trim() && (
                  <p className="mt-[var(--s0_5u)] font-mono text-3xs text-[var(--fg3)]">
                    {activePreview.relPath}
                  </p>
                )}
              </div>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                data-testid={`${testIdPrefix}-preview-close`}
                className="h-11 min-h-11 shrink-0"
                onClick={() => setPreviewState(null)}
              >
                {copy.previewClose}
              </Button>
            </div>
            {activePreview.previewAvailable && activePreview.content !== null ? (
              <pre
                data-testid={`${testIdPrefix}-preview-content`}
                className="mt-[var(--s3u)] max-h-60 overflow-auto whitespace-pre-wrap break-words rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] font-mono text-xs text-[var(--fg)]"
              >
                {activePreview.content}
              </pre>
            ) : (
              <p
                data-testid={`${testIdPrefix}-preview-binary`}
                className="mt-[var(--s3u)] text-xs text-[var(--fg3)]"
              >
                {copy.previewBinaryUnavailable}
              </p>
            )}
            {activePreview.truncated && (
              <p className="mt-[var(--s1_5u)] text-3xs text-[var(--fg3)]">
                {copy.previewTruncatedNotice}
              </p>
            )}
            <div className="mt-[var(--s3u)] flex flex-wrap items-center gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s3u)]">
              <Button
                type="button"
                size="sm"
                disabled={disabled}
                data-testid={`${testIdPrefix}-preview-use`}
                className="h-11 min-h-11"
                onClick={(event) => requestMaterialDraft(activePreview, event.currentTarget)}
              >
                {copy.useInDraftAction}
              </Button>
            </div>
          </section>
        )}

        {activePreviewError && (
          <div
            role="status"
            data-testid={`${testIdPrefix}-preview-error`}
            data-error-code={activePreviewError.reason}
            className="mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
          >
            <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-[var(--needs)]" />
            <span>{copy.errorNotices[activePreviewError.reason]}</span>
          </div>
        )}
      </div>

      <StarterOverwriteDialog
        open={visiblePendingChoice !== null}
        copy={starterCopy}
        lang={lang}
        hasText={Boolean(visiblePendingChoice?.hasText)}
        existingText={visiblePendingChoice?.existingText ?? ""}
        attachmentCount={visiblePendingChoice?.attachmentCount ?? 0}
        onOpenChange={(open) => {
          if (!open && closeReasonRef.current === null) {
            closeReasonRef.current = "cancel";
            const triggerEl = visiblePendingChoice?.triggerEl ?? null;
            setPendingChoice(null);
            if (triggerEl?.isConnected) {
              requestAnimationFrame(() => triggerEl.focus());
            }
          }
        }}
        onCloseAutoFocus={(event) => {
          if (closeReasonRef.current === "confirm") {
            event.preventDefault();
            useComposerStore.getState().focus();
          }
          closeReasonRef.current = null;
        }}
        onAppend={() => {
          closeReasonRef.current = "confirm";
          const choice = visiblePendingChoice;
          setPendingChoice(null);
          if (
            choice &&
            choice.projectId === project.id &&
            choice.draftKey === draftKey &&
            !isComposing &&
            !disabled
          ) {
            applyMaterialDraft(
              choice.prompt,
              choice.material,
              "append",
              choice.projectId,
              choice.draftKey,
            );
          }
        }}
        onReplace={() => {
          closeReasonRef.current = "confirm";
          const choice = visiblePendingChoice;
          setPendingChoice(null);
          if (
            choice &&
            choice.projectId === project.id &&
            choice.draftKey === draftKey &&
            !isComposing &&
            !disabled
          ) {
            applyMaterialDraft(
              choice.prompt,
              choice.material,
              "replace",
              choice.projectId,
              choice.draftKey,
            );
          }
        }}
        onKeep={() => {
          closeReasonRef.current = "cancel";
          const triggerEl = visiblePendingChoice?.triggerEl ?? null;
          setPendingChoice(null);
          if (triggerEl?.isConnected) {
            requestAnimationFrame(() => triggerEl.focus());
          }
        }}
      />
    </div>
  );
}

export function MaterialDraftBanner({
  lang,
  material,
  blocked,
  busy = false,
  refreshing = false,
  onUnlink,
  onRefresh,
  testIdPrefix = "material",
}: {
  readonly lang: UiLanguage;
  readonly material: MaterialDraftRef | null;
  readonly blocked: BlockedMaterialSend | null;
  readonly busy?: boolean;
  readonly refreshing?: boolean;
  readonly onUnlink: () => void;
  readonly onRefresh?: () => void;
  readonly testIdPrefix?: string;
}) {
  const copy = useMemo(() => getProjectMaterialsCopy(lang), [lang]);

  if (blocked) {
    const canRefresh =
      Boolean(onRefresh) &&
      (blocked.reason === "material_version_mismatch" ||
        blocked.reason === "offline" ||
        blocked.reason === "request_failed");
    return (
      <div
        role="status"
        data-testid={`${testIdPrefix}-send-blocked`}
        data-error-code={blocked.reason}
        className="flex flex-wrap items-start justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s1_5u)] text-xs text-[var(--fg)] sm:items-center sm:py-[var(--s2u)]"
      >
        <div className="max-h-[14dvh] min-w-0 flex-1 overflow-y-auto sm:max-h-none">
          <p className="font-medium text-[var(--needs)]">
            {copy.sendBlockedTitle} ({blocked.material.relPath})
          </p>
          <p className="mt-[var(--s0_5u)] text-[var(--fg2)]">{copy.errorNotices[blocked.reason]}</p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-[var(--s1_5u)] sm:gap-[var(--s2u)]">
          {canRefresh && (
            <button
              type="button"
              data-testid={`${testIdPrefix}-blocked-refresh`}
              className="chip inline-flex min-h-11 items-center gap-[var(--s1_5u)] px-[var(--s3u)] text-xs"
              disabled={busy || refreshing}
              onClick={onRefresh}
            >
              <RefreshCw className={cn("size-3.5", refreshing && "animate-spin")} />
              {copy.draftRefresh}
            </button>
          )}
          <button
            type="button"
            data-testid={`${testIdPrefix}-blocked-unlink`}
            className="chip min-h-11 px-[var(--s3u)] text-xs"
            disabled={busy}
            onClick={onUnlink}
          >
            {copy.draftUnlink}
          </button>
        </div>
      </div>
    );
  }

  if (!material) return null;

  return (
    <div
      role="status"
      data-testid={`${testIdPrefix}-draft-pill`}
      data-material-id={material.id}
      className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg2)]"
    >
      <span className="min-w-0 flex-1">{copy.draftBanner(material.title, material.relPath)}</span>
      <button
        type="button"
        data-testid={`${testIdPrefix}-draft-unlink`}
        className="chip min-h-11 px-[var(--s3u)] text-xs"
        disabled={busy}
        onClick={onUnlink}
      >
        {copy.draftUnlink}
      </button>
    </div>
  );
}
