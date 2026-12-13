import type { VisionResponse } from "@codeden/contracts";

export interface VisionDraft {
  readonly baseRev: string;
  readonly baseText: string;
  readonly text: string;
}

export interface VisionConflictNotice {
  readonly kind: "remote_changed" | "save_conflict";
  readonly message: string;
  readonly serverRev: string;
}

export interface VisionEditorState {
  readonly projectId: string;
  readonly serverDoc: VisionResponse | null;
  readonly draft: VisionDraft | null;
  readonly minAcceptedReadGen: number;
  readonly highestAppliedReadGen: number;
  readonly activeReadGen: number | null;
  readonly activeSaveGen: number | null;
  readonly readError: string | null;
  readonly saveError: string | null;
  readonly conflict: VisionConflictNotice | null;
  readonly reviewOpen: boolean;
}

export type VisionEditorAction =
  | { readonly type: "project_switched"; readonly projectId: string; readonly switchGen: number }
  | { readonly type: "read_started"; readonly readGen: number }
  | { readonly type: "read_succeeded"; readonly readGen: number; readonly doc: VisionResponse }
  | { readonly type: "read_failed"; readonly readGen: number; readonly message: string }
  | { readonly type: "draft_changed"; readonly text: string }
  | { readonly type: "review_toggled"; readonly open: boolean }
  | { readonly type: "save_started"; readonly saveGen: number }
  | {
      readonly type: "save_succeeded";
      readonly saveGen: number;
      readonly commitGen: number;
      readonly submittedText: string;
      readonly doc: VisionResponse;
    }
  | {
      readonly type: "save_conflict";
      readonly saveGen: number;
      readonly commitGen: number;
      readonly submittedText: string;
      readonly expectedRev: string;
      readonly latestDoc: VisionResponse | null;
      readonly message: string;
    }
  | { readonly type: "save_failed"; readonly saveGen: number; readonly message: string }
  | { readonly type: "discard_draft" };

export interface VisionEditorView {
  readonly savedText: string | null;
  readonly draftText: string | null;
  readonly exists: boolean;
  readonly dirty: boolean;
  readonly hasConflict: boolean;
  readonly isFetching: boolean;
  readonly isSaving: boolean;
  readonly canReview: boolean;
}

const VISION_REV_RE = /^v1:([^:]+):(\d+):[01]:/;

function normalizeVisionLineEndings(text: string): string {
  return text.replace(/\r\n/g, "\n");
}

export function parseVisionRev(
  rev: string,
): { readonly bootId: string; readonly seq: number } | null {
  const match = VISION_REV_RE.exec(rev);
  const bootId = match?.[1];
  const seqRaw = match?.[2];
  if (!bootId || !seqRaw) return null;
  const seq = Number(seqRaw);
  if (!Number.isSafeInteger(seq) || seq < 0) return null;
  return { bootId, seq };
}

export function compareVisionRevOrder(
  incomingRev: string,
  currentRev: string,
): "older" | "equal" | "newer" | "incomparable" {
  const incoming = parseVisionRev(incomingRev);
  const current = parseVisionRev(currentRev);
  if (!incoming || !current || incoming.bootId !== current.bootId) return "incomparable";
  if (incoming.seq < current.seq) return "older";
  if (incoming.seq > current.seq) return "newer";
  return "equal";
}

export function latestVisionResponse(
  previous: VisionResponse | undefined,
  next: VisionResponse,
): VisionResponse {
  if (!previous || previous.projectId !== next.projectId) return next;
  if (compareVisionRevOrder(next.rev, previous.rev) === "older") return previous;
  return next;
}

export function createVisionEditorState(projectId: string): VisionEditorState {
  return {
    projectId,
    serverDoc: null,
    draft: null,
    minAcceptedReadGen: 0,
    highestAppliedReadGen: 0,
    activeReadGen: null,
    activeSaveGen: null,
    readError: null,
    saveError: null,
    conflict: null,
    reviewOpen: false,
  };
}

function clearMatchingRead(state: VisionEditorState, readGen: number): number | null {
  return state.activeReadGen === readGen ? null : state.activeReadGen;
}

