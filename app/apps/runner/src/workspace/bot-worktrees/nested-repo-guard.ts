import { existsSync, readFileSync, realpathSync } from "node:fs";
import { opendir } from "node:fs/promises";
import { dirname, isAbsolute, join, resolve } from "node:path";
import {
  NESTED_REPO_MAX_DEPTH,
  NESTED_REPO_MAX_ENTRIES,
  NESTED_REPO_MAX_FINDINGS,
  type NestedRepoFinding,
  type NestedRepoScanResult,
} from "../../../../../packages/contracts/src/p45-worktrees";

export type NestedRepoGuardErrorCode =
  | "E_NESTED_SCAN_DEPTH_EXCEEDED"
  | "E_NESTED_SCAN_ENTRIES_EXCEEDED"
  | "E_NESTED_SCAN_FINDINGS_EXCEEDED"
  | "E_NESTED_SCAN_SYMLINK_PROTECTED"
  | "E_NESTED_SCAN_UNREADABLE"
  | "E_NESTED_SCAN_INVALID_LIMITS";

export class NestedRepoGuardError extends Error {
  readonly code: NestedRepoGuardErrorCode;

  constructor(code: NestedRepoGuardErrorCode, message: string) {
    super(message);
    this.name = "NestedRepoGuardError";
    this.code = code;
  }
}

export interface NestedRepoScanOptions {
  maxDepth?: number;
  maxEntries?: number;
  maxFindings?: number;
}

function isInsideRoot(root: string, candidate: string): boolean {
  const normRoot = root.replace(/\\/g, "/").replace(/\/+$/, "");
  const normCandidate = candidate.replace(/\\/g, "/").replace(/\/+$/, "");
  return normCandidate === normRoot || normCandidate.startsWith(`${normRoot}/`);
}

function parseGitdirPointerFile(gitFilePath: string): string | undefined {
  try {
    const content = readFileSync(gitFilePath, "utf8");
    const match = /^gitdir:\s*(.+)$/m.exec(content);
    if (!match?.[1]) {
      return undefined;
    }
    const target = resolve(dirname(gitFilePath), match[1].trim());
    return existsSync(target) ? realpathSync.native(target) : target;
  } catch {
    return undefined;
  }
}

function assertValidPositiveInt(value: number, max: number, name: string): number {
  if (!Number.isInteger(value) || value < 1 || value > max) {
    throw new NestedRepoGuardError(
      "E_NESTED_SCAN_INVALID_LIMITS",
      `${name} must be an integer between 1 and ${max}`,
    );
  }
  return value;
}

