import { afterEach, expect, it, vi } from "vitest";
import {
  createDraftStore,
  type DraftAction,
  type DraftState,
  openDraftState,
  reduceDraft,
} from "@/lib/personal-draft-state";

const owner = { accountId: "mine", deviceId: "browser" };
const original = "  목요일 오후 2시에 뵙겠습니다\n";
const styled = "좋아요, 목요일 오후 2시에 뵐게요!";
const open = () => openDraftState({ requestId: "reply-1", draft: original }, owner);

afterEach(() => vi.unstubAllGlobals());

function pendingState() {
  const ready = open();
  const run = Symbol("run");
  const pending = reduceDraft(ready, { type: "start", at: ready.version, run });
  return { ready, run, pending };
}

function appliedState() {
  const { ready, run, pending } = pendingState();
  return reduceDraft(pending, { type: "styled", at: ready.version, run, body: styled });
}

it("replaces the body and records the undo copy and revision in one transition", () => {
  const { ready, run, pending } = pendingState();
  const before = structuredClone({ body: pending.body, revision: pending.version.revision });
  const applied = reduceDraft(pending, { type: "styled", at: ready.version, run, body: styled });
  expect(applied).toMatchObject({ body: styled, original, phase: "applied", run: null });
  expect(applied.version.revision).toBe(1);
  expect({ body: pending.body, revision: pending.version.revision }).toEqual(before);
  const restored = reduceDraft(applied, { type: "undo", at: applied.version });
  expect(restored).toMatchObject({ body: original, original: null, phase: "closed" });
  expect(restored.version.revision).toBe(2);
});

it.each([
  ["account", { accountId: "other" }],
  ["device", { deviceId: "other" }],
  ["session", { session: Symbol("personal-draft") }],
  ["request", { requestId: "reply-2" }],
  ["revision", { revision: 9 }],
])("refuses every versioned replacement for another %s", (_, patch) => {
  const { ready, run, pending } = pendingState();
  const applied = appliedState();
  const at = { ...ready.version, ...patch };
  expect(reduceDraft(ready, { type: "start", at, run })).toBe(ready);
  expect(reduceDraft(pending, { type: "styled", at, run, body: styled })).toBe(pending);
  const stale = { ...applied.version, ...patch };
  expect(reduceDraft(applied, { type: "undo", at: stale })).toBe(applied);
  expect(reduceDraft(applied, { type: "edit", at: stale, body: "late" })).toBe(applied);
  expect(reduceDraft(applied, { type: "recheckFailed", at: stale })).toBe(applied);
});

it("restores the original after a failed recheck only while the style is applied", () => {
  const { ready, pending } = pendingState();
  const applied = appliedState();
  const edited = reduceDraft(applied, { type: "edit", at: applied.version, body: "newer" });
  const cancelled = reduceDraft(pending, { type: "cancel" });
  for (const state of [ready, pending, edited, cancelled])
    expect(reduceDraft(state, { type: "recheckFailed", at: state.version })).toBe(state);
  expect(reduceDraft(edited, { type: "recheckFailed", at: applied.version })).toBe(edited);
  expect(reduceDraft(applied, { type: "recheckFailed", at: applied.version })).toMatchObject({
    body: original,
    original: null,
    phase: "closed",
    notice: "recheck_failed",
  });
});

it("accepts rapid sequential edits and refuses a delayed one", () => {
  const store = createDraftStore(open());
  const first = store.read().version;
  for (const body of ["a", "ab", "abc"])
    store.dispatch({ type: "edit", at: store.read().version, body });
  expect(store.read()).toMatchObject({ body: "abc", version: { revision: 3 } });
  store.dispatch({ type: "edit", at: first, body: "delayed" });
  expect(store.read()).toMatchObject({ body: "abc", version: { revision: 3 } });
});

it("refuses an edit made against the text before the style was applied", () => {
  const applied = appliedState();
  const at = { ...applied.version, revision: 0 };
  expect(reduceDraft(applied, { type: "edit", at, body: "delayed" })).toBe(applied);
});

