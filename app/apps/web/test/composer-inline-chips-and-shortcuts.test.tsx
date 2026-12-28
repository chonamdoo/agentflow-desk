import type { ReasoningEffort } from "@codeden/contracts";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { describe, expect, it, vi } from "vitest";
import { AttachmentStrip, filesToAttachments } from "@/components/composer/attachments";
import { ComposerBox } from "@/components/composer/composer-box";
import {
  applyDictationToDoc,
  type ComposerDocument,
  createDocHistory,
  deleteBackwardAtomic,
  deleteForwardAtomic,
  imageRankOf,
  insertFilesAtBoundary,
  isBijectionValid,
  isStrictlyEmptyDoc,
  pushDocHistory,
  redoDocHistory,
  removeAttachmentAtomic,
  replaceRangeAtomic,
  resolveDocument,
  serializeSegments,
  triggerSliceAtCaret,
  undoDocHistory,
} from "@/components/composer/composer-document";
import {
  canCycleEffort,
  createEffortCycleGuard,
  detectEffortOverlayOwner,
  getEffortShortcutLabel,
  isExactShiftArrowUp,
  nextEffortLevel,
} from "@/components/composer/effort-shortcut";
import { ComposerInlineEditor } from "@/components/composer/inline-chip-editor";
import { ComposerEffortKeycap } from "@/components/ui/composer-inline-chip";
import { createMockClient } from "@/lib/api/mock";
import { formatCombo } from "@/lib/shortcuts";
import {
  type ComposerAttachment,
  getDraft,
  restoreFailedDraft,
  useComposerStore,
} from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function imgAtt(
  id: string,
  name: string,
  mediaType: "image/png" | "image/jpeg" | "image/gif" | "image/webp" = "image/png",
): ComposerAttachment {
  return {
    id,
    type: "image",
    name,
    mediaType,
    data: "iVBORw0KGgo=",
    previewUrl: "data:image/png;base64,iVBORw0KGgo=",
  };
}

function fileAtt(id: string, name: string, mediaType = "application/pdf"): ComposerAttachment {
  return {
    id,
    type: "file",
    name,
    path: name,
    mediaType,
    data: btoa("pdf"),
  };
}

function emptyDoc(text = ""): ComposerDocument {
  return {
    segments: text.length > 0 ? [{ kind: "text", text }] : [],
    attachments: [],
    selection: { anchor: text.length, focus: text.length },
  };
}

