import type { DiffFile } from "@codeden/contracts";
import { getSingularPatch } from "@pierre/diffs";
import { type CommentAnchor, parsePatchRows } from "@/lib/diff-review";

const HUNK = /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m;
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
  const rows = parsePatchRows(patch);
  const lines = rows.length ? rows.map((row) => row.marker + row.text) : patch.split("\n");
  return lines
    .map((text, at) => ({ at, text }))
    .filter(({ text }) => text.startsWith("+") || text.startsWith("-"));
}

const lineKey = ({ side, lineNumber }: CommentAnchor) => `${side}:${lineNumber}`;

export function annotationsPerCard(
  files: DiffFile[],
  byPath: ReadonlyMap<string, CommentAnchor[]>,
  none: CommentAnchor[],
): CommentAnchor[][] {
  const cards = files.map((file) => byPath.get(file.path) ?? none);
  for (const path of new Set(files.map((file) => file.path))) {
    const same = files.flatMap((file, i) => (file.path === path ? [{ file, i }] : []));
    if (same.length < 2 || !byPath.has(path)) continue;
    const plain = same.filter(({ file }) => drawablePatch(file) === null);
    const shown = new Set(
      same
        .filter((card) => !plain.includes(card))
        .flatMap(({ file, i }) => annotationsIn(file.patch, cards[i] ?? none).map(lineKey)),
    );
    for (const { file, i } of plain) {
      cards[i] = (cards[i] ?? none).filter((a) => !shown.has(lineKey(a)));
      for (const a of annotationsIn(file.patch, cards[i])) shown.add(lineKey(a));
    }
  }
  return cards;
}

export function annotationsIn(patch: string, annotations: CommentAnchor[]): CommentAnchor[] {
  const rows = parsePatchRows(patch);
  return annotations.filter(({ side, lineNumber }) =>
    rows.some((row) => (side === "additions" ? row.newLine : row.oldLine) === lineNumber),
  );
}
