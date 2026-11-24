import { createHash } from "node:crypto";
import {
  type ConflictPreviewFile,
  type ConflictPreviewResult,
  ConflictPreviewResultSchema,
  GitCommitShaSchema,
  MAX_CONFLICT_PREVIEW_FILES,
  MAX_CONFLICT_PREVIEW_HUNKS,
  type WalkthroughDiffHunk,
} from "../../../../../packages/contracts/src/p45-worktrees";
import {
  InspectionGitError,
  type RunInspectionGitOptions,
  runInspectionGitCommand,
} from "./inspection-git";

const MAX_HUNK_SNIPPET_CHARS = 3_500;

function extractConflictPathFromMessage(line: string): string | null {
  const modifyDelete =
    /^CONFLICT\s*\((?:modify\/delete|rename\/delete)\):\s+(.+?)\s+(?:deleted|modified)\s+in\s+/i.exec(
      line,
    );
  if (modifyDelete?.[1]) {
    return modifyDelete[1].trim();
  }
  const mergeConflictIn = /^CONFLICT\s*\([^)]*\):\s+.*?\bin\s+([^\s].*)$/i.exec(line);
  if (mergeConflictIn?.[1]) {
    return mergeConflictIn[1].trim();
  }
  return null;
}

function parseMergeTreeOutput(
  stdout: string,
  stderr: string,
  exitCode: number,
): {
  hasConflicts: boolean;
  treeSha: string | null;
  conflictingPaths: string[];
} {
  if (exitCode !== 0 && exitCode !== 1) {
    throw new InspectionGitError(
      "E_GIT_EXEC_FAILED",
      `git merge-tree failed with exit code ${exitCode}: ${stderr.trim() || stdout.trim()}`,
    );
  }
  const lines = stdout.split(/\r?\n/);
  const firstLine = (lines[0] ?? "").trim();
  const treeSha = /^[0-9a-f]{40}$/.test(firstLine) ? firstLine : null;
  const conflictSet = new Set<string>();

  for (let i = 1; i < lines.length; i += 1) {
    const line = lines[i] ?? "";
    const stageMatch = /^\d{6}\s+[0-9a-f]{40}\s+[123]\t(.+)$/.exec(line);
    if (stageMatch?.[1]) {
      conflictSet.add(stageMatch[1].trim());
      continue;
    }
    const msgPath = extractConflictPathFromMessage(line);
    if (msgPath) {
      conflictSet.add(msgPath);
    }
  }

  return {
    hasConflicts: exitCode === 1 || conflictSet.size > 0,
    treeSha,
    conflictingPaths: Array.from(conflictSet).sort((a, b) => a.localeCompare(b)),
  };
}

