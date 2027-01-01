import type { ToolApprovalKind, ToolApprovalTargetCell } from "@codeden/contracts";
import { PATH_KEYS } from "@/lib/tool-approvals";

export interface ApprovalFileChange {
  readonly position: number;
  readonly before: string | null;
  readonly after: string | null;
  readonly diff: string | null;
  readonly outcome: "removed" | "blank" | "empty" | null;
  readonly replacesAll: boolean;
  readonly cell?: ToolApprovalTargetCell;
  readonly given?: readonly { readonly name: string; readonly text: string }[];
  readonly lacksDestination?: boolean;
}

export interface ToolFileChanges {
  readonly path: string | null;
  readonly changes: readonly ApprovalFileChange[];
  readonly complete: boolean;
  readonly hasUnusedFields: boolean;
}

type ToolInput = Readonly<Record<string, unknown>>;
type ChangeReading = Omit<ToolFileChanges, "path">;

interface FileToolReader {
  readonly pathKey: string;
  readonly fields: readonly string[];
  readonly read: (
    input: ToolInput,
    targetCell: ToolApprovalTargetCell | undefined,
  ) => ChangeReading;
}

const UNREADABLE: ChangeReading = { changes: [], complete: false, hasUnusedFields: false };
const EMPTY_CHANGE: ApprovalFileChange = {
  position: 1,
  before: null,
  after: null,
  diff: null,
  outcome: null,
  replacesAll: false,
};
const DESTINATION_KEYS: readonly string[] = [
  "destination",
  "destination_path",
  "destinationpath",
  "dest",
  "to",
  "target",
  "new_path",
  "newpath",
  "move_path",
  "movepath",
];
const SWAP_FIELDS = ["old_string", "new_string", "replace_all"];

export function isToolInput(value: unknown): value is ToolInput {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasFieldOutside(input: ToolInput, fields: readonly string[]): boolean {
  return Object.keys(input).some((key) => !fields.includes(key));
}

function isVisibleText(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function writtenText(after: string): ChangeReading {
  const change = { ...EMPTY_CHANGE, after };
  return { changes: [change], complete: true, hasUnusedFields: false };
}

function swapOutcome(after: string): ApprovalFileChange["outcome"] {
  if (after === "") return "removed";
  return after.trim() === "" ? "blank" : null;
}

function readSwap(input: ToolInput): ChangeReading {
  const { old_string: before, new_string: after, replace_all: replaceAll } = input;
  if (typeof before !== "string" || typeof after !== "string") return UNREADABLE;
  if (!isVisibleText(before) && !isVisibleText(after)) return UNREADABLE;
  const change: ApprovalFileChange = {
    position: 1,
    before: before || null,
    after: after || null,
    diff: null,
    outcome: swapOutcome(after),
    replacesAll: replaceAll !== undefined && replaceAll !== false,
  };
  return { changes: [change], complete: true, hasUnusedFields: false };
}

function readSwapList(input: ToolInput): ChangeReading {
  if (!Array.isArray(input.edits) || input.edits.length === 0) return UNREADABLE;
  const entries: readonly unknown[] = input.edits;
  const readings = entries.map((entry) =>
    isToolInput(entry)
      ? { ...readSwap(entry), hasUnusedFields: hasFieldOutside(entry, SWAP_FIELDS) }
      : UNREADABLE,
  );
  return {
    changes: readings
      .flatMap((reading) => reading.changes)
      .map((change, index) => ({ ...change, position: index + 1 })),
    complete: readings.every((reading) => reading.complete),
    hasUnusedFields: readings.some((reading) => reading.hasUnusedFields),
  };
}

function readWrite(input: ToolInput): ChangeReading {
  if (input.content === "") {
    const change = { ...EMPTY_CHANGE, outcome: "empty" } as const;
    return { changes: [change], complete: true, hasUnusedFields: false };
  }
  return isVisibleText(input.content) ? writtenText(input.content) : UNREADABLE;
}

function readNotebookCell(
  input: ToolInput,
  targetCell: ToolApprovalTargetCell | undefined,
): ChangeReading {
  const mode = input.edit_mode ?? "replace";
  if (mode === "insert") {
    return isVisibleText(input.new_source) ? writtenText(input.new_source) : UNREADABLE;
  }
  const after = mode === "delete" ? "" : input.new_source;
  if ((mode !== "delete" && mode !== "replace") || typeof after !== "string") return UNREADABLE;
  const change: ApprovalFileChange = {
    position: 1,
    before: targetCell?.status === "read" ? targetCell.source : null,
    after: after || null,
    diff: null,
    outcome: swapOutcome(after),
    replacesAll: false,
    cell: targetCell,
  };
  return {
    changes: [change],
    complete: change.before !== null || change.outcome === null,
    hasUnusedFields: mode === "delete" && isVisibleText(input.new_source),
  };
}

const FILE_TOOL_READERS: ReadonlyMap<string, FileToolReader> = new Map([
  ["edit", { pathKey: "file_path", fields: SWAP_FIELDS, read: readSwap }],
  ["multiedit", { pathKey: "file_path", fields: ["edits"], read: readSwapList }],
  ["write", { pathKey: "file_path", fields: ["content"], read: readWrite }],
  [
    "notebookedit",
    {
      pathKey: "notebook_path",
      fields: ["cell_id", "cell_type", "edit_mode", "new_source"],
      read: readNotebookCell,
    },
  ],
]);

export function readToolFileChanges(
  toolName: string | undefined,
  toolInput: unknown,
  targetCell?: ToolApprovalTargetCell,
): ToolFileChanges | null {
  const reader = FILE_TOOL_READERS.get(toolName?.trim().toLowerCase() ?? "");
  if (!reader) return null;
  if (!isToolInput(toolInput)) return { path: null, ...UNREADABLE };
  const reading = reader.read(toolInput, targetCell);
  const path = toolInput[reader.pathKey];
  return {
    ...reading,
    path: isVisibleText(path) ? path : null,
    hasUnusedFields:
      reading.hasUnusedFields || hasFieldOutside(toolInput, [reader.pathKey, ...reader.fields]),
  };
}

export function readGivenArguments(
  toolInput: unknown,
  kind: ToolApprovalKind | undefined,
): ChangeReading {
  if (!isToolInput(toolInput)) return UNREADABLE;
  const given = Object.entries(toolInput)
    .filter(([name]) => name !== "locations" && !PATH_KEYS.includes(name.toLowerCase()))
    .filter(([, value]) => typeof value === "string" || (typeof value === "object" && value))
    .map(([name, value]) => ({
      name,
      text: typeof value === "string" ? value : JSON.stringify(value, null, 2),
    }));
  const removed = kind === "delete";
  const moved = kind === "move";
  const lacksDestination =
    moved &&
    !given.some(
      ({ name, text }) => DESTINATION_KEYS.includes(name.toLowerCase()) && isVisibleText(text),
    );
  return {
    changes: [{ ...EMPTY_CHANGE, outcome: removed ? "removed" : null, given, lacksDestination }],
    complete: removed || moved || given.length > 0,
    hasUnusedFields: false,
  };
}