describe("Composer document invariants A1-A5", () => {
  it("inserts image chips at the exact boundary and renumbers atomically on middle delete (A1, A2, A3)", () => {
    const start = emptyDoc("왼쪽오른쪽");
    const step1 = insertFilesAtBoundary(
      start,
      [imgAtt("a", "A.png"), imgAtt("b", "B.png"), imgAtt("c", "C.png")],
      2,
    );
    expect(step1.rejectedCount).toBe(0);
    expect(serializeSegments(step1.doc.segments, step1.doc.attachments)).toBe(
      "왼쪽[Image #1][Image #2][Image #3]오른쪽",
    );
    expect(step1.doc.selection).toEqual({ anchor: 5, focus: 5 });
    expect(isBijectionValid(step1.doc)).toBe(true);

    const afterDeleteB = removeAttachmentAtomic(step1.doc, "b");
    expect(afterDeleteB.attachments.map((a) => a.id)).toEqual(["a", "c"]);
    expect(imageRankOf(afterDeleteB.attachments, "a")).toBe(1);
    expect(imageRankOf(afterDeleteB.attachments, "c")).toBe(2);
    expect(imageRankOf(afterDeleteB.attachments, "b")).toBeNull();
    expect(serializeSegments(afterDeleteB.segments, afterDeleteB.attachments)).toBe(
      "왼쪽[Image #1][Image #2]오른쪽",
    );
    expect(isBijectionValid(afterDeleteB)).toBe(true);

    const afterInsertD = insertFilesAtBoundary(afterDeleteB, [imgAtt("d", "D.png")], 2);
    expect(serializeSegments(afterInsertD.doc.segments, afterInsertD.doc.attachments)).toBe(
      "왼쪽[Image #3][Image #1][Image #2]오른쪽",
    );
    expect(imageRankOf(afterInsertD.doc.attachments, "a")).toBe(1);
    expect(imageRankOf(afterInsertD.doc.attachments, "c")).toBe(2);
    expect(imageRankOf(afterInsertD.doc.attachments, "d")).toBe(3);
    expect(isBijectionValid(afterInsertD.doc)).toBe(true);
  });

  it("fails bijection for 0-chip numberable images and preserves chips across dictation", () => {
    const missingChip: ComposerDocument = {
      segments: [{ kind: "text", text: "no chip here" }],
      attachments: [imgAtt("a", "A.png")],
      selection: { anchor: 0, focus: 0 },
    };
    expect(isBijectionValid(missingChip)).toBe(false);

    const inserted = insertFilesAtBoundary(emptyDoc("hello "), [imgAtt("a", "A.png")], 6).doc;
    const dictated = applyDictationToDoc(inserted, "hello [Image #1] world", "hello [Image #1]");
    expect(dictated).not.toBeNull();
    expect(dictated?.attachments).toHaveLength(1);
    expect(serializeSegments(dictated!.segments, dictated!.attachments)).toBe(
      "hello [Image #1] world",
    );
    expect(isBijectionValid(dictated!)).toBe(true);

    const reverted = applyDictationToDoc(dictated!, "hello [Image #1]", "hello [Image #1] world");
    expect(reverted).not.toBeNull();
    expect(reverted?.attachments).toHaveLength(1);
    expect(serializeSegments(reverted!.segments, reverted!.attachments)).toBe("hello [Image #1]");
  });

  it("inserts chips in bijection from addAttachments without explicit boundary and restores segments", () => {
    const key = "bijection-test";
    const store = useComposerStore.getState();
    store.clear(key);
    store.setText(key, "before");
    store.addAttachments(key, [imgAtt("a", "A.png")]);
    const afterAdd = getDraft(useComposerStore.getState(), key);
    expect(afterAdd.text).toBe("before[Image #1]");
    expect(afterAdd.segments).toEqual([
      { kind: "text", text: "before" },
      { kind: "chip", id: "a" },
    ]);

    store.clear(key);
    restoreFailedDraft(key, afterAdd);
    const restored = getDraft(useComposerStore.getState(), key);
    expect(restored.text).toBe("before[Image #1]");
    expect(restored.segments).toEqual(afterAdd.segments);
    expect(restored.attachments.map((x) => x.id)).toEqual(["a"]);
    store.clear(key);
  });

  it("blocks 5th attachment and leaves non-image files unnumbered (A1, A3)", async () => {
    const doc0 = emptyDoc("hello");
    const step1 = insertFilesAtBoundary(
      doc0,
      [
        imgAtt("a", "A.png"),
        fileAtt("f1", "notes.pdf"),
        imgAtt("b", "B.jpeg", "image/jpeg"),
        fileAtt("f2", "raw.heic", "image/heic"),
        imgAtt("c", "C.webp", "image/webp"),
      ],
      5,
    );
    expect(step1.accepted.map((x) => x.id)).toEqual(["a", "f1", "b", "f2"]);
    expect(step1.rejectedCount).toBe(1);
    expect(imageRankOf(step1.doc.attachments, "a")).toBe(1);
    expect(imageRankOf(step1.doc.attachments, "f1")).toBeNull();
    expect(imageRankOf(step1.doc.attachments, "b")).toBe(2);
    expect(imageRankOf(step1.doc.attachments, "f2")).toBeNull();
    expect(serializeSegments(step1.doc.segments, step1.doc.attachments)).toBe(
      "hello[Image #1][Image #2]",
    );
    expect(isBijectionValid(step1.doc)).toBe(true);

    const files = Array.from(
      { length: 5 },
      (_, idx) => new File([`data-${idx}`], `img-${idx}.png`, { type: "image/png" }),
    );
    const result = await filesToAttachments(files, []);
    expect(result.attachments).toHaveLength(4);
    expect(result.issues.some((i) => i.code === "max_count")).toBe(true);
    expect(result.issues.find((i) => i.code === "max_count")?.message).toBe(
      "파일은 4개까지 붙일 수 있어요. 1개는 붙이지 못했어요.",
    );
  });

  it("never auto-links user-typed literal [Image #1] text into a chip (A2, A5)", () => {
    const typed = emptyDoc("typed [Image #1] literal ");
    const added = insertFilesAtBoundary(typed, [imgAtt("a", "A.png"), imgAtt("b", "B.png")], 25);
    expect(serializeSegments(added.doc.segments, added.doc.attachments)).toBe(
      "typed [Image #1] literal [Image #1][Image #2]",
    );
    const afterRemoveA = removeAttachmentAtomic(added.doc, "a");
    expect(afterRemoveA.attachments.map((x) => x.id)).toEqual(["b"]);
    expect(serializeSegments(afterRemoveA.segments, afterRemoveA.attachments)).toBe(
      "typed [Image #1] literal [Image #1]",
    );
    expect(isBijectionValid(afterRemoveA)).toBe(true);
  });

  it("atomically deletes chip + attachment via Backspace, Delete, and range overwrite (A2)", () => {
    const inserted = insertFilesAtBoundary(
      emptyDoc("XY"),
      [imgAtt("a", "A.png"), imgAtt("b", "B.png")],
      1,
    );
    const afterBackspace = deleteBackwardAtomic({
      ...inserted.doc,
      selection: { anchor: 3, focus: 3 },
    });
    expect(afterBackspace.attachments.map((a) => a.id)).toEqual(["a"]);
    expect(serializeSegments(afterBackspace.segments, afterBackspace.attachments)).toBe(
      "X[Image #1]Y",
    );

    const afterDelete = deleteForwardAtomic({
      ...afterBackspace,
      selection: { anchor: 1, focus: 1 },
    });
    expect(afterDelete.attachments).toHaveLength(0);
    expect(serializeSegments(afterDelete.segments, afterDelete.attachments)).toBe("XY");

    const overwritten = replaceRangeAtomic(inserted.doc, 1, 3, "Z");
    expect(overwritten.attachments).toHaveLength(0);
    expect(serializeSegments(overwritten.segments, overwritten.attachments)).toBe("XZY");
  });

  it("preserves text + chip + attachment bijection across Undo/Redo and clears Redo on new edit (A4)", () => {
    let history = createDocHistory();
    const d0 = emptyDoc("가🙂나");
    history = pushDocHistory(history, d0);
    const d1 = insertFilesAtBoundary(d0, [imgAtt("a", "A.png"), imgAtt("b", "B.png")], 3).doc;
    history = pushDocHistory(history, d1);
    const d2 = removeAttachmentAtomic(d1, "a");

    const u1 = undoDocHistory(history, d2);
    expect(u1).not.toBeNull();
    expect(u1?.doc.attachments.map((x) => x.id)).toEqual(["a", "b"]);
    expect(serializeSegments(u1?.doc.segments ?? [], u1?.doc.attachments ?? [])).toBe(
      "가🙂[Image #1][Image #2]나",
    );
    expect(isBijectionValid(u1!.doc)).toBe(true);

    const r1 = redoDocHistory(u1!.history, u1!.doc);
    expect(r1).not.toBeNull();
    expect(r1?.doc.attachments.map((x) => x.id)).toEqual(["b"]);
    expect(serializeSegments(r1?.doc.segments ?? [], r1?.doc.attachments ?? [])).toBe(
      "가🙂[Image #1]나",
    );

    const nextHist = pushDocHistory(u1!.history, u1!.doc);
    expect(redoDocHistory(nextHist, emptyDoc("new"))).toBeNull();
  });

  it("breaks @ and / trigger detection at chip boundaries and checks strict emptiness", () => {
    const doc = insertFilesAtBoundary(emptyDoc("@foo"), [imgAtt("a", "A.png")], 4).doc;
    const withAfter = replaceRangeAtomic(doc, 5, 5, "bar");
    expect(triggerSliceAtCaret(withAfter.segments, 8).text).toBe("bar");
    expect(isStrictlyEmptyDoc(emptyDoc(""))).toBe(true);
    expect(isStrictlyEmptyDoc(emptyDoc(" "))).toBe(false);
    expect(isStrictlyEmptyDoc(emptyDoc("\n"))).toBe(false);
    expect(isStrictlyEmptyDoc(insertFilesAtBoundary(emptyDoc(""), [imgAtt("a", "A.png")], 0).doc)).toBe(
      false,
    );
  });
});