export async function scanNestedProtectedRepos(
  workspaceRoot: string,
  options: NestedRepoScanOptions = {},
): Promise<NestedRepoScanResult> {
  if (!isAbsolute(workspaceRoot)) {
    throw new NestedRepoGuardError("E_NESTED_SCAN_UNREADABLE", "workspaceRoot must be absolute");
  }
  const maxDepth = assertValidPositiveInt(
    options.maxDepth ?? NESTED_REPO_MAX_DEPTH,
    NESTED_REPO_MAX_DEPTH,
    "maxDepth",
  );
  const maxEntries = assertValidPositiveInt(
    options.maxEntries ?? NESTED_REPO_MAX_ENTRIES,
    NESTED_REPO_MAX_ENTRIES,
    "maxEntries",
  );
  const maxFindings = assertValidPositiveInt(
    options.maxFindings ?? NESTED_REPO_MAX_FINDINGS,
    NESTED_REPO_MAX_FINDINGS,
    "maxFindings",
  );

  let canonicalRoot: string;
  try {
    canonicalRoot = realpathSync.native(workspaceRoot);
  } catch (err) {
    throw new NestedRepoGuardError(
      "E_NESTED_SCAN_UNREADABLE",
      `Unable to resolve workspaceRoot "${workspaceRoot}": ${err instanceof Error ? err.message : String(err)}`,
    );
  }

  const findings: NestedRepoFinding[] = [];
  const seenFindingPaths = new Set<string>();
  let scannedEntries = 0;
  let maxDepthReached = 0;

  const pushFinding = (finding: NestedRepoFinding): void => {
    if (seenFindingPaths.has(finding.path)) {
      return;
    }
    if (findings.length >= maxFindings) {
      throw new NestedRepoGuardError(
        "E_NESTED_SCAN_FINDINGS_EXCEEDED",
        `Protected repository findings exceeded cap of ${maxFindings}`,
      );
    }
    seenFindingPaths.add(finding.path);
    findings.push(finding);
  };

  const stack: Array<{ dir: string; depth: number }> = [{ dir: canonicalRoot, depth: 0 }];

  while (stack.length > 0) {
    const frame = stack.pop();
    if (!frame) {
      break;
    }
    if (frame.depth > maxDepth) {
      throw new NestedRepoGuardError(
        "E_NESTED_SCAN_DEPTH_EXCEEDED",
        `Directory traversal depth exceeded cap of ${maxDepth} at "${frame.dir}"`,
      );
    }
    if (frame.depth > maxDepthReached) {
      maxDepthReached = frame.depth;
    }

    let dirHandle: Awaited<ReturnType<typeof opendir>>;
    try {
      dirHandle = await opendir(frame.dir);
    } catch (err) {
      throw new NestedRepoGuardError(
        "E_NESTED_SCAN_UNREADABLE",
        `Unable to open directory "${frame.dir}": ${err instanceof Error ? err.message : String(err)}`,
      );
    }

    try {
      for await (const entry of dirHandle) {
        scannedEntries += 1;
        if (scannedEntries > maxEntries) {
          throw new NestedRepoGuardError(
            "E_NESTED_SCAN_ENTRIES_EXCEEDED",
            `Directory entry count exceeded cap of ${maxEntries}`,
          );
        }
        const childPath = join(frame.dir, entry.name);
        const lower = entry.name.toLowerCase();
        const isProtectedName =
          lower === ".git" || lower === ".agent-flow" || lower === "agent-flow";

        if (entry.isSymbolicLink()) {
          if (isProtectedName) {
            throw new NestedRepoGuardError(
              "E_NESTED_SCAN_SYMLINK_PROTECTED",
              `Refusing symlinked protected metadata entry "${childPath}"`,
            );
          }
          continue;
        }

        if (lower === ".git") {
          if (entry.isDirectory()) {
            pushFinding({
              path: childPath,
              kind: "git_dir",
              mountStrategy: "tmpfs",
            });
          } else {
            const gitdirTarget = parseGitdirPointerFile(childPath);
            pushFinding({
              path: childPath,
              kind: "git_file",
              mountStrategy: "ro_bind_dev_null",
              gitdirTarget,
            });
            if (gitdirTarget && isInsideRoot(canonicalRoot, gitdirTarget)) {
              pushFinding({
                path: gitdirTarget,
                kind: "git_file_target",
                mountStrategy: "tmpfs",
              });
            }
          }
          continue;
        }

        if (lower === ".agent-flow") {
          pushFinding({
            path: childPath,
            kind: "agent_flow_dot",
            mountStrategy: entry.isDirectory() ? "tmpfs" : "ro_bind_dev_null",
          });
          continue;
        }

        if (lower === "agent-flow") {
          pushFinding({
            path: childPath,
            kind: "agent_flow_dir",
            mountStrategy: entry.isDirectory() ? "tmpfs" : "ro_bind_dev_null",
          });
          continue;
        }

        if (entry.isDirectory()) {
          stack.push({ dir: childPath, depth: frame.depth + 1 });
        }
      }
    } finally {
      await dirHandle.close().catch(() => {});
    }
  }

  findings.sort((a, b) => a.path.localeCompare(b.path));
  return {
    workspaceRoot: canonicalRoot,
    findings,
    scannedEntries,
    maxDepthReached,
    complete: true,
  };
}

export function buildBwrapMaskArgsFromScan(scan: NestedRepoScanResult): string[] {
  const args: string[] = [];
  for (const finding of scan.findings) {
    if (finding.mountStrategy === "ro_bind_dev_null") {
      args.push("--ro-bind", "/dev/null", finding.path);
    } else {
      args.push("--tmpfs", finding.path);
    }
  }
  return args;
}

export function buildSeatbeltDenyRulesFromScan(scan: NestedRepoScanResult): string[] {
  const rules: string[] = [
    '(deny file-read* (regex #"/\\.git(/|$)"))',
    '(deny file-write* (regex #"/\\.git(/|$)"))',
    '(deny file-read* (regex #"/\\.agent-flow(/|$)"))',
    '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
    '(deny file-read* (regex #"/agent-flow(/|$)"))',
    '(deny file-write* (regex #"/agent-flow(/|$)"))',
  ];
  for (const finding of scan.findings) {
    if (finding.kind === "git_file_target" || finding.gitdirTarget) {
      const target = finding.gitdirTarget ?? finding.path;
      const escaped = target.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
      rules.push(`(deny file-read* (subpath "${escaped}"))`);
      rules.push(`(deny file-write* (subpath "${escaped}"))`);
    }
  }
  return rules;
}
