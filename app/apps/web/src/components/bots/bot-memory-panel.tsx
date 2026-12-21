import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useI18n } from "@/lib/i18n";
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
import type { BotMemoryNote, BotMemoryPack } from "./dashboard-memory-schemas";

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

export function botMemoryQueryKey(botId: string, includeInactive: boolean) {
  return ["bot-memory", botId, includeInactive] as const;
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
  const [pack, setPack] = useState<BotMemoryPack | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const queryKey = botMemoryQueryKey(botId, includeInactive);

  const memoryQuery = useQuery({
    queryKey,
    queryFn: ({ signal }) => listBotMemory(botId, { includeInactive }, signal),
    enabled: Boolean(botId),
    retry: false,
  });

  const invalidate = async () => {
    await queryClient.invalidateQueries({ queryKey: ["bot-memory", botId] });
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
    mutationFn: (noteId: string) =>
      updateBotMemoryNote(botId, noteId, {
        expectedRev: editExpectedRev,
        title: editTitle.trim(),
        body: editBody.trim(),
        pinned: editPinned,
        priority: editPriority,
      }),
    onSuccess: async () => {
      setEditingNoteId(null);
      setNotice(null);
      await invalidate();
    },
    onError: async (err) => {
      if (err instanceof BotDashboardMemoryError && err.isConflict) {
        setNotice(t("bots.memory.conflict"));
        await queryClient.invalidateQueries({ queryKey: ["bot-memory", botId] });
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
        await queryClient.invalidateQueries({ queryKey: ["bot-memory", botId] });
        return;
      }
      setNotice(err instanceof Error ? err.message : String(err));
    },
  });

  const forgetMutation = useMutation({
    mutationFn: (note: BotMemoryNote) => forgetBotMemoryNote(botId, note.noteId, note.rev),
    onSuccess: async () => {
      setNotice(null);
      await invalidate();
    },
    onError: (err) => setNotice(err instanceof Error ? err.message : String(err)),
  });

  const expireMutation = useMutation({
    mutationFn: () => expireBotMemoryNotes(botId),
    onSuccess: async (res) => {
      setNotice(`expired=${res.expiredCount}`);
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
            aria-label="Memory title"
            data-testid="bot-memory-title-input"
            placeholder="Title"
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            disabled={busy}
          />
          <textarea
            aria-label="Memory body"
            data-testid="bot-memory-body-input"
            placeholder="Body"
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
              pinned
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
            저장된 메모리 노트가 없습니다.
          </p>
        ) : (
          <ul
            data-testid="bot-memory-list"
            className="divide-y divide-[var(--line)] rounded-md border border-[var(--line)] bg-[var(--s1)]"
          >
            {filteredLiveNotes.map((note) => {
              const isEditing = editingNoteId === note.noteId;
              const isProposal = note.status === "pending" || note.status === "proposed";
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
                      <Input
                        aria-label="Edit memory title"
                        data-testid="bot-memory-edit-title-input"
                        value={editTitle}
                        onChange={(e) => setEditTitle(e.target.value)}
                        disabled={busy}
                      />
                      <textarea
                        aria-label="Edit memory body"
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
                          disabled={busy || !editTitle.trim()}
                        >
                          {t("bots.memory.save")}
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          onClick={() => setEditingNoteId(null)}
                        >
                          Cancel
                        </Button>
                      </div>
                    </form>
                  ) : (
                    <>
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-semibold text-foreground">{note.title}</span>
                        <span className="font-mono text-3xs text-muted-foreground">
                          {note.status} · r{note.rev}
                          {note.pinned ? " · pin" : ""}
                        </span>
                      </div>
                      <p className="whitespace-pre-wrap text-2xs text-foreground">{note.body}</p>
                      <div className="font-mono text-3xs text-muted-foreground">
                        {note.provenance}
                        {note.expiresAt ? ` · exp:${note.expiresAt}` : ""}
                      </div>
                      {!readOnly && (
                        <div className="flex flex-wrap gap-1.5 pt-0.5">
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            data-testid={`bot-memory-edit-btn-${note.noteId}`}
                            disabled={busy}
                            onClick={() => beginEdit(note)}
                          >
                            Edit
                          </Button>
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
                          <Button
                            type="button"
                            size="sm"
                            variant="danger"
                            data-testid={`bot-memory-forget-btn-${note.noteId}`}
                            disabled={busy}
                            onClick={() => forgetMutation.mutate(note)}
                          >
                            {t("bots.memory.forget")}
                          </Button>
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
        <p className="p-2 text-center text-muted-foreground">저장된 메모리 노트가 없습니다.</p>
      ) : (
        <ul className="divide-y divide-[var(--line)] rounded-md border border-[var(--line)] bg-[var(--s1)]">
          {fallbackNotes.map((note) => (
            <li key={note.noteId} className="flex flex-col gap-1 p-2.5">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-foreground">{note.title}</span>
                <span className="font-mono text-3xs text-muted-foreground">{note.status}</span>
              </div>
              <div className="font-mono text-3xs text-muted-foreground">
                {note.provenance}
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
