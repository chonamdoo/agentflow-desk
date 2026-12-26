import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useI18n } from "@/lib/i18n";
import { ToneBadge, type ToneKey } from "./bot-design-tokens";
import {
  approveBotMemoryNote,
  BotDashboardMemoryError,
  createBotMemoryNote,
  expireBotMemoryNotes,
  fetchBotMemoryPack,
  forgetBotMemoryNote,
  listBotMemory,
  updateBotMemoryNote,
} from "./dashboard-memory-api";
import type { BotMemoryList, BotMemoryNote, BotMemoryPack } from "./dashboard-memory-schemas";

export interface BotMemoryFallbackNote {
  readonly noteId: string;
  readonly title: string;
  readonly provenance: string;
  readonly status: string;
  readonly expiresAt?: string | number | null;
}

export interface BotMemoryPanelProps {
  readonly botId: string;
  readonly readOnly?: boolean;
  readonly fallbackNotes?: readonly BotMemoryFallbackNote[];
  readonly onMemoryChanged?: () => void;
}

const botMemoryQueryPrefix = (botId: string) => ["bot-memory", botId] as const;

export async function syncRemoteBotMemory(
  queryClient: QueryClient,
  botId: string,
  removedNoteIds: ReadonlySet<string>,
) {
  const queryKey = botMemoryQueryPrefix(botId);
  await queryClient.cancelQueries({ queryKey });
  if (removedNoteIds.size > 0) {
    queryClient.setQueriesData<BotMemoryList>(
      {
        queryKey,
        predicate: (query) =>
          query.queryKey.length === queryKey.length + 1 &&
          typeof query.queryKey[queryKey.length] === "boolean",
      },
      (data) =>
        data
          ? {
              ...data,
              notes: data.notes.filter((note) => !removedNoteIds.has(note.noteId)),
              items: data.items.filter((note) => !removedNoteIds.has(note.noteId)),
            }
          : data,
    );
  }
  await queryClient.invalidateQueries({ queryKey });
}

function statusToneForMemory(status: string): ToneKey {
  if (status === "quarantined") return "taint";
  if (status === "pending") return "needs";
  if (status === "active") return "done";
  return "idle";
}

