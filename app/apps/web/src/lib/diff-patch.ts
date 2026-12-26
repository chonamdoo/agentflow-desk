import type { DiffFile } from "@codeden/contracts";
import { getSingularPatch } from "@pierre/diffs";
import { parsePatchRows } from "@/lib/diff-review";

const HUNK = /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m;
const FILE_HEADER = /^(?:diff --git |--- [^\S\n]*\S[^\n]*\n\+\+\+ [^\S\n]*\S)/m;

const HEADER_ONLY =
  /^diff --git [^\n]*(?:\n(?:(?:diff --git |--- |\+\+\+ |new file mode |deleted file mode |index )[^\n]*)?)*$/;

function headedPatch({ path, previousPath, change, patch }: DiffFile): string | null {
  const hunk = patch.search(HUNK);
  if (hunk < 0) {
    const drawable = change === "rename" || !HEADER_ONLY.test(patch);
    return drawable && patch.startsWith("diff --git ") ? patch : null;
  }
  if (FILE_HEADER.test(patch.slice(0, hunk))) return patch;
  if (!path) return null;
  const from = previousPath ?? path;
  const before = change === "add" ? "/dev/null" : `a/${from}`;
  const after = change === "delete" ? "/dev/null" : `b/${path}`;
  return `diff --git a/${from} b/${path}\n--- ${before}\n+++ ${after}\n${patch.slice(hunk)}`;
}

export function drawablePatch(file: DiffFile): string | null {
  const patch = headedPatch(file);
  if (patch === null) return null;
  try {
    getSingularPatch(patch);
    return patch;
  } catch {
    return null;
  }
}

export function changedLines(patch: string): { at: number; text: string }[] {
  if (HEADER_ONLY.test(patch)) return [];
  const rows = parsePatchRows(patch);
  const lines = rows.length ? rows.map((row) => row.marker + row.text) : patch.split("\n");
  return lines
    .map((text, at) => ({ at, text }))
    .filter(({ text }) => text.startsWith("+") || text.startsWith("-"));
}