describe("Reasoning effort shortcut invariants K1-K5", () => {
  const levels: readonly ReasoningEffort[] = ["low", "medium", "high"];

  it("formats OS-specific labels accurately (K5)", () => {
    expect(getEffortShortcutLabel({ mac: true })).toBe("⇧↑");
    expect(getEffortShortcutLabel({ mac: false })).toBe("Shift+↑");
    expect(formatCombo("shift+arrowup", { mac: true })).toBe("⇧↑");
    expect(formatCombo("shift+arrowup", { mac: false })).toBe("Shift+↑");
  });

  it("matches exact Shift+ArrowUp on both Mac and Windows and rejects modifiers/IME/repeat (K1, K2, K5)", () => {
    const base = {
      key: "ArrowUp",
      shiftKey: true,
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      repeat: false,
      isComposing: false,
    };
    expect(isExactShiftArrowUp(base)).toBe(true);
    expect(isExactShiftArrowUp({ ...base, repeat: true })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, isComposing: true })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, keyCode: 229 })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, key: "Process" })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, metaKey: true })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, ctrlKey: true })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, altKey: true })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, shiftKey: false })).toBe(false);
    expect(isExactShiftArrowUp({ ...base, getModifierState: (k) => k === "AltGraph" })).toBe(false);
  });

  it("blocks cycling on whitespace, attachments, overlays, IME, selection, and locked states (K2)", () => {
    const ready = {
      focused: true,
      overlayOwner: "none" as const,
      imeComposing: false,
      locked: false,
      rawTextLength: 0,
      attachmentCount: 0,
      pendingAttachmentCount: 0,
      selectionCollapsed: true,
      pendingChange: false,
      levels,
      currentEffort: "medium" as const,
    };
    expect(canCycleEffort(ready)).toBe(true);
    expect(canCycleEffort({ ...ready, rawTextLength: 1 })).toBe(false);
    expect(canCycleEffort({ ...ready, attachmentCount: 1 })).toBe(false);
    expect(canCycleEffort({ ...ready, pendingAttachmentCount: 1 })).toBe(false);
    expect(canCycleEffort({ ...ready, selectionCollapsed: false })).toBe(false);
    expect(canCycleEffort({ ...ready, imeComposing: true })).toBe(false);
    expect(canCycleEffort({ ...ready, locked: true })).toBe(false);
    expect(canCycleEffort({ ...ready, overlayOwner: "picker" })).toBe(false);
    expect(canCycleEffort({ ...ready, overlayOwner: "modal" })).toBe(false);
    expect(canCycleEffort({ ...ready, pendingChange: true })).toBe(false);
    expect(canCycleEffort({ ...ready, levels: ["high"] })).toBe(false);
    expect(canCycleEffort({ ...ready, levels: [] })).toBe(false);
  });

  it("cycles strictly within supported levels and wraps around (K3)", () => {
    expect(nextEffortLevel(levels, "low")).toBe("medium");
    expect(nextEffortLevel(levels, "medium")).toBe("high");
    expect(nextEffortLevel(levels, "high")).toBe("low");
    expect(nextEffortLevel(["low"], "low")).toBeNull();
    expect(nextEffortLevel(levels, "max")).toBeNull();
  });

  it("enforces per-press hold guard and target-switch generation guard (K1, K4)", () => {
    const guard = createEffortCycleGuard("session-a|acct-1|m1");
    const t1 = guard.beginPress();
    expect(t1).not.toBeNull();
    expect(guard.beginPress()).toBeNull();
    expect(guard.isCurrent(t1!)).toBe(true);

    guard.syncTarget("session-b|acct-1|m1");
    expect(guard.isCurrent(t1!)).toBe(false);
    expect(guard.isPending()).toBe(false);

    guard.releaseKey();
    const t2 = guard.beginPress();
    expect(t2).not.toBeNull();
    expect(t2!.generation).toBeGreaterThan(t1!.generation);
    expect(guard.isCurrent(t2!)).toBe(true);
    guard.settle(t2!);
    expect(guard.isPending()).toBe(false);
  });
});

