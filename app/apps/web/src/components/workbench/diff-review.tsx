import type { DiffFile, Session, SessionStatus } from "@codeden/contracts";
import { MessageSquare, Pencil, SendHorizontal, Trash2, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import {
  anchorComments,
  labelCommentButtons,
  type ReviewAnchors,
  type ReviewRange,
} from "@/lib/diff-review";
import { useI18n } from "@/lib/i18n";
import { sendToSession } from "@/lib/send-to-session";
import { formatCombo, matchesCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import {
  currentRange,
  hasUnsavedEdit,
  isSending,
  isUnsavedEdit,
  type ReviewComment,
  savedComments,
  sessionComments,
  useDiffReviewStore,
} from "@/stores/diff-review";

type Translate = ReturnType<typeof useI18n>["t"];

const busyStatuses: SessionStatus[] = ["starting", "running", "waiting"];
const noAnchors: ReviewAnchors = { byFile: new Map(), ranges: new Map(), outdated: [] };

export function rangeText({ start, side, end, endSide }: ReviewRange, t: Translate): string {
  const line = (s: ReviewRange["side"], n: number) =>
    t(s === "deletions" ? "diff.lineOld" : "diff.lineNew", { line: n });
  if (side !== endSide) {
    return t("diff.lineSpan", { from: line(side, start), to: line(endSide, end) });
  }
  if (start === end) return line(side, start);
  return t(side === "deletions" ? "diff.linesOld" : "diff.linesNew", { start, end });
}

/**
 * Where one view's comments go in its diff as it is now: under the lines they quote, wherever
 * those are after the diff changed, or listed as outdated (`anchorComments`). Each is looked
 * for near where it was last seen, and the store records where it is now (`place`), so it's
 * labelled and sent with today's numbers; an outdated one goes back to the lines it was
 * written on. Nothing is placed while `files` is null, the diff not loaded. Only comment ids
 * are watched (`moved` changes only through this hook, the quote never), so typing in a
 * comment never re-renders the diff itself.
 */
export function useReviewAnchors(
  sessionId: string,
  scopeKey: string,
  files: DiffFile[] | null,
): ReviewAnchors {
  const ids = useDiffReviewStore((s) =>
    sessionComments(s, sessionId)
      .filter((c) => c.scopeKey === scopeKey)
      .map((c) => c.id)
      .join(" "),
  );
  const anchors = useMemo(() => {
    if (!files || !ids) return noAnchors;
    const wanted = new Set(ids.split(" "));
    const comments = sessionComments(useDiffReviewStore.getState(), sessionId)
      .filter((c) => wanted.has(c.id))
      .map((c) => ({
        id: c.id,
        path: c.path,
        range: currentRange(c),
        quote: c.quote,
        entry: c.entry,
      }));
    return anchorComments(comments, files);
  }, [ids, files, sessionId]);
  useEffect(() => {
    useDiffReviewStore.getState().place(sessionId, anchors);
  }, [sessionId, anchors]);
  return anchors;
}

/**
 * A ref for a file's diff card that labels the diff's "+" (see `labelCommentButtons`). The
 * diff inserts the button in its own `pointermove` handler, inside its shadow root; the same
 * event then bubbles out to this card, so the button is labelled the moment it first shows.
 * (`pointerover` won't do: it fires before the insertion, and moving from a line onto the
 * button stays inside the shadow root, so that one never reaches the card.)
 */
export function useCommentButtonLabels() {
  const ref = useRef<HTMLDivElement>(null);
  const { t } = useI18n();
  const name = t("diff.comment");
  const title = t("diff.gutterTitle");
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const label = () => labelCommentButtons(el, name, title);
    el.addEventListener("pointermove", label);
    el.addEventListener("focusin", label);
    return () => {
      el.removeEventListener("pointermove", label);
      el.removeEventListener("focusin", label);
    };
  }, [name, title]);
  return ref;
}

/**
 * The comments under one diff line, by the ids its anchor carries: open editors and saved
 * comments, in the order started.
 */
export function LineComments({ sessionId, ids }: { sessionId: string; ids: string[] }) {
  const all = useDiffReviewStore((s) => sessionComments(s, sessionId));
  const here = all.filter((c) => ids.includes(c.id));
  if (here.length === 0) return null;
  return (
    <div className="space-y-1.5 px-2 py-1.5 font-sans whitespace-normal">
      {here.map((c) => (
        <CommentCard key={c.id} sessionId={sessionId} comment={c} />
      ))}
    </div>
  );
}

/**
 * This view's comments whose lines are no longer in its diff (the agent changed or reverted
 * them, or they were committed), above the files. Each keeps its quote, is still sent with the
 * lines as they were, and can be edited or deleted on its own.
 */
