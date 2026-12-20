import {
  type PersonalAssistContext,
  PersonalDraft,
  type PersonalDraftStyleErrorCode,
  PersonalStyledDraft,
} from "@codeden/contracts";
import {
  openPersonalContext,
  StyleApplyRefused,
  StyleChangeRejected,
  StyleSessionEnded,
  StyleUnavailable,
} from "@/lib/api/personal-reply-style";
import {
  onPersonalAssistDiscard,
  subscribePersonalAssistAuthority,
} from "@/lib/personal-assist-authority";
import {
  createDraftStore,
  type DraftAction,
  type DraftVersion,
  openDraftState,
} from "@/lib/personal-draft-state";
import { onPersonalExamplesChanged } from "@/lib/personal-example-changes";
import { useConnectionStore } from "@/stores/connection";

const RETRYABLE: ReadonlySet<PersonalDraftStyleErrorCode> = new Set([
  "draft_pending",
  "style_pending",
  "style_unavailable",
]);

const MAX_RECONFIRMATIONS = 2;

export function isPersonalAccessLost(error: unknown) {
  return error instanceof StyleSessionEnded || error instanceof StyleUnavailable;
}

export function isDraftRequestSettled(error: unknown) {
  return (
    error instanceof StyleChangeRejected ||
    (error instanceof StyleApplyRefused && error.code !== "draft_pending")
  );
}

export async function createPersonalDraft(
  body: { clientRequestId: string; input: string },
  owner: PersonalAssistContext,
  signal: AbortSignal,
): Promise<PersonalDraft> {
  const session = await openPersonalContext(signal);
  try {
    if (
      session.context.accountId !== owner.accountId ||
      session.context.deviceId !== owner.deviceId
    )
      throw new StyleSessionEnded("Draft request belongs to another session");
    const reply = await session.request("drafts", "POST", body);
    await session.verify();
    return PersonalDraft.parse(reply);
  } finally {
    session.dispose();
  }
}

export type PersonalDraftSession = Awaited<ReturnType<typeof openPersonalDraft>>;

export async function openPersonalDraft(
  input: PersonalDraft,
  owner: PersonalAssistContext,
  signal: AbortSignal,
) {
  const draft = PersonalDraft.parse(input);
  const session = await openPersonalContext(signal);
  try {
    if (
      session.context.accountId !== owner.accountId ||
      session.context.deviceId !== owner.deviceId
    )
      throw new StyleSessionEnded("Draft belongs to another session");
    session.checkSession();
  } catch (error) {
    session.dispose();
    throw error;
  }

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
  let appliedExamples: string | null = null;
  async function readExamples() {
    const { examples } = await session.readStyle();
    return JSON.stringify(examples.map((item) => item.exampleId).sort());
  }
  async function recheck() {
    try {
      await session.verify();
      if (!checkAccess() || store.read().phase !== "applied") return;
      const current = await readExamples();
      if (checkAccess() && store.read().phase === "applied" && current !== appliedExamples)
        store.dispatch({ type: "examplesChanged" });
    } catch (error) {
      if (isPersonalAccessLost(error)) end();
      else if (checkAccess() && store.read().phase === "applied")
        store.dispatch({ type: "recheckFailed", at: store.read().version });
    }
  }
  let viewConfirmed = !document.hidden;
  const confirmationListeners = new Set<() => void>();
  function setConfirmed(next: boolean) {
    if (viewConfirmed === next) return;
    viewConfirmed = next;
    for (const listener of [...confirmationListeners]) listener();
  }
  let invalidations = 0;
  let checking = false;
  let queued = false;
  async function revalidate() {
    invalidations += 1;
    if (document.hidden || !checkAccess()) return;
    queued = true;
    if (checking) return;
    checking = true;
    try {
      while (queued && checkAccess()) {
        queued = false;
        await recheck();
      }
    } finally {
      checking = false;
      setConfirmed(!document.hidden);
    }
  }
  function visibilityChanged() {
    setConfirmed(false);
    if (document.hidden) store.dispatch({ type: "cancel" });
    else void revalidate();
  }
  const unsubscribeAuthority = subscribePersonalAssistAuthority(checkAccess);
  const unsubscribeDiscard = onPersonalAssistDiscard(end);
  const unsubscribeConnection = useConnectionStore.subscribe((next, prev) => {
    if (checkAccess() && next.socket === "open" && prev.socket !== "open") void revalidate();
  });
  const unsubscribeExamples = onPersonalExamplesChanged((accountId) => {
    if (accountId !== null && accountId !== owner.accountId) return;
    if (!checkAccess()) return;
    store.dispatch({ type: "examplesChanged" });
    if (accountId === null) void revalidate();
  });
  window.addEventListener("offline", checkAccess);
  window.addEventListener("focus", revalidate);
  window.addEventListener("pageshow", revalidate);
  document.addEventListener("visibilitychange", visibilityChanged);
  signal.addEventListener("abort", end);

  function end() {
    unsubscribeAuthority();
    unsubscribeDiscard();
    unsubscribeConnection();
    unsubscribeExamples();
    window.removeEventListener("offline", checkAccess);
    window.removeEventListener("focus", revalidate);
    window.removeEventListener("pageshow", revalidate);
    document.removeEventListener("visibilitychange", visibilityChanged);
    signal.removeEventListener("abort", end);
    session.dispose();
    store.dispatch({ type: "end" });
  }

  return {
    read: store.read,
    subscribe: store.subscribe,
    isConfirmed: () => viewConfirmed,
    subscribeConfirmed(listener: () => void) {
      confirmationListeners.add(listener);
      return () => {
        confirmationListeners.delete(listener);
      };
    },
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
      const unconfirmed: DraftAction = { type: "failed", run, notice: "unconfirmed", retry: true };
      let posted = false;
      let confirmed = invalidations;
      let outcome: DraftAction;
      try {
        const before = await readExamples();
        if (!active()) return;
        await session.verify();
        if (!active()) return;
        appliedExamples = before;
        posted = true;
        const reply = PersonalStyledDraft.safeParse(await session.request(path, "POST", {}));
        confirmed = invalidations;
        if (
          !reply.success ||
          reply.data.requestId !== draft.requestId ||
          reply.data.styledDraft === draft.draft
        )
          outcome = { type: "failed", run, notice: "invalid_reply", retry: false };
        else if (active() && (await readExamples()) !== before)
          outcome = { type: "failed", run, notice: "style_changed", retry: false };
        else outcome = { type: "styled", at, run, body: reply.data.styledDraft };
      } catch (error) {
        if (isPersonalAccessLost(error)) {
          end();
          return;
        }
        const refused = error instanceof StyleApplyRefused ? error.code : null;
        outcome = refused
          ? { type: "failed", run, notice: refused, retry: RETRYABLE.has(refused) }
          : unconfirmed;
      }
      if (posted && checkAccess()) {
        try {
          await session.verify();
          let passes = 0;
          while (outcome.type === "styled" && active() && confirmed !== invalidations) {
            if (passes === MAX_RECONFIRMATIONS) {
              outcome = unconfirmed;
              break;
            }
            passes += 1;
            confirmed = invalidations;
            if ((await readExamples()) !== appliedExamples)
              outcome = { type: "failed", run, notice: "style_changed", retry: false };
            await session.verify();
          }
        } catch (error) {
          if (isPersonalAccessLost(error)) {
            end();
            return;
          }
          outcome = unconfirmed;
        }
      }
      if (active()) store.dispatch(outcome);
    },
  };
}