describe("Composer UI components (AttachmentStrip, ComposerInlineEditor, ComposerEffortKeycap)", () => {
  it("renders #1-#4 badges on images only and handles remove click", () => {
    const onRemove = vi.fn();
    const items = [
      imgAtt("a", "first.png"),
      fileAtt("f", "doc.pdf"),
      imgAtt("b", "second.jpg", "image/jpeg"),
    ];
    const prevLang = useLocaleStore.getState().language;
    useLocaleStore.setState({ language: "ko" });
    try {
      render(<AttachmentStrip items={items} onRemove={onRemove} />);
      const badges = screen.getAllByTestId("attachment-rank-badge");
      expect(badges.map((b) => b.textContent)).toEqual(["#1", "#2"]);

      fireEvent.click(screen.getByRole("button", { name: "이미지 2, second.jpg 빼기" }));
      expect(onRemove).toHaveBeenCalledWith("b");
    } finally {
      useLocaleStore.setState({ language: prevLang });
    }
  });

  it("shows and clears drop caret on dragover/dragleave/blur and passes dropped files", () => {
    const onDropFiles = vi.fn();
    const doc = insertFilesAtBoundary(emptyDoc("hello"), [imgAtt("a", "A.png")], 5).doc;
    render(
      <ComposerInlineEditor
        doc={doc}
        onDocChange={vi.fn()}
        onDropFiles={onDropFiles}
        ariaLabel="메시지"
        testId="editor-test"
      />,
    );
    const editor = screen.getByTestId("editor-test");
    const wrap = editor.parentElement!;
    const file = new File(["png"], "drop.png", { type: "image/png" });
    fireEvent.dragOver(wrap, {
      clientX: 10,
      clientY: 10,
      dataTransfer: { files: [file], types: ["Files"], dropEffect: "none" },
    });
    expect(screen.getByTestId("composer-drop-caret")).toBeTruthy();

    fireEvent.dragLeave(wrap, { relatedTarget: document.body });
    expect(screen.queryByTestId("composer-drop-caret")).toBeNull();

    fireEvent.dragOver(wrap, {
      clientX: 10,
      clientY: 10,
      dataTransfer: { files: [file], types: ["Files"], dropEffect: "none" },
    });
    fireEvent.drop(wrap, {
      clientX: 10,
      clientY: 10,
      dataTransfer: { files: [file], types: ["Files"] },
    });
    expect(screen.queryByTestId("composer-drop-caret")).toBeNull();
    expect(onDropFiles).toHaveBeenCalledTimes(1);
    expect(onDropFiles.mock.calls[0]?.[0]).toEqual([file]);
  });

  it("renders Mac and Windows effort keycaps", () => {
    const { rerender } = render(<ComposerEffortKeycap label={getEffortShortcutLabel({ mac: true })} />);
    expect(screen.getByTestId("composer-effort-keycap").textContent).toBe("⇧↑");
    rerender(<ComposerEffortKeycap label={getEffortShortcutLabel({ mac: false })} />);
    expect(screen.getByTestId("composer-effort-keycap").textContent).toBe("Shift+↑");
  });

  it("localizes aria-labels for ko and en and detects open popover/question overlays", () => {
    const prevLang = useLocaleStore.getState().language;
    useLocaleStore.setState({ language: "en" });
    try {
      render(<AttachmentStrip items={[imgAtt("a", "shot.png"), fileAtt("f", "doc.pdf")]} onRemove={vi.fn()} />);
      expect(screen.getByRole("button", { name: "Remove image 1, shot.png" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Remove doc.pdf" })).toBeTruthy();
    } finally {
      useLocaleStore.setState({ language: prevLang });
    }

    expect(detectEffortOverlayOwner(false)).toBe("none");
    expect(detectEffortOverlayOwner(true)).toBe("suggest");
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    menu.setAttribute("data-state", "open");
    document.body.appendChild(menu);
    expect(detectEffortOverlayOwner(false)).toBe("picker");
    menu.remove();

    const qDock = document.createElement("div");
    qDock.setAttribute("data-testid", "nara-question-dock");
    qDock.setAttribute("data-question-dock-expanded", "true");
    document.body.appendChild(qDock);
    expect(detectEffortOverlayOwner(false)).toBe("question");
    qDock.remove();
  });

  it("renumbers live DOM chips immediately when first chip is removed and deduplicates trailing input after compositionend", () => {
    const onDocChange = vi.fn();
    const doc = insertFilesAtBoundary(
      emptyDoc(""),
      [imgAtt("a", "A.png"), imgAtt("b", "B.png")],
      0,
    ).doc;
    const { rerender } = render(
      <ComposerInlineEditor
        doc={doc}
        onDocChange={onDocChange}
        onDropFiles={vi.fn()}
        ariaLabel="메시지"
        testId="renumber-editor"
      />,
    );
    const editor = screen.getByTestId("renumber-editor");
    expect(editor.textContent).toBe("[Image #1][Image #2]");

    const afterRemove = removeAttachmentAtomic(doc, "a");
    rerender(
      <ComposerInlineEditor
        doc={afterRemove}
        onDocChange={onDocChange}
        onDropFiles={vi.fn()}
        ariaLabel="메시지"
        testId="renumber-editor"
      />,
    );
    expect(editor.textContent).toBe("[Image #1]");
    const chip = editor.querySelector("[data-composer-chip]");
    expect(chip?.getAttribute("data-image-rank")).toBe("1");

    fireEvent.compositionStart(editor);
    fireEvent.compositionEnd(editor);
    const callsAfterEnd = onDocChange.mock.calls.length;
    fireEvent.input(editor);
    expect(onDocChange.mock.calls.length).toBe(callsAfterEnd);
  });

  it("preserves all failed draft attachments on restoreFailedDraft even when combined size exceeds total limit", () => {
    const key = "restore-total-size-overflow";
    const sevenMbBase64 = "A".repeat(4 * Math.ceil((7 * 1024 * 1024) / 3));
    const liveImg: ComposerAttachment = {
      id: "live-big",
      type: "image",
      name: "live.png",
      mediaType: "image/png",
      data: sevenMbBase64,
      previewUrl: "data:image/png;base64,AAAA",
    };
    const failedImg: ComposerAttachment = {
      id: "failed-big",
      type: "image",
      name: "failed.png",
      mediaType: "image/png",
      data: sevenMbBase64,
      previewUrl: "data:image/png;base64,AAAA",
    };

    const liveDoc = insertFilesAtBoundary(emptyDoc("new typing "), [liveImg], 11).doc;
    const rejectedByDefault = insertFilesAtBoundary(liveDoc, [failedImg], 11);
    expect(rejectedByDefault.accepted).toHaveLength(0);
    expect(rejectedByDefault.rejectedSizeCount).toBe(1);

    const allowedByBypass = insertFilesAtBoundary(liveDoc, [failedImg], 11, { bypassLimits: true });
    expect(allowedByBypass.accepted.map((a) => a.id)).toEqual(["failed-big"]);
    expect(allowedByBypass.rejectedSizeCount).toBe(0);
    expect(isBijectionValid(allowedByBypass.doc)).toBe(true);

    const store = useComposerStore.getState();
    store.clear(key);
    store.setDocument(key, [...liveDoc.segments], [...liveDoc.attachments]);
    const submittedDoc = insertFilesAtBoundary(emptyDoc("failed msg "), [failedImg], 11).doc;
    restoreFailedDraft(key, {
      text: serializeSegments(submittedDoc.segments, submittedDoc.attachments),
      attachments: [...submittedDoc.attachments],
      segments: [...submittedDoc.segments],
    });

    const restored = getDraft(useComposerStore.getState(), key);
    expect(restored.attachments.map((a) => a.id)).toEqual(["live-big", "failed-big"]);
    expect(restored.text).toBe("new typing [Image #1][Image #2]");
    const restoredDoc = resolveDocument(restored.text, restored.attachments, restored.segments);
    expect(isBijectionValid(restoredDoc)).toBe(true);
    expect(imageRankOf(restored.attachments, "live-big")).toBe(1);
    expect(imageRankOf(restored.attachments, "failed-big")).toBe(2);
    store.clear(key);
  });

  it("restores inline image chips for unsegmented failed drafts across live-chip and empty-live states", () => {
    const key = "restore-unsegmented-failed-draft";
    const store = useComposerStore.getState();
    const liveImg = imgAtt("live-img", "live.png");
    const failedImg = imgAtt("failed-img", "failed.png");

    store.clear(key);
    useComposerStore.setState({
      drafts: {
        [key]: {
          text: "",
          attachments: [liveImg],
          segments: [{ kind: "chip", id: "live-img" }],
        },
      },
    });
    restoreFailedDraft(key, {
      text: "failed note",
      attachments: [failedImg],
    });
    const withText = getDraft(useComposerStore.getState(), key);
    expect(withText.attachments.map((a) => a.id)).toEqual(["live-img", "failed-img"]);
    expect(withText.segments).toEqual([
      { kind: "chip", id: "live-img" },
      { kind: "chip", id: "failed-img" },
      { kind: "text", text: "failed note" },
    ]);
    expect(withText.text).toBe("[Image #1][Image #2]failed note");
    expect(imageRankOf(withText.attachments, "live-img")).toBe(1);
    expect(imageRankOf(withText.attachments, "failed-img")).toBe(2);
    expect(isBijectionValid(resolveDocument(withText.text, withText.attachments, withText.segments))).toBe(true);

    useComposerStore.setState({
      drafts: {
        [key]: {
          text: "",
          attachments: [liveImg],
          segments: [{ kind: "chip", id: "live-img" }],
        },
      },
    });
    restoreFailedDraft(key, {
      text: "",
      attachments: [failedImg],
    });
    const chipOnly = getDraft(useComposerStore.getState(), key);
    expect(chipOnly.attachments.map((a) => a.id)).toEqual(["live-img", "failed-img"]);
    expect(chipOnly.segments).toEqual([
      { kind: "chip", id: "live-img" },
      { kind: "chip", id: "failed-img" },
    ]);
    expect(chipOnly.text).toBe("[Image #1][Image #2]");
    expect(isBijectionValid(resolveDocument(chipOnly.text, chipOnly.attachments, chipOnly.segments))).toBe(true);

    store.clear(key);
    restoreFailedDraft(key, {
      text: "only failed",
      attachments: [failedImg],
    });
    const emptyLive = getDraft(useComposerStore.getState(), key);
    expect(emptyLive.attachments.map((a) => a.id)).toEqual(["failed-img"]);
    expect(emptyLive.segments).toEqual([
      { kind: "chip", id: "failed-img" },
      { kind: "text", text: "only failed" },
    ]);
    expect(emptyLive.text).toBe("[Image #1]only failed");
    expect(isBijectionValid(resolveDocument(emptyLive.text, emptyLive.attachments, emptyLive.segments))).toBe(true);
    store.clear(key);
  });

  it("preserves 5 images on restoreFailedDraft bypassing limits and keeps bijection valid", () => {
    const key = "restore-five-images";
    const store = useComposerStore.getState();
    store.clear(key);
    const liveDoc = insertFilesAtBoundary(
      emptyDoc("live "),
      [imgAtt("live-1", "l1.png"), imgAtt("live-2", "l2.png")],
      5,
    ).doc;
    store.setDocument(key, [...liveDoc.segments], [...liveDoc.attachments]);

    const submittedDoc = insertFilesAtBoundary(
      emptyDoc("failed "),
      [imgAtt("f-1", "f1.png"), imgAtt("f-2", "f2.png"), imgAtt("f-3", "f3.png")],
      7,
    ).doc;
    restoreFailedDraft(key, {
      text: serializeSegments(submittedDoc.segments, submittedDoc.attachments),
      attachments: [...submittedDoc.attachments],
      segments: [...submittedDoc.segments],
    });

    const restored = getDraft(useComposerStore.getState(), key);
    expect(restored.attachments.map((a) => a.id)).toEqual([
      "live-1",
      "live-2",
      "f-1",
      "f-2",
      "f-3",
    ]);
    expect(restored.text).toBe("live [Image #1][Image #2][Image #3][Image #4][Image #5]");
    expect(imageRankOf(restored.attachments, "live-1")).toBe(1);
    expect(imageRankOf(restored.attachments, "live-2")).toBe(2);
    expect(imageRankOf(restored.attachments, "f-1")).toBe(3);
    expect(imageRankOf(restored.attachments, "f-2")).toBe(4);
    expect(imageRankOf(restored.attachments, "f-3")).toBe(5);
    const restoredDoc = resolveDocument(restored.text, restored.attachments, restored.segments);
    expect(isBijectionValid(restoredDoc)).toBe(true);
    store.clear(key);
  });

  it("does not push undo history or clear redo when a concurrent attach rejects 100% of files", async () => {
    const key = "rejected-attach-undo-test";
    const store = useComposerStore.getState();
    store.clear(key);
    store.addAttachments(key, [imgAtt("i1", "1.png"), imgAtt("i2", "2.png"), imgAtt("i3", "3.png")]);

    const origReadAsDataURL = FileReader.prototype.readAsDataURL;
    const deferred = Promise.withResolvers<void>();
    let activeReader: FileReader | null = null;
    FileReader.prototype.readAsDataURL = function (this: FileReader) {
      activeReader = this;
      void deferred.promise.then(() => {
        Object.defineProperty(this, "result", {
          configurable: true,
          value: "data:image/png;base64,iVBORw0KGgo=",
        });
        this.onload?.(new ProgressEvent("load") as ProgressEvent<FileReader>);
      });
    };

    const pendingCounts: number[] = [];
    try {
      renderWithClient(
        <ComposerBox
          draftKey={key}
          placeholder="메시지"
          onKeyDown={vi.fn()}
          onPendingAttachmentsChange={(count) => pendingCounts.push(count)}
        >
          {null}
        </ComposerBox>,
        createMockClient(),
      );
      const editor = screen.getByRole("textbox");

      const appendText = (text: string) => {
        const textNode = document.createTextNode(text);
        editor.appendChild(textNode);
        const range = document.createRange();
        range.setStart(textNode, text.length);
        range.collapse(true);
        const sel = window.getSelection();
        sel?.removeAllRanges();
        sel?.addRange(range);
        fireEvent.input(editor);
      };

      appendText("A");
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe("[Image #1][Image #2][Image #3]A");
      });
      appendText("B");
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe("[Image #1][Image #2][Image #3]AB");
      });

      fireEvent.keyDown(editor, { key: "z", ctrlKey: true });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe("[Image #1][Image #2][Image #3]A");
      });

      const file = new File(["png"], "fifth.png", { type: "image/png" });
      fireEvent.paste(editor, { clipboardData: { files: [file] } });
      await waitFor(() => expect(activeReader).not.toBeNull());

      act(() => {
        useComposerStore.getState().addAttachments(key, [imgAtt("i4", "4.png")]);
      });

      await act(async () => {
        deferred.resolve();
        await Promise.resolve();
      });

      await waitFor(() => {
        expect(pendingCounts.at(-1)).toBe(0);
        expect(getDraft(useComposerStore.getState(), key).attachments).toHaveLength(4);
      });

      fireEvent.keyDown(editor, { key: "z", ctrlKey: true, shiftKey: true });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe(
          "[Image #1][Image #2][Image #3]AB",
        );
      });

      fireEvent.keyDown(editor, { key: "z", ctrlKey: true });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe(
          "[Image #1][Image #2][Image #3]A[Image #4]",
        );
      });

      fireEvent.keyDown(editor, { key: "z", ctrlKey: true });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), key).text).toBe(
          "[Image #1][Image #2][Image #3]",
        );
      });
    } finally {
      FileReader.prototype.readAsDataURL = origReadAsDataURL;
      store.clear(key);
    }
  });
});