export function OutdatedComments({ sessionId, ids }: { sessionId: string; ids: string[] }) {
  const { t } = useI18n();
  const all = useDiffReviewStore((s) => sessionComments(s, sessionId));
  const outdated = all.filter((c) => ids.includes(c.id));
  if (outdated.length === 0) return null;
  return (
    <section
      aria-label={t("diff.outdatedComments")}
      className="space-y-1.5 rounded-lg border border-dashed border-border p-2"
    >
      <p className="px-0.5 text-2xs text-muted-foreground">
        <span className="font-medium text-foreground">{t("diff.outdated")}</span>{" "}
        {t("diff.outdatedNote")}
      </p>
      {outdated.map((c) => (
        <CommentCard key={c.id} sessionId={sessionId} comment={c} outdated />
      ))}
    </section>
  );
}

/**
 * Focus a new editor, caret at the end. The diff shows an annotation only after it lays out
 * its slot, a frame or so after React mounts it, so `autoFocus` would find it hidden.
 */
function focusWhenShown(el: HTMLTextAreaElement | null) {
  if (!el) return;
  let tries = 0;
  const attempt = () => {
    if (!el.isConnected) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
    if (document.activeElement !== el && ++tries < 5) requestAnimationFrame(attempt);
  };
  requestAnimationFrame(attempt);
}

/** A comment, saved or with its editor open. An outdated one also names its file and quote. */
function CommentCard({
  sessionId,
  comment,
  outdated = false,
}: {
  sessionId: string;
  comment: ReviewComment;
  outdated?: boolean;
}) {
  const { setDraft, save, cancel, edit, remove } = useDiffReviewStore.getState();
  // A comment on its way to the agent reads as sent: no editing until the review settles.
  const locked = useDiffReviewStore((s) => isSending(s, sessionId, comment.id));
  // Where its lines are now; an outdated one names the lines it was written on, as it's sent.
  const { t } = useI18n();
  const label = rangeText(outdated ? comment.range : currentRange(comment), t);
  const editing = comment.draft !== undefined && !locked;
  return (
    <div
      className="max-w-[46rem] rounded-xl border border-[var(--line,var(--border))] bg-[var(--s2,var(--card))] text-xs text-[var(--fg,var(--foreground))] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
      data-testid="diff-comment"
      data-comment-id={comment.id}
    >
      <div className="flex items-center gap-1.5 px-2.5 pt-1.5 text-3xs text-muted-foreground">
        <MessageSquare className="size-3" />
        <span className="flex-1 truncate">
          {outdated ? `${comment.path}, ${label}` : t("diff.commentOn", { range: label })}
        </span>
        {locked && <span className="py-1">{t("diff.sending")}</span>}
        {!editing && !locked && (
          <>
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t("diff.editComment")}
              title={t("diff.edit")}
              onClick={() => edit(sessionId, comment.id)}
            >
              <Pencil />
            </Button>
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t("diff.deleteComment")}
              title={t("diff.delete")}
              onClick={() => remove(sessionId, [comment.id])}
            >
              <Trash2 />
            </Button>
          </>
        )}
      </div>
      {outdated && comment.quote.length > 0 && (
        <pre className="mx-2.5 mt-1 max-h-24 overflow-auto rounded-md bg-muted px-2 py-1 font-mono text-3xs leading-relaxed text-muted-foreground scroll-thin">
          {comment.quote.join("\n")}
        </pre>
      )}
      {editing ? (
        <div className="space-y-1.5 p-2 pt-1">
          <Textarea
            ref={focusWhenShown}
            aria-label={t("diff.commentOn", { range: label })}
            placeholder={t("diff.commentPlaceholder")}
            value={comment.draft}
            onChange={(e) => setDraft(sessionId, comment.id, e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                cancel(sessionId, comment.id);
              }
              if (matchesCombo(e.nativeEvent, "mod+enter")) {
                e.preventDefault();
                if (e.repeat) return;
                save(sessionId, comment.id);
              }
            }}
            className="min-h-16 text-xs"
          />
          <div className="flex gap-1.5">
            <Button
              size="xs"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              disabled={!comment.draft?.trim()}
              onClick={() => save(sessionId, comment.id)}
              title={t("diff.saveComment", { keys: formatCombo("mod+enter") })}
            >
              {t("diff.comment")}
            </Button>
            <Button size="xs" variant="ghost" onClick={() => cancel(sessionId, comment.id)}>
              {t("ambient.cancel")}
            </Button>
          </div>
        </div>
      ) : (
        <p className="px-2.5 pt-0.5 pb-2 leading-relaxed whitespace-pre-wrap">{comment.body}</p>
      )}
    </div>
  );
}

