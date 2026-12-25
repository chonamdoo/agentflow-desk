import type { DiffFile } from "@codeden/contracts";
import { getSingularPatch } from "@pierre/diffs";
import { parsePatchRows } from "@/lib/diff-review";

const HUNK = /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m;
const FILE_MODE = /^(?:new|deleted) file mode /m;
const FILE_HEADER = /^(?:diff --git |--- [^\S\n]*\S[^\n]*\n\+\+\+ [^\S\n]*\S)/m;

function headedPatch({ path, previousPath, change, patch }: DiffFile): string | null {
  const hunk = patch.search(HUNK);
  if (hunk < 0) return patch.startsWith("diff --git ") ? patch : null;
  if (FILE_HEADER.test(patch.slice(0, hunk))) return patch;
  if (!path) return null;
  const from = previousPath ?? path;
  const before = change === "add" ? "/dev/null" : `a/${from}`;
  const after = change === "delete" ? "/dev/null" : `b/${path}`;
  return `diff --git a/${from} b/${path}\n--- ${before}\n+++ ${after}\n${patch.slice(hunk)}`;
}

function withFileMode(patch: string): string {
  const header = patch.split(HUNK, 1)[0] ?? "";
  if (!header.startsWith("diff --git ") || FILE_MODE.test(header)) return patch;
  const added = /^--- \/dev\/null\b/m.test(header);
  if (!added && !/^\+\+\+ \/dev\/null\b/m.test(header)) return patch;
  return patch.replace("\n", `\n${added ? "new" : "deleted"} file mode 100644\n`);
}

export function drawablePatch(file: DiffFile): string | null {
  const headed = headedPatch(file);
  if (headed === null) return null;
  const patch = withFileMode(headed);
  try {
    getSingularPatch(patch);
    return patch;
  } catch {
    return null;
  }
}

export function changedLines(patch: string): { at: number; text: string }[] {
  const rows = parsePatchRows(patch);
  const lines = rows.length ? rows.map((row) => row.marker + row.text) : patch.split("\n");
  return lines
    .map((text, at) => ({ at, text }))
    .filter(({ text }) => text.startsWith("+") || text.startsWith("-"));
}
