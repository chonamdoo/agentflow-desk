import type { VisionResponse } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  compareVisionRevOrder,
  createVisionEditorState,
  latestVisionResponse,
  parseVisionRev,
  reduceVisionEditorState,
  selectVisionEditorView,
} from "@/lib/vision-editor-state";

function makeDoc(vision: string, seq: number, overrides?: Partial<VisionResponse>): VisionResponse {
  return {
    projectId: "p-1",
    path: ".agent-flow/VISION.md",
    exists: true,
    vision,
    rev: `v1:boot00000001:${seq}:1:${"a".repeat(60)}${String(seq).padStart(4, "0")}`,
    ...overrides,
  };
}

describe("vision-editor-state", () => {
  it("parses and compares same-boot server revisions monotonically", () => {
    const rev0 = makeDoc("A", 0).rev;
    const rev1 = makeDoc("B", 1).rev;
    const revOtherBoot = `v1:boot99999999:0:1:${"b".repeat(64)}`;

    expect(parseVisionRev(rev0)).toEqual({ bootId: "boot00000001", seq: 0 });
    expect(compareVisionRevOrder(rev0, rev1)).toBe("older");
    expect(compareVisionRevOrder(rev1, rev0)).toBe("newer");
    expect(compareVisionRevOrder(rev1, rev1)).toBe("equal");
    expect(compareVisionRevOrder(revOtherBoot, rev1)).toBe("incomparable");

    expect(latestVisionResponse(makeDoc("B", 1), makeDoc("A", 0)).vision).toBe("B");
    expect(latestVisionResponse(makeDoc("A", 0), makeDoc("B", 1)).vision).toBe("B");
  });

  it("drops delayed GET(A) arriving after PUT(B) succeeds regardless of GET start order", () => {
    const docA = makeDoc("# Vision A", 1);
    const docB = makeDoc("# Vision B", 2);

    let state = createVisionEditorState("p-1");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 1, doc: docA });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "# Vision B" });
    state = reduceVisionEditorState(state, { type: "save_started", saveGen: 2 });

    state = reduceVisionEditorState(state, { type: "read_started", readGen: 3 });

    state = reduceVisionEditorState(state, {
      type: "save_succeeded",
      saveGen: 2,
      commitGen: 4,
      submittedText: "# Vision B",
      doc: docB,
    });
    expect(selectVisionEditorView(state)).toMatchObject({
      savedText: "# Vision B",
      draftText: "# Vision B",
      dirty: false,
      isFetching: false,
      isSaving: false,
    });

    const afterDelayedGet = reduceVisionEditorState(state, {
      type: "read_succeeded",
      readGen: 3,
      doc: docA,
    });
    expect(afterDelayedGet.serverDoc).toEqual(docB);
    expect(selectVisionEditorView(afterDelayedGet)).toMatchObject({
      savedText: "# Vision B",
      draftText: "# Vision B",
      dirty: false,
    });

    const docARestarted = makeDoc("# Vision A", 0, {
      rev: `v1:boot_restarted:0:1:${"c".repeat(64)}`,
    });
    const afterRestartedDelayedGet = reduceVisionEditorState(state, {
      type: "read_succeeded",
      readGen: 3,
      doc: docARestarted,
    });
    expect(afterRestartedDelayedGet.serverDoc).toEqual(docB);
  });

  it("keeps an undo to the original text through a pending save and conflict", () => {
    const original = makeDoc("A", 1);
    let state = createVisionEditorState("p-1");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 1, doc: original });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "B" });
    state = reduceVisionEditorState(state, { type: "save_started", saveGen: 2 });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "A" });
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 3 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 3, doc: original });
    const conflict = reduceVisionEditorState(state, {
      type: "save_conflict",
      saveGen: 2,
      commitGen: 4,
      submittedText: "B",
      expectedRev: original.rev,
      latestDoc: makeDoc("C", 2),
      message: "Save conflict",
    });
    expect(selectVisionEditorView(conflict)).toMatchObject({
      savedText: "C",
      draftText: "A",
      dirty: true,
      hasConflict: true,
    });
    const success = reduceVisionEditorState(state, {
      type: "save_succeeded",
      saveGen: 2,
      commitGen: 4,
      submittedText: "B",
      doc: makeDoc("B", 2),
    });
    expect(selectVisionEditorView(success)).toMatchObject({
      savedText: "B",
      draftText: "A",
      dirty: true,
    });
  });

  it("preserves user draft on 409 save_conflict and adopts winner rev for subsequent review", () => {
    const docA = makeDoc("# Vision A", 1);
    const docWinnerB = makeDoc("# Vision B (winner)", 2);

    let state = createVisionEditorState("p-1");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 1, doc: docA });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "# Vision C (loser)" });
    state = reduceVisionEditorState(state, { type: "review_toggled", open: true });
    state = reduceVisionEditorState(state, { type: "save_started", saveGen: 2 });

    state = reduceVisionEditorState(state, {
      type: "save_conflict",
      saveGen: 2,
      commitGen: 3,
      submittedText: "# Vision C (loser)",
      expectedRev: docA.rev,
      latestDoc: docWinnerB,
      message: "Save conflict: another change was saved first.",
    });

    expect(state.serverDoc).toEqual(docWinnerB);
    expect(state.draft?.text).toBe("# Vision C (loser)");
    expect(state.reviewOpen).toBe(false);
    expect(state.conflict?.kind).toBe("save_conflict");
    expect(selectVisionEditorView(state)).toMatchObject({
      savedText: "# Vision B (winner)",
      draftText: "# Vision C (loser)",
      dirty: true,
      hasConflict: true,
      canReview: true,
    });

    const staleGetAfterConflict = reduceVisionEditorState(state, {
      type: "read_succeeded",
      readGen: 2,
      doc: docA,
    });
    expect(staleGetAfterConflict.serverDoc).toEqual(docWinnerB);
    expect(staleGetAfterConflict.draft?.text).toBe("# Vision C (loser)");

    const afterDiscard = reduceVisionEditorState(state, { type: "discard_draft" });
    expect(selectVisionEditorView(afterDiscard)).toMatchObject({
      savedText: "# Vision B (winner)",
      draftText: "# Vision B (winner)",
      dirty: false,
      hasConflict: false,
    });
  });

  it("preserves edits typed while a PUT is in flight and rebases onto the saved revision", () => {
    const docA = makeDoc("# A", 1);
    const docB = makeDoc("# B", 2);

    let state = createVisionEditorState("p-1");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 1, doc: docA });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "# B" });
    state = reduceVisionEditorState(state, { type: "save_started", saveGen: 2 });
    state = reduceVisionEditorState(state, { type: "draft_changed", text: "# B + extra" });
    state = reduceVisionEditorState(state, {
      type: "save_succeeded",
      saveGen: 2,
      commitGen: 3,
      submittedText: "# B",
      doc: docB,
    });

    expect(state.serverDoc).toEqual(docB);
    expect(state.draft).toEqual({
      baseRev: docB.rev,
      baseText: "# B",
      text: "# B + extra",
    });
    expect(selectVisionEditorView(state)).toMatchObject({
      savedText: "# B",
      draftText: "# B + extra",
      dirty: true,
      hasConflict: false,
    });
  });

  it("ignores stale out-of-order GET responses and stale read failures", () => {
    const doc1 = makeDoc("# V1", 1);
    const doc2 = makeDoc("# V2", 2);

    let state = createVisionEditorState("p-1");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 2 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 2, doc: doc2 });

    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 1, doc: doc1 });
    expect(state.serverDoc).toEqual(doc2);

    state = reduceVisionEditorState(state, {
      type: "read_failed",
      readGen: 1,
      message: "stale timeout",
    });
    expect(state.readError).toBeNull();
    expect(state.serverDoc).toEqual(doc2);
  });

  it("blocks delayed Project A response after switching to Project B via read generation floor", () => {
    const docA = makeDoc("# Project A Vision", 1, { projectId: "p-a" });
    const docB = makeDoc("# Project B Vision", 1, { projectId: "p-b" });

    let state = createVisionEditorState("p-a");
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 1 });
    state = reduceVisionEditorState(state, {
      type: "project_switched",
      projectId: "p-b",
      switchGen: 2,
    });
    state = reduceVisionEditorState(state, { type: "read_started", readGen: 3 });
    state = reduceVisionEditorState(state, { type: "read_succeeded", readGen: 3, doc: docB });
    expect(selectVisionEditorView(state)).toMatchObject({
      savedText: "# Project B Vision",
      draftText: "# Project B Vision",
      dirty: false,
    });

    const afterDelayedA = reduceVisionEditorState(state, {
      type: "read_succeeded",
      readGen: 1,
      doc: docA,
    });
    expect(afterDelayedA.projectId).toBe("p-b");
    expect(afterDelayedA.serverDoc).toEqual(docB);

    const afterSpoofedGen = reduceVisionEditorState(afterDelayedA, {
      type: "read_succeeded",
      readGen: 1,
      doc: makeDoc("# Stale Same Project", 0, { projectId: "p-b" }),
    });
    expect(afterSpoofedGen.serverDoc).toEqual(docB);
  });
});