/**
 * The review bar under the Diff panel toolbar while comments are drafted: how many, across
 * every file and view, with Send to agent and Discard. Sending makes them one message, sent
 * now or queued behind a running turn like any message. An unsaved editor holds Send back;
 * whenever it isn't on screen (another view, or a diff still loading or that didn't load),
 * the bar says so, even before any comment is saved, and offers Show (`onShow`: switch to its
 * view and scroll to it) and Cancel.
 */
export function ReviewBar({
  session,
  scopeKey,
  diffShown = true,
  onShow,
}: {
  session: Session;
  scopeKey: string;
  /** Whether this view's diff is loaded and on screen, and so its comments (inline or outdated). */
  diffShown?: boolean;
  onShow?: (comment: ReviewComment) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const all = useDiffReviewStore((s) => sessionComments(s, session.id));
  // In the store, not this component: leaving the panel mid-send keeps Send disabled.
  const sending = useDiffReviewStore((s) => s.sending[session.id] !== undefined);
  const saved = savedComments(all);
  const unsaved = hasUnsavedEdit(all);
  const elsewhere = saved.filter((c) => c.scopeKey !== scopeKey).length;
  const hidden = all.filter((c) => isUnsavedEdit(c) && !(diffShown && c.scopeKey === scopeKey));
  const otherView = hidden.find((c) => c.scopeKey !== scopeKey);
  const cancelHidden = () => {
    const count = hidden.length;
    const question = t(count === 1 ? "diff.cancelUnsavedOne" : "diff.cancelUnsavedMany", { count });
    if (!window.confirm(question)) return;
    for (const c of hidden) useDiffReviewStore.getState().cancel(session.id, c.id);
  };
  const send = () => {
    const busy = busyStatuses.includes(session.status);
    useDiffReviewStore
      .getState()
      .sendReview(session.id, (text) => sendToSession(client, session, { text }, "queue"))
      .then((result) => {
        if (result !== "sent") return;
        if (busy) toast(t("diff.reviewQueued"), { description: t("diff.reviewQueuedNote") });
        else toast(t("diff.reviewSent"));
      })
      .catch((e: Error) => toast.error(t("diff.reviewFailed"), { description: e.message }));
  };
  if (saved.length === 0 && hidden.length === 0) return null;
  return (
    <div
      className="shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--card))]"
      data-testid="diff-review-bar"
    >
      {saved.length > 0 && (
        <div className="flex min-h-9 flex-wrap items-center gap-x-1.5 gap-y-1 px-3 py-0.5 text-xs pointer-coarse:min-h-11">
          <MessageSquare className="size-3.5 text-[var(--fg2,var(--foreground))]" />
          <span className="font-medium whitespace-nowrap tabular-nums" aria-live="polite">
            {t(saved.length === 1 ? "diff.commentCountOne" : "diff.commentCountMany", {
              count: saved.length,
            })}
          </span>
          {elsewhere > 0 && (
            <span className="text-2xs whitespace-nowrap text-muted-foreground">
              {t("diff.inAnotherViewCount", { count: elsewhere })}
            </span>
          )}
          <div className="ml-auto flex items-center gap-1">
            <Button
              variant="ghost"
              size="sm"
              className="text-xs text-muted-foreground"
              disabled={sending}
              onClick={() => {
                const count = all.length;
                const key = count === 1 ? "diff.discardConfirmOne" : "diff.discardConfirmMany";
                if (window.confirm(t(key, { count })))
                  useDiffReviewStore.getState().clear(session.id);
              }}
            >
              {t("diff.discard")}
            </Button>
            <Button
              size="sm"
              className="bg-[var(--action,var(--foreground))] text-xs text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              disabled={sending || unsaved}
              title={t(unsaved ? "diff.sendBlocked" : "diff.sendAll")}
              onClick={send}
            >
              <SendHorizontal /> {t(sending ? "diff.sending" : "diff.send")}
            </Button>
          </div>
        </div>
      )}
      {hidden.length > 0 && (
        <div
          className={cn(
            "flex min-h-8 items-center gap-1.5 px-3 text-2xs text-muted-foreground",
            saved.length > 0 ? "pb-1.5" : "py-1",
          )}
        >
          <TriangleAlert className="size-3.5 shrink-0 text-status-waiting" />
          <span className="min-w-0 flex-1 break-words" role="status" title={t("diff.unsavedHint")}>
            {t(hidden.length === 1 ? "diff.unsavedOne" : "diff.unsavedMany", {
              count: hidden.length,
            })}{" "}
            {t(otherView ? "diff.inAnotherView" : "diff.notShownHere")}
          </span>
          {otherView && onShow && (
            <Button size="xs" variant="outline" onClick={() => onShow(otherView)}>
              {t("diff.showComment")}
            </Button>
          )}
          <Button size="xs" variant="ghost" onClick={cancelHidden}>
            {t(hidden.length === 1 ? "diff.cancelEditOne" : "diff.cancelEditMany")}
          </Button>
        </div>
      )}
    </div>
  );
}