export function BotMemoryPanel({
  botId,
  readOnly = false,
  fallbackNotes = [],
  onMemoryChanged,
}: BotMemoryPanelProps) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const [includeInactive, setIncludeInactive] = useState(false);
  const [search, setSearch] = useState("");
  const [newTitle, setNewTitle] = useState("");
  const [newBody, setNewBody] = useState("");
  const [newPinned, setNewPinned] = useState(false);
  const [editingNoteId, setEditingNoteId] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");
  const [editBody, setEditBody] = useState("");
  const [editPinned, setEditPinned] = useState(false);
  const [editPriority, setEditPriority] = useState(0);
  const [editExpectedRev, setEditExpectedRev] = useState(0);
  const [editScopeRef, setEditScopeRef] = useState<string | null>(null);
  const [editSourceRef, setEditSourceRef] = useState<string | null>(null);
  const [editExpiresAt, setEditExpiresAt] = useState<number | null>(null);
  const [conflictNoteId, setConflictNoteId] = useState<string | null>(null);
  const [confirmForgetId, setConfirmForgetId] = useState<string | null>(null);
  const [pack, setPack] = useState<BotMemoryPack | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const queryKey = [...botMemoryQueryPrefix(botId), includeInactive] as const;

  const memoryQuery = useQuery({
    queryKey,
    queryFn: ({ signal }) => listBotMemory(botId, { includeInactive }, signal),
    enabled: Boolean(botId),
    retry: false,
  });

  const invalidate = async () => {
    await queryClient.invalidateQueries({ queryKey: botMemoryQueryPrefix(botId) });
    onMemoryChanged?.();
  };

  const createMutation = useMutation({
    mutationFn: () =>
      createBotMemoryNote(botId, {
        title: newTitle.trim(),
        body: newBody.trim(),
        pinned: newPinned,
        priority: 0,
      }),
    onSuccess: async () => {
      setNewTitle("");
      setNewBody("");
      setNewPinned(false);
      setNotice(null);
      await invalidate();
    },
    onError: (err) => setNotice(err instanceof Error ? err.message : String(err)),
  });

  const updateMutation = useMutation({
    mutationFn: (noteId: string) => {
      const keepExpiresAt = editExpiresAt !== null && editExpiresAt > Date.now();
      return updateBotMemoryNote(botId, noteId, {
        expectedRev: editExpectedRev,
        title: editTitle.trim(),
        body: editBody.trim(),
        pinned: editPinned,
        priority: editPriority,
        scopeRef: editScopeRef,
        sourceRef: editSourceRef,
        ...(keepExpiresAt ? { expiresAt: editExpiresAt } : {}),
      });
    },
    onSuccess: async () => {
      setEditingNoteId(null);
      setConflictNoteId(null);
      setNotice(null);
      await invalidate();
    },
    onError: async (err, noteId) => {
      if (err instanceof BotDashboardMemoryError && err.isConflict) {
        setConflictNoteId(noteId);
        setNotice(t("bots.memory.conflict"));
        await queryClient.invalidateQueries({ queryKey: botMemoryQueryPrefix(botId) });
        return;
      }
      setNotice(err instanceof Error ? err.message : String(err));
    },
  });

  const approveMutation = useMutation({
    mutationFn: (note: BotMemoryNote) =>
      approveBotMemoryNote(botId, note.noteId, {
        expectedRev: note.rev,
        expectedBodySha256: note.bodySha256,
        pinned: note.pinned,
        priority: note.priority,
        scopeRef: note.scopeRef,
      }),
    onSuccess: async () => {
      setNotice(null);
      await invalidate();
    },
    onError: async (err) => {
      if (err instanceof BotDashboardMemoryError && err.isConflict) {
        setNotice(t("bots.memory.conflict"));
        await queryClient.invalidateQueries({ queryKey: botMemoryQueryPrefix(botId) });
        return;
      }
      setNotice(err instanceof Error ? err.message : String(err));
    },
  });

  const forgetMutation = useMutation({
    mutationFn: (note: BotMemoryNote) => forgetBotMemoryNote(botId, note.noteId, note.rev),
    onSuccess: async () => {
      setConfirmForgetId(null);
      setNotice(null);
      await invalidate();
    },
    onError: async (err) => {
      setConfirmForgetId(null);
      if (err instanceof BotDashboardMemoryError && err.isConflict) {
        setNotice(t("bots.memory.conflict"));
        await queryClient.invalidateQueries({ queryKey: botMemoryQueryPrefix(botId) });
        return;
      }
      setNotice(err instanceof Error ? err.message : String(err));
    },
  });

  const expireMutation = useMutation({
    mutationFn: () => expireBotMemoryNotes(botId),
    onSuccess: async (res) => {
      setNotice(t("bots.memory.expiredCount", { count: res.expiredCount }));
      await invalidate();
    },
    onError: (err) => setNotice(err instanceof Error ? err.message : String(err)),
  });

  const packMutation = useMutation({
    mutationFn: () => fetchBotMemoryPack(botId),
    onSuccess: (nextPack) => {
      setPack(nextPack);
      setNotice(null);
    },
    onError: (err) => setNotice(err instanceof Error ? err.message : String(err)),
  });

  const liveNotes = memoryQuery.data?.notes ?? null;
  const queryLower = search.trim().toLowerCase();
  const filteredLiveNotes = (liveNotes ?? []).filter(
    (n) =>
      !queryLower ||
      n.title.toLowerCase().includes(queryLower) ||
      n.body.toLowerCase().includes(queryLower),
  );
  const busy =
    createMutation.isPending ||
    updateMutation.isPending ||
    approveMutation.isPending ||
    forgetMutation.isPending ||
    expireMutation.isPending;

  const beginEdit = (note: BotMemoryNote) => {
    setEditingNoteId(note.noteId);
    setEditTitle(note.title);
    setEditBody(note.body);
    setEditPinned(note.pinned);
    setEditPriority(note.priority);
    setEditExpectedRev(note.rev);
    setEditScopeRef(note.scopeRef ?? null);
    setEditSourceRef(note.sourceRef ?? null);
    setEditExpiresAt(note.expiresAt ?? null);
    setConflictNoteId(null);
    setConfirmForgetId(null);
    setNotice(null);
  };

  return (
    <div data-testid="bot-memory-panel" className="mt-2.5 flex flex-col gap-2.5 text-xs">
      <div className="flex flex-wrap items-center gap-1.5">
        <Input
          aria-label={t("bots.memory.searchPlaceholder")}
          data-testid="bot-memory-search-input"
          placeholder={t("bots.memory.searchPlaceholder")}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          className="min-w-0 flex-1"
        />
        <label className="flex items-center gap-1 text-2xs text-muted-foreground">
          <input
            type="checkbox"
            data-testid="bot-memory-include-inactive"
            checked={includeInactive}
            onChange={(e) => setIncludeInactive(e.target.checked)}
          />
          {t("bots.memory.includeInactive")}
        </label>
      </div>

      {notice && (
        <p
          role="status"
          data-testid="bot-memory-notice"
          className="rounded border border-[var(--line)] bg-[var(--s1)] px-2.5 py-1.5 text-2xs text-foreground"
        >
          {notice}
        </p>
      )}

      {!readOnly && (
        <form
          data-testid="bot-memory-create-form"
          className="space-y-1.5 rounded-md border border-[var(--line)] bg-[var(--s1)] p-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (!newTitle.trim() || !newBody.trim()) return;
            createMutation.mutate();
          }}
        >
          <Input
            aria-label={t("bots.memory.titlePlaceholder")}
            data-testid="bot-memory-title-input"
            placeholder={t("bots.memory.titlePlaceholder")}
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            disabled={busy}
          />
          <textarea
            aria-label={t("bots.memory.bodyPlaceholder")}
            data-testid="bot-memory-body-input"
            placeholder={t("bots.memory.bodyPlaceholder")}
            value={newBody}
            onChange={(e) => setNewBody(e.target.value)}
            disabled={busy}
            rows={2}
            className="w-full rounded-md border border-[var(--line)] bg-[var(--sunk)] p-2 text-xs text-foreground"
          />
          <div className="flex flex-wrap items-center justify-between gap-2">
            <label className="flex items-center gap-1 text-2xs text-muted-foreground">
              <input
                type="checkbox"
                data-testid="bot-memory-pinned-input"
                checked={newPinned}
                onChange={(e) => setNewPinned(e.target.checked)}
                disabled={busy}
              />
              {t("bots.memory.pinned")}
            </label>
            <Button
              type="submit"
              size="sm"
              variant="outline"
              data-testid="bot-memory-add-btn"
              disabled={busy || !newTitle.trim() || !newBody.trim()}
            >
              {t("bots.memory.add")}
            </Button>
          </div>
        </form>
      )}

      {liveNotes !== null ? (
        filteredLiveNotes.length === 0 ? (
          <p data-testid="bot-memory-empty" className="p-2 text-center text-muted-foreground">
            {t("bots.memory.empty")}
          </p>
        ) : (
          <ul
            data-testid="bot-memory-list"
            className="divide-y divide-[var(--line)] rounded-md border border-[var(--line)] bg-[var(--s1)]"
          >
            {filteredLiveNotes.map((note) => {
              const isEditing = editingNoteId === note.noteId;
              const isProposal = note.status === "pending" || note.status === "quarantined";
              const isQuarantined = note.status === "quarantined";
              const hasConflict = isEditing && conflictNoteId === note.noteId;
              const confirmingForget = confirmForgetId === note.noteId;
              return (
                <li
                  key={note.noteId}
                  data-testid={`bot-memory-item-${note.noteId}`}
                  className="flex flex-col gap-1.5 p-2.5"
                >
                  {isEditing ? (
                    <form
                      data-testid={`bot-memory-edit-form-${note.noteId}`}
                      className="space-y-1.5"
                      onSubmit={(event) => {
                        event.preventDefault();
                        updateMutation.mutate(note.noteId);
                      }}
                    >
                      {hasConflict && (
                        <div
                          data-testid="bot-memory-conflict-box"
                          className="space-y-1 rounded border border-[var(--needs)]/50 bg-[var(--sunk)] p-2 text-2xs"
                        >
                          <p className="font-semibold text-foreground">
                            {t("bots.memory.conflictReview", { rev: note.rev })}
                          </p>
                          <p className="text-muted-foreground">
                            {note.title}: {note.body}
                          </p>
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            data-testid="bot-memory-conflict-confirm-btn"
                            disabled={busy || memoryQuery.isFetching}
                            onClick={() => {
                              setEditExpectedRev(note.rev);
                              setEditPinned(note.pinned);
                              setEditPriority(note.priority);
                              setEditScopeRef(note.scopeRef ?? null);
                              setEditSourceRef(note.sourceRef ?? null);
                              setEditExpiresAt(note.expiresAt ?? null);
                              setConflictNoteId(null);
                              setNotice(null);
                            }}
                          >
                            {t("bots.memory.conflictUseLatest")}
                          </Button>
                        </div>
                      )}
                      <Input
                        aria-label={t("bots.memory.titlePlaceholder")}
                        data-testid="bot-memory-edit-title-input"
                        value={editTitle}
                        onChange={(e) => setEditTitle(e.target.value)}
                        disabled={busy}
                      />
                      <textarea
                        aria-label={t("bots.memory.bodyPlaceholder")}
                        data-testid="bot-memory-edit-body-input"
                        value={editBody}
                        onChange={(e) => setEditBody(e.target.value)}
                        disabled={busy}
                        rows={2}
                        className="w-full rounded-md border border-[var(--line)] bg-[var(--sunk)] p-2 text-xs text-foreground"
                      />
                      <div className="flex flex-wrap gap-1.5">
                        <Button
                          type="submit"
                          size="sm"
                          data-testid="bot-memory-save-btn"
                          disabled={busy || hasConflict || !editTitle.trim()}
                        >
                          {t("bots.memory.save")}
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            setEditingNoteId(null);
                            setConflictNoteId(null);
                          }}
                        >
                          {t("bots.memory.cancel")}
                        </Button>
                      </div>
                    </form>
                  ) : (
                    <>
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-semibold text-foreground">{note.title}</span>
                        <div className="flex items-center gap-1.5">
                          <ToneBadge tone={statusToneForMemory(note.status)}>
                            {note.status}
                          </ToneBadge>
                          <span className="font-mono text-3xs text-muted-foreground">
                            r{note.rev}
                            {note.pinned ? " · pin" : ""}
                          </span>
                        </div>
                      </div>
                      {isQuarantined && (
                        <p
                          data-testid={`bot-memory-quarantined-badge-${note.noteId}`}
                          className="text-3xs text-[var(--needs)]"
                        >
                          {t("bots.memory.quarantinedHint")}
                        </p>
                      )}
                      <p className="whitespace-pre-wrap text-2xs text-foreground">{note.body}</p>
                      <div className="font-mono text-3xs text-muted-foreground">
                        {t("bots.memory.origin", {
                          provenance: note.provenance,
                          status: note.status,
                        })}
                        {note.expiresAt ? ` · exp:${note.expiresAt}` : ""}
                      </div>
                      {!readOnly && (
                        <div className="flex flex-wrap gap-1.5 pt-0.5">
                          {!isProposal && (
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              data-testid={`bot-memory-edit-btn-${note.noteId}`}
                              disabled={busy}
                              onClick={() => beginEdit(note)}
                            >
                              {t("bots.memory.edit")}
                            </Button>
                          )}
                          {isProposal && (
                            <Button
                              type="button"
                              size="sm"
                              data-testid={`bot-memory-approve-btn-${note.noteId}`}
                              disabled={busy}
                              onClick={() => approveMutation.mutate(note)}
                            >
                              {t("bots.memory.approve")}
                            </Button>
                          )}
                          {confirmingForget ? (
                            <>
                              <Button
                                type="button"
                                size="sm"
                                variant="danger"
                                data-testid={`bot-memory-forget-confirm-btn-${note.noteId}`}
                                disabled={busy}
                                onClick={() => forgetMutation.mutate(note)}
                              >
                                {t("bots.memory.forgetConfirm")}
                              </Button>
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                disabled={busy}
                                onClick={() => setConfirmForgetId(null)}
                              >
                                {t("bots.memory.cancel")}
                              </Button>
                            </>
                          ) : (
                            <Button
                              type="button"
                              size="sm"
                              variant="danger"
                              data-testid={`bot-memory-forget-btn-${note.noteId}`}
                              disabled={busy}
                              onClick={() => setConfirmForgetId(note.noteId)}
                            >
                              {t("bots.memory.forget")}
                            </Button>
                          )}
                        </div>
                      )}
                    </>
                  )}
                </li>
              );
            })}
          </ul>
        )
      ) : fallbackNotes.length === 0 ? (
        <p className="p-2 text-center text-muted-foreground">{t("bots.memory.empty")}</p>
      ) : (
        <ul className="divide-y divide-[var(--line)] rounded-md border border-[var(--line)] bg-[var(--s1)]">
          {fallbackNotes.map((note) => (
            <li key={note.noteId} className="flex flex-col gap-1 p-2.5">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-foreground">{note.title}</span>
                <ToneBadge tone={statusToneForMemory(note.status)}>{note.status}</ToneBadge>
              </div>
              <div className="font-mono text-3xs text-muted-foreground">
                {t("bots.memory.origin", { provenance: note.provenance, status: note.status })}
                {note.expiresAt ? ` · exp:${note.expiresAt}` : ""}
              </div>
            </li>
          ))}
        </ul>
      )}

      <div className="flex flex-wrap gap-1.5">
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid="bot-memory-pack-btn"
          disabled={packMutation.isPending}
          onClick={() => packMutation.mutate()}
        >
          {t("bots.memory.pack")}
        </Button>
        {!readOnly && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="bot-memory-expire-btn"
            disabled={busy}
            onClick={() => expireMutation.mutate()}
          >
            {t("bots.memory.expire")}
          </Button>
        )}
      </div>

      {pack && (
        <div
          data-testid="bot-memory-pack-preview"
          className="space-y-1 rounded border border-[var(--line)] bg-[var(--s1)] p-2 font-mono text-3xs"
        >
          <div className="text-muted-foreground">
            gen={pack.memoryGeneration} · notes={pack.notes.length} · tokens={pack.estimatedTokens}/
            {pack.memoryTokenCap ?? "unbounded"}
          </div>
          <pre className="max-h-32 overflow-auto whitespace-pre-wrap text-3xs text-foreground">
            {pack.renderedText}
          </pre>
        </div>
      )}
    </div>
  );
}