export function reduceVisionEditorState(
  state: VisionEditorState,
  action: VisionEditorAction,
): VisionEditorState {
  switch (action.type) {
    case "project_switched": {
      const floor = Math.max(
        state.minAcceptedReadGen,
        state.highestAppliedReadGen,
        action.switchGen,
      );
      return {
        ...createVisionEditorState(action.projectId),
        minAcceptedReadGen: floor,
        highestAppliedReadGen: floor,
      };
    }

    case "read_started": {
      if (action.readGen < state.minAcceptedReadGen) return state;
      if (state.activeReadGen !== null && action.readGen < state.activeReadGen) return state;
      return {
        ...state,
        activeReadGen: action.readGen,
        readError: state.serverDoc === null ? null : state.readError,
      };
    }

    case "read_succeeded": {
      const activeReadGen = clearMatchingRead(state, action.readGen);
      if (action.doc.projectId !== state.projectId) {
        return activeReadGen === state.activeReadGen ? state : { ...state, activeReadGen };
      }

      const order = state.serverDoc
        ? compareVisionRevOrder(action.doc.rev, state.serverDoc.rev)
        : "incomparable";

      if (order === "older") {
        return activeReadGen === state.activeReadGen ? state : { ...state, activeReadGen };
      }

      if (
        order !== "newer" &&
        (action.readGen < state.minAcceptedReadGen || action.readGen < state.highestAppliedReadGen)
      ) {
        return activeReadGen === state.activeReadGen ? state : { ...state, activeReadGen };
      }

      const nextSavedText = normalizeVisionLineEndings(action.doc.vision);
      const highestAppliedReadGen = Math.max(state.highestAppliedReadGen, action.readGen);

      if (state.draft === null) {
        return {
          ...state,
          serverDoc: action.doc,
          highestAppliedReadGen,
          activeReadGen,
          readError: null,
          conflict: null,
        };
      }

      if (state.draft.text === nextSavedText && state.activeSaveGen === null) {
        return {
          ...state,
          serverDoc: action.doc,
          draft: null,
          highestAppliedReadGen,
          activeReadGen,
          readError: null,
          conflict: null,
          reviewOpen: false,
        };
      }

      const serverChanged = state.draft.baseRev !== action.doc.rev;
      const nextConflict: VisionConflictNotice | null = serverChanged
        ? state.conflict?.kind === "save_conflict" && state.conflict.serverRev === action.doc.rev
          ? state.conflict
          : {
              kind: "remote_changed",
              message:
                "The saved vision changed. Your draft is still here. Review both versions before saving.",
              serverRev: action.doc.rev,
            }
        : state.conflict;

      return {
        ...state,
        serverDoc: action.doc,
        highestAppliedReadGen,
        activeReadGen,
        readError: null,
        conflict: nextConflict,
        reviewOpen: serverChanged ? false : state.reviewOpen,
      };
    }

    case "read_failed": {
      const activeReadGen = clearMatchingRead(state, action.readGen);
      if (
        action.readGen < state.minAcceptedReadGen ||
        action.readGen < state.highestAppliedReadGen
      ) {
        return activeReadGen === state.activeReadGen ? state : { ...state, activeReadGen };
      }
      return {
        ...state,
        activeReadGen,
        readError: action.message,
      };
    }

    case "draft_changed": {
      if (state.serverDoc === null) return state;
      const savedText = normalizeVisionLineEndings(state.serverDoc.vision);
      if (action.text === savedText && state.activeSaveGen === null) {
        return {
          ...state,
          draft: null,
          conflict: null,
          saveError: null,
        };
      }
      return {
        ...state,
        draft: {
          baseRev: state.draft?.baseRev ?? state.serverDoc.rev,
          baseText: state.draft?.baseText ?? savedText,
          text: action.text,
        },
        saveError: null,
      };
    }

    case "review_toggled": {
      return {
        ...state,
        reviewOpen: action.open,
      };
    }

    case "save_started": {
      return {
        ...state,
        activeSaveGen: action.saveGen,
        saveError: null,
      };
    }

    case "save_succeeded": {
      if (state.activeSaveGen !== null && action.saveGen < state.activeSaveGen) return state;
      const minAcceptedReadGen = Math.max(state.minAcceptedReadGen, action.commitGen);
      const nextServerDoc =
        state.serverDoc && compareVisionRevOrder(action.doc.rev, state.serverDoc.rev) === "older"
          ? state.serverDoc
          : action.doc;
      const nextSavedText = normalizeVisionLineEndings(nextServerDoc.vision);
      const nextDraft: VisionDraft | null =
        state.draft === null ||
        state.draft.text === action.submittedText ||
        state.draft.text === nextSavedText
          ? null
          : {
              baseRev: nextServerDoc.rev,
              baseText: nextSavedText,
              text: state.draft.text,
            };

      return {
        ...state,
        serverDoc: nextServerDoc,
        draft: nextDraft,
        minAcceptedReadGen,
        activeReadGen:
          state.activeReadGen !== null && state.activeReadGen < minAcceptedReadGen
            ? null
            : state.activeReadGen,
        activeSaveGen: state.activeSaveGen === action.saveGen ? null : state.activeSaveGen,
        readError: null,
        saveError: null,
        conflict: null,
        reviewOpen: false,
      };
    }

    case "save_conflict": {
      if (state.activeSaveGen !== null && action.saveGen < state.activeSaveGen) return state;
      const minAcceptedReadGen = Math.max(state.minAcceptedReadGen, action.commitGen);
      const nextServerDoc =
        action.latestDoc && action.latestDoc.projectId === state.projectId
          ? state.serverDoc &&
            compareVisionRevOrder(action.latestDoc.rev, state.serverDoc.rev) === "older"
            ? state.serverDoc
            : action.latestDoc
          : state.serverDoc;
      const prevSavedText = state.serverDoc
        ? normalizeVisionLineEndings(state.serverDoc.vision)
        : "";
      const preservedDraft: VisionDraft = state.draft ?? {
        baseRev: action.expectedRev,
        baseText: prevSavedText,
        text: action.submittedText,
      };
      const serverRev = nextServerDoc?.rev ?? action.expectedRev;

      return {
        ...state,
        serverDoc: nextServerDoc,
        draft: preservedDraft,
        minAcceptedReadGen,
        activeReadGen:
          state.activeReadGen !== null && state.activeReadGen < minAcceptedReadGen
            ? null
            : state.activeReadGen,
        activeSaveGen: state.activeSaveGen === action.saveGen ? null : state.activeSaveGen,
        readError: null,
        saveError: null,
        conflict: {
          kind: "save_conflict",
          message: action.message,
          serverRev,
        },
        reviewOpen: false,
      };
    }

    case "save_failed": {
      return {
        ...state,
        activeSaveGen: state.activeSaveGen === action.saveGen ? null : state.activeSaveGen,
        saveError: action.message,
      };
    }

    case "discard_draft": {
      return {
        ...state,
        draft: null,
        conflict: null,
        saveError: null,
        reviewOpen: false,
      };
    }
  }
}

export function selectVisionEditorView(state: VisionEditorState): VisionEditorView {
  const savedText = state.serverDoc ? normalizeVisionLineEndings(state.serverDoc.vision) : null;
  const draftText = state.draft ? state.draft.text : savedText;
  const exists = state.serverDoc?.exists ?? false;
  const dirty = savedText !== null && draftText !== null && draftText !== savedText;
  const hasConflict =
    state.conflict !== null ||
    (state.draft !== null &&
      state.serverDoc !== null &&
      state.draft.baseRev !== state.serverDoc.rev);
  const isFetching = state.activeReadGen !== null;
  const isSaving = state.activeSaveGen !== null;
  const canReview =
    state.serverDoc !== null && dirty && !isFetching && !isSaving && state.readError === null;

  return {
    savedText,
    draftText,
    exists,
    dirty,
    hasConflict,
    isFetching,
    isSaving,
    canReview,
  };
}
