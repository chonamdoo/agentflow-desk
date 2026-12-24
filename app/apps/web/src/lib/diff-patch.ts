import type { DiffFile } from "@codeden/contracts";

const HUNK = /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m;
const FILE_HEADER = /^(?:diff --git |--- [^\n]*\n\+\+\+ )/m;

export function drawablePatch({ path, previousPath, change, patch }: DiffFile): string | null {
  const hunk = patch.search(HUNK);
  if (FILE_HEADER.test(hunk < 0 ? patch : patch.slice(0, hunk))) return patch;
  if (hunk < 0 || !path) return null;
  const from = previousPath ?? path;
  const before = change === "add" ? "/dev/null" : `a/${from}`;
  const after = change === "delete" ? "/dev/null" : `b/${path}`;
  return `diff --git a/${from} b/${path}\n--- ${before}\n+++ ${after}\n${patch.slice(hunk)}`;
}

export function changedLines(patch: string): { at: number; text: string }[] {
  return patch
    .split("\n")
    .map((text, at) => ({ at, text }))
    .filter(({ text }) => text.startsWith("+") || text.startsWith("-"));
}
