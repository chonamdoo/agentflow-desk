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

export function cardKeys(files: { path: string }[]): string[] {
  const seen = new Map<string, number>();
  return files.map(({ path }) => {
    const nth = seen.get(path) ?? 0;
    seen.set(path, nth + 1);
    return `${nth}:${path}`;
  });
}
