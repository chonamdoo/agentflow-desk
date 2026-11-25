import type { DiffFile } from "@codeden/contracts";

export const DIFF_LIMITS = {
  filesPerPage: 50,
  largePatchLines: 2000,
  largePatchChars: 200_000,
} as const;

export function isLargePatch(file: Pick<DiffFile, "additions" | "deletions" | "patch">): boolean {
  return (
    file.additions + file.deletions >= DIFF_LIMITS.largePatchLines ||
    file.patch.length >= DIFF_LIMITS.largePatchChars
  );
}

export function visibleFiles(
  files: readonly DiffFile[],
  shown: number,
  keep: (file: DiffFile) => boolean,
): DiffFile[] {
  if (files.length <= shown) return [...files];
  return files.filter((file, index) => index < shown || keep(file));
}