it("refuses a result from another run of the same revision", () => {
  const { ready, run, pending } = pendingState();
  const retry = reduceDraft(pending, { type: "failed", run, notice: "style_pending", retry: true });
  const second = reduceDraft(retry, { type: "start", at: ready.version, run: Symbol("second") });
  const late: DraftAction = { type: "styled", at: ready.version, run, body: styled };
  expect(reduceDraft(second, late)).toBe(second);
});

it("treats independently typed identical text as a newer edit", () => {
  const applied = appliedState();
  const edited = reduceDraft(applied, { type: "edit", at: applied.version, body: styled });
  expect(edited).toMatchObject({ body: styled, original: null, phase: "closed" });
  expect(edited.version.revision).toBe(2);
  expect(reduceDraft(edited, { type: "undo", at: applied.version })).toBe(edited);
  expect(reduceDraft(edited, { type: "undo", at: edited.version })).toBe(edited);
  expect(reduceDraft(edited, { type: "examplesChanged" })).toBe(edited);
});

it("does not reopen a draft typed back to its original text", () => {
  const ready = open();
  const edited = reduceDraft(ready, { type: "edit", at: ready.version, body: original });
  const start: DraftAction = { type: "start", at: edited.version, run: Symbol("run") };
  expect(edited.phase).toBe("closed");
  expect(reduceDraft(edited, start)).toBe(edited);
});

it("drops the result when identical text was typed while the request ran", () => {
  const { ready, run, pending } = pendingState();
  const edited = reduceDraft(pending, { type: "edit", at: pending.version, body: original });
  const late: DraftAction = { type: "styled", at: ready.version, run, body: styled };
  expect(reduceDraft(edited, late)).toBe(edited);
});

it.each([["ready"], ["pending"], ["applied"]])("ends for good and erases every copy", (phase) => {
  const { ready, run, pending } = pendingState();
  const states: Record<string, DraftState> = { ready, pending, applied: appliedState() };
  const state = states[phase] ?? ready;
  const ended = reduceDraft(state, { type: "end" });
  expect(ended).toMatchObject({ body: "", original: null, run: null, phase: "ended" });
  for (const action of [
    { type: "edit", at: ended.version, body: "late" },
    { type: "start", at: ended.version, run },
    { type: "styled", at: ended.version, run, body: styled },
    { type: "failed", run, notice: "unconfirmed", retry: true },
    { type: "undo", at: ended.version },
    { type: "cancel" },
    { type: "examplesChanged" },
    { type: "recheckFailed", at: ended.version },
    { type: "end" },
  ] satisfies DraftAction[])
    expect(reduceDraft(ended, action)).toBe(ended);
});

it.each([false, true])(
  "keeps an edit made synchronously during undo (observer throws: %s)",
  (throws) => {
    const report = vi.fn();
    vi.stubGlobal("reportError", report);
    const store = createDraftStore(appliedState());
    const failure = new Error("view failed");
    const seen: string[] = [];
    const stop = store.subscribe(() => {
      stop();
      store.dispatch({ type: "edit", at: store.read().version, body: original });
      store.dispatch({ type: "edit", at: store.read().version, body: "newer" });
      if (throws) throw failure;
    });
    store.subscribe(() => seen.push(store.read().body));
    const at = store.read().version;
    store.dispatch({ type: "undo", at });
    store.dispatch({ type: "undo", at });
    expect(store.read()).toMatchObject({ body: "newer", original: null, phase: "closed" });
    expect(store.read().version.revision).toBe(4);
    expect(seen.at(-1)).toBe("newer");
    expect(report.mock.calls).toEqual(throws ? [[failure]] : []);
  },
);

it("stays erased when access ends synchronously while the style is applied", () => {
  const { ready, run, pending } = pendingState();
  const store = createDraftStore(pending);
  store.subscribe(() => store.dispatch({ type: "end" }));
  store.dispatch({ type: "styled", at: ready.version, run, body: styled });
  expect(store.read()).toMatchObject({ body: "", original: null, phase: "ended" });
});