function parseUnifiedDiff(
  diffText: string,
  conflictingSet: ReadonlySet<string>,
): {
  files: ConflictPreviewFile[];
  hunks: WalkthroughDiffHunk[];
  truncatedFiles: boolean;
  truncatedHunks: boolean;
} {
  const files: ConflictPreviewFile[] = [];
  const hunks: WalkthroughDiffHunk[] = [];
  let truncatedFiles = false;
  let truncatedHunks = false;
  const lines = diffText.split(/\r?\n/);

  let currentFile: string | null = null;
  let currentStatus: ConflictPreviewFile["status"] = "modified";
  let fileAdditions = 0;
  let fileDeletions = 0;
  let hunkHeader: string | null = null;
  let hunkLines: string[] = [];
  let hunkAdditions = 0;
  let hunkDeletions = 0;

  const flushHunk = (): void => {
    if (!currentFile || !hunkHeader) {
      return;
    }
    if (hunks.length >= MAX_CONFLICT_PREVIEW_HUNKS) {
      truncatedHunks = true;
    } else {
      const snippet = hunkLines.join("\n").slice(0, MAX_HUNK_SNIPPET_CHARS);
      const hunkId = createHash("sha256")
        .update(`${currentFile}\0${hunkHeader}\0${hunks.length}`)
        .digest("hex")
        .slice(0, 16);
      hunks.push({
        hunkId,
        filePath: currentFile,
        header: hunkHeader.slice(0, 256),
        additions: hunkAdditions,
        deletions: hunkDeletions,
        snippet,
      });
    }
    hunkHeader = null;
    hunkLines = [];
    hunkAdditions = 0;
    hunkDeletions = 0;
  };

  const flushFile = (): void => {
    flushHunk();
    if (!currentFile) {
      return;
    }
    if (files.length >= MAX_CONFLICT_PREVIEW_FILES) {
      truncatedFiles = true;
    } else {
      const status = conflictingSet.has(currentFile) ? "conflicted" : currentStatus;
      files.push({
        filePath: currentFile,
        status,
        additions: fileAdditions,
        deletions: fileDeletions,
        summary: `${status} (${fileAdditions}+ / ${fileDeletions}-)`,
      });
    }
    currentFile = null;
    currentStatus = "modified";
    fileAdditions = 0;
    fileDeletions = 0;
  };

  for (const line of lines) {
    if (line.startsWith("diff --git ")) {
      flushFile();
      const match = /^diff --git a\/(.+) b\/(.+)$/.exec(line);
      currentFile = match?.[2] ?? match?.[1] ?? "unknown";
      currentStatus = "modified";
      continue;
    }
    if (line.startsWith("new file mode ")) {
      currentStatus = "added";
      continue;
    }
    if (line.startsWith("deleted file mode ")) {
      currentStatus = "deleted";
      continue;
    }
    if (line.startsWith("@@ ")) {
      flushHunk();
      hunkHeader = line;
      hunkLines = [line];
      continue;
    }
    if (hunkHeader !== null) {
      hunkLines.push(line);
      if (line.startsWith("+") && !line.startsWith("+++")) {
        fileAdditions += 1;
        hunkAdditions += 1;
      } else if (line.startsWith("-") && !line.startsWith("---")) {
        fileDeletions += 1;
        hunkDeletions += 1;
      }
    }
  }
  flushFile();

  for (const conflictPath of conflictingSet) {
    if (!files.some((f) => f.filePath === conflictPath)) {
      if (files.length >= MAX_CONFLICT_PREVIEW_FILES) {
        truncatedFiles = true;
      } else {
        files.push({
          filePath: conflictPath,
          status: "conflicted",
          additions: 0,
          deletions: 0,
          summary: "conflicted (0+ / 0-)",
        });
      }
    }
  }

  return { files, hunks, truncatedFiles, truncatedHunks };
}

export async function previewMergeConflicts(params: {
  mirrorRepoPath: string;
  baseCommitSha: string;
  headCommitSha: string;
  gitOptions: RunInspectionGitOptions;
}): Promise<ConflictPreviewResult> {
  const baseCommitSha = GitCommitShaSchema.parse(params.baseCommitSha);
  const headCommitSha = GitCommitShaSchema.parse(params.headCommitSha);

  const mergeRes = await runInspectionGitCommand(
    params.mirrorRepoPath,
    {
      kind: "merge_tree_preview",
      baseCommitSha,
      headCommitSha,
    },
    params.gitOptions,
  );
  const parsedMerge = parseMergeTreeOutput(mergeRes.stdout, mergeRes.stderr, mergeRes.exitCode);

  const diffRes = await runInspectionGitCommand(
    params.mirrorRepoPath,
    {
      kind: "diff_unified",
      baseCommitSha,
      headCommitSha,
    },
    params.gitOptions,
  );
  const sortedConflictingPaths = parsedMerge.conflictingPaths;
  const conflictingPathsTruncated = sortedConflictingPaths.length > MAX_CONFLICT_PREVIEW_FILES;
  const boundedConflictingPaths = sortedConflictingPaths.slice(0, MAX_CONFLICT_PREVIEW_FILES);

  const { files, hunks, truncatedFiles, truncatedHunks } = parseUnifiedDiff(
    diffRes.stdout,
    new Set(sortedConflictingPaths),
  );

  return ConflictPreviewResultSchema.parse({
    baseCommitSha,
    headCommitSha,
    hasConflicts: parsedMerge.hasConflicts,
    treeSha: parsedMerge.treeSha,
    conflictingPaths: boundedConflictingPaths,
    files,
    hunks,
    truncatedFiles: truncatedFiles || conflictingPathsTruncated,
    truncatedHunks,
  });
}
