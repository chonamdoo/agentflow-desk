import {
  type PersonalAssistContext,
  PersonalDraft,
  type PersonalDraftStyleErrorCode,
  PersonalStyledDraft,
} from "@codeden/contracts";
import {
  onPersonalExamplesChanged,
  openPersonalContext,
  StyleApplyRefused,
  StyleSessionEnded,
  StyleUnavailable,
} from "@/lib/api/personal-reply-style";
import { createDraftStore, type DraftVersion, openDraftState } from "@/lib/personal-draft-state";
import { useConnectionStore } from "@/stores/connection";

const RETRYABLE: ReadonlySet<PersonalDraftStyleErrorCode> = new Set([
  "draft_pending",
  "style_pending",
  "style_unavailable",
]);

export function isPersonalAccessLost(error: unknown) {
  return error instanceof StyleSessionEnded || error instanceof StyleUnavailable;
}

export type PersonalDraftSession = Awaited<ReturnType<typeof openPersonalDraft>>;

export async function openPersonalDraft(
  input: PersonalDraft,
  owner: PersonalAssistContext,
  signal: AbortSignal,
) {
  const draft = PersonalDraft.parse(input);
  const session = await openPersonalContext(signal);
  if (session.context.accountId !== owner.accountId || session.context.deviceId !== owner.deviceId)
    throw new StyleSessionEnded("Draft belongs to another session");
  session.checkSession();

  const store = createDraftStore(openDraftState(draft, owner));
  const path = `drafts/${encodeURIComponent(draft.requestId)}/apply-style`;

  function checkAccess() {
    if (store.read().phase === "ended") return false;
    try {
      session.checkSession();
      return true;
    } catch {
      end();
      return false;
    }
  }
  function leaveScreen() {
    if (document.hidden) store.dispatch({ type: "cancel" });
  }
  const unsubscribeConnection = useConnectionStore.subscribe(checkAccess);
  const unsubscribeExamples = onPersonalExamplesChanged((accountId) => {
    if (accountId === owner.accountId && checkAccess()) store.dispatch({ type: "examplesChanged" });
  });
  window.addEventListener("offline", checkAccess);
  document.addEventListener("visibilitychange", leaveScreen);
  signal.addEventListener("abort", end);

  function end() {
    unsubscribeConnection();
    unsubscribeExamples();
    window.removeEventListener("offline", checkAccess);
    document.removeEventListener("visibilitychange", leaveScreen);
    signal.removeEventListener("abort", end);
    store.dispatch({ type: "end" });
  }

  return {
    read: store.read,
    subscribe: store.subscribe,
    end,
    edit(at: DraftVersion, body: string) {
      if (checkAccess()) store.dispatch({ type: "edit", at, body });
    },
    undo(at: DraftVersion) {
      if (checkAccess()) store.dispatch({ type: "undo", at });
    },
    cancel() {
      if (checkAccess()) store.dispatch({ type: "cancel" });
    },
    async apply(at: DraftVersion): Promise<void> {
      if (!checkAccess()) return;
      const run = Symbol("apply-style");
      const active = () => checkAccess() && store.read().run === run;
      store.dispatch({ type: "start", at, run });
      if (!active()) return;
      let posting = false;
      try {
        await session.verify();
        if (!active()) return;
        posting = true;
        const reply = PersonalStyledDraft.safeParse(await session.request(path, "POST", {}));
        posting = false;
        if (!active()) return;
        await session.verify();
        if (!active()) return;
        if (
          !reply.success ||
          reply.data.requestId !== draft.requestId ||
          reply.data.styledDraft === draft.draft
        ) {
          store.dispatch({ type: "failed", run, notice: "invalid_reply", retry: false });
          return;
        }
        store.dispatch({ type: "styled", at, run, body: reply.data.styledDraft });
      } catch (error) {
        if (isPersonalAccessLost(error)) {
          end();
          return;
        }
        if (!active()) return;
        if (posting) {
          try {
            await session.verify();
          } catch (verifyError) {
            if (isPersonalAccessLost(verifyError)) {
              end();
              return;
            }
          }
          if (!active()) return;
        }
        const refused = error instanceof StyleApplyRefused ? error.code : null;
        store.dispatch({
          type: "failed",
          run,
          notice: refused ?? "unconfirmed",
          retry: refused === null || RETRYABLE.has(refused),
        });
      }
    },
  };
}
