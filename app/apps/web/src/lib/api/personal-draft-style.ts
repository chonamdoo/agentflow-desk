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
  session.checkSession();

  let phase: PersonalDraftPhase = "ready";
  const is = (value: PersonalDraftPhase) => phase === value;
  function move(next: PersonalDraftPhase) {
    phase = next;
    editor.phaseChanged(next);
  }
  function unchanged(expected: PersonalDraftSnapshot | null) {
    const current = editor.read();
    return (
      !!expected &&
      current?.requestId === expected.requestId &&
      current.revision === expected.revision &&
      current.body === expected.body
    );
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
  function end() {
    if (is("ended")) return;
    release();
    if (editor.read()?.requestId === requestId) editor.clear();
    move("ended");
  }
  function checkAccess() {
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
    const restored = body !== undefined && unchanged(applied);
    if (restored) editor.replace(body);
    applied = null;
    move("closed");
    return restored;
  }
  const unsubscribe = useConnectionStore.subscribe(checkAccess);
  window.addEventListener("offline", checkAccess);
  signal.addEventListener("abort", dispose);

  return {
    get phase() {
      return phase;
    },
    async apply(): Promise<PersonalDraftOutcome> {
      if (!is("ready") || !unchanged(original)) return "ignored";
      move("pending");
      try {
        await session.verify();
        if (!is("pending")) return "discarded";
        if (!unchanged(original)) {
          move("closed");
          return "discarded";
        }
        const reply = PersonalStyledDraft.safeParse(
          await session.request(`drafts/${encodeURIComponent(requestId)}/apply-style`, "POST", {}),
        );
        await session.verify();
        if (!is("pending")) return "discarded";
        if (
          !reply.success ||
          reply.data.requestId !== requestId ||
          reply.data.styledDraft === draft ||
          !unchanged(original)
        ) {
          move("closed");
          return "discarded";
        }
        applied = editor.replace(reply.data.styledDraft);
        move("applied");
        return "applied";
      } catch (error) {
        if (is("ended")) return "ended";
        if (error instanceof StyleSessionEnded || error instanceof StyleUnavailable) {
          end();
          return "ended";
        }
        if (!is("pending")) return "discarded";
        const outcome = error instanceof StyleApplyRefused ? error.code : "unconfirmed";
        move(RETRYABLE.has(outcome) ? "ready" : "closed");
        return outcome;
      }
    },
    undo() {
      if (!is("applied") || !checkAccess() || !unchanged(applied)) return false;
      return restore();
    },
    cancel() {
      if (is("pending")) move("closed");
    },
    examplesChanged() {
      if (is("pending")) move("closed");
      else if (is("applied")) restore();
    },
    accessRevoked: end,
  };
}
