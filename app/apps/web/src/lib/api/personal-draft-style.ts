import {
  PersonalDraft,
  type PersonalDraftStyleErrorCode,
  PersonalStyledDraft,
} from "@codeden/contracts";
import {
  openPersonalContext,
  StyleApplyRefused,
  StyleSessionEnded,
  StyleUnavailable,
} from "@/lib/api/personal-reply-style";
import { useConnectionStore } from "@/stores/connection";

export type PersonalDraftPhase = "ready" | "pending" | "applied" | "closed" | "ended";
export type PersonalDraftOutcome =
  | "applied"
  | "ignored"
  | "discarded"
  | "ended"
  | "unconfirmed"
  | PersonalDraftStyleErrorCode;

export interface PersonalDraftSnapshot {
  readonly requestId: string;
  readonly revision: number;
  readonly body: string;
}

export interface PersonalDraftEditor {
  read(): PersonalDraftSnapshot | null;
  replace(body: string): PersonalDraftSnapshot;
  clear(): void;
  phaseChanged(phase: PersonalDraftPhase): void;
}

const RETRYABLE = new Set<PersonalDraftOutcome>([
  "unconfirmed",
  "draft_pending",
  "style_pending",
  "style_unavailable",
]);

function accessLost(error: unknown) {
  return error instanceof StyleSessionEnded || error instanceof StyleUnavailable;
}

export async function openPersonalDraftStyle(
  input: PersonalDraft,
  editor: PersonalDraftEditor,
  signal: AbortSignal,
) {
  const { requestId, draft } = PersonalDraft.parse(input);
  let original = editor.read();
  if (original?.requestId !== requestId || original.body !== draft)
    throw new Error("Draft was edited");
  let applied: PersonalDraftSnapshot | null = null;
  const session = await openPersonalContext(signal);
  const stale = !unchanged(original);
  session.checkSession();
  if (stale) throw new Error("Draft was edited");

  let phase: PersonalDraftPhase = "ready";
  let revoked = false;
  const is = (value: PersonalDraftPhase) => phase === value;
  function move(next: PersonalDraftPhase) {
    if (is("ended") || is(next)) return;
    phase = next;
    if (next === "closed") {
      original = null;
      applied = null;
    }
    editor.phaseChanged(next);
  }
  function close(): PersonalDraftOutcome {
    move("closed");
    return is("ended") ? "ended" : "discarded";
  }
  function interrupted(): PersonalDraftOutcome | null {
    if (!checkAccess()) return "ended";
    const current = unchanged(original);
    return is("pending") && current ? null : close();
  }
  function unchanged(expected: PersonalDraftSnapshot | null) {
    if (!expected) return false;
    try {
      const current = editor.read();
      return (
        current?.requestId === expected.requestId &&
        current.revision === expected.revision &&
        current.body === expected.body
      );
    } catch {
      return false;
    }
  }
  function release() {
    original = null;
    applied = null;
    unsubscribe();
    window.removeEventListener("offline", checkAccess);
    signal.removeEventListener("abort", dispose);
  }
  function dispose() {
    if (is("ended")) return;
    release();
    phase = "ended";
  }
  function erase() {
    const current = editor.read();
    if (current?.requestId === requestId && current.body) editor.clear();
  }
  function end() {
    if (is("ended")) return;
    if (signal.aborted) {
      dispose();
      return;
    }
    release();
    revoked = true;
    phase = "ended";
    try {
      erase();
    } finally {
      if (!signal.aborted) editor.phaseChanged("ended");
    }
  }
  function write(body: string): PersonalDraftSnapshot | null {
    try {
      return editor.replace(body);
    } catch (error) {
      const snapshot = editor.read();
      if (snapshot?.requestId === requestId && snapshot.body === body) return snapshot;
      if (!is("ended")) throw error;
      return null;
    } finally {
      if (revoked) erase();
    }
  }
  function checkAccess() {
    if (is("ended")) return false;
    try {
      session.checkSession();
      return true;
    } catch {
      end();
      return false;
    }
  }
  function restore() {
    const body = original?.body;
    const styled = applied;
    if (body === undefined || !styled) return false;
    applied = null;
    let restored = false;
    try {
      restored = unchanged(styled) && is("applied") && write(body) !== null;
    } finally {
      if (checkAccess()) move("closed");
    }
    return restored && !is("ended");
  }
  const unsubscribe = useConnectionStore.subscribe(checkAccess);
  window.addEventListener("offline", checkAccess);
  signal.addEventListener("abort", dispose);

  return {
    get phase() {
      return phase;
    },
    async apply(): Promise<PersonalDraftOutcome> {
      const source = original;
      if (!is("ready") || !source || !unchanged(source)) return "ignored";
      if (!checkAccess()) return "ended";
      if (!is("ready")) return "ignored";
      let stopped: PersonalDraftOutcome | null;
      let posting = false;
      try {
        move("pending");
        stopped = interrupted();
        if (stopped) return stopped;
        await session.verify();
        stopped = interrupted();
        if (stopped) return stopped;
        posting = true;
        const reply = PersonalStyledDraft.safeParse(
          await session.request(`drafts/${encodeURIComponent(requestId)}/apply-style`, "POST", {}),
        );
        posting = false;
        stopped = interrupted();
        if (stopped) return stopped;
        await session.verify();
        stopped = interrupted();
        if (stopped) return stopped;
        if (
          !reply.success ||
          reply.data.requestId !== requestId ||
          reply.data.styledDraft === source.body
        )
          return close();
        const snapshot = write(reply.data.styledDraft);
        checkAccess();
        if (!is("pending")) {
          if (unchanged(snapshot) && !revoked) {
            write(source.body);
            checkAccess();
          }
          return close();
        }
        applied = snapshot;
        move("applied");
        if (is("ended")) return "ended";
        return is("applied") ? "applied" : "discarded";
      } catch (error) {
        if (accessLost(error)) end();
        if (is("applied") && checkAccess()) restore();
        stopped = interrupted();
        if (stopped) return stopped;
        if (posting) {
          try {
            await session.verify();
          } catch (verifyError) {
            if (accessLost(verifyError)) end();
          }
          stopped = interrupted();
          if (stopped) return stopped;
        }
        const outcome = error instanceof StyleApplyRefused ? error.code : "unconfirmed";
        move(RETRYABLE.has(outcome) ? "ready" : "closed");
        return is("ended") ? "ended" : outcome;
      }
    },
    undo() {
      if (!is("applied") || !checkAccess() || !unchanged(applied)) return false;
      return restore();
    },
    cancel() {
      if (is("pending") && checkAccess()) move("closed");
    },
    examplesChanged() {
      if (!checkAccess()) return;
      if (is("pending")) move("closed");
      else if (is("applied")) restore();
    },
    accessRevoked: end,
  };
}
