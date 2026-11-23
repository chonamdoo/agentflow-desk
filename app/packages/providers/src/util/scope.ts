import { closeSync, fstatSync, openSync, readFileSync, rmSync } from "node:fs";
import { isAbsolute } from "node:path";
import type { ScopedWorkerLaunch } from "./worker-launch";

export interface AfScope {
  run?: string;
  task?: string;
  project?: string;
  role?: "worker" | "planner" | "reviewer" | "pm" | "orchestrator";
  attempt?: number;
  statusFile: string;
  afPath?: string;
  /** Fixed provider CLI arguments persisted in `start.requested.exec_args`. */
  execArgs?: readonly string[];
}

export function lockedAfBinary(scope: AfScope, afPath?: string): string {
  const explicit = scope.afPath ?? afPath;
  if (explicit !== undefined && !isAbsolute(explicit)) {
    throw new Error(`af path must be absolute: ${explicit}`);
  }
  if (scope.statusFile.length === 0 || scope.statusFile.includes("\0")) {
    throw new Error("scope status file path is empty or contains NUL");
  }
  return explicit ?? "af";
}

export function shellQuote(arg: string): string {
  if (arg.length === 0) return "''";
  return `'${arg.replaceAll("'", "'\\''")}'`;
}

/** Build the `af scope exec ... --` argument vector for either run or role scopes. */
export function scopeExecPrefix(scope: AfScope): string[] {
  const isRoleScope = scope.role === "pm" || scope.role === "orchestrator";
  if (isRoleScope) {
    const project = scope.project ?? "global";
    if (project.length === 0 || project.includes("\0")) {
      throw new Error("role scope project id is empty or contains NUL");
    }
    return [
      "scope",
      "exec",
      "--role",
      scope.role as string,
      "--project",
      project,
      "--status-file",
      scope.statusFile,
      "--",
    ];
  }
  return [
    "scope",
    "exec",
    "--run",
    scope.run ?? "",
    "--role",
    scope.role ?? "worker",
    ...(scope.task && scope.task.length > 0 ? ["--task", scope.task] : []),
    "--attempt",
    String(scope.attempt ?? 0),
    "--status-file",
    scope.statusFile,
    "--",
  ];
}

export function wrapCommand(
  scope: AfScope,
  exe: string,
  args: readonly string[] = [],
  afPath?: string,
): { command: string; args: string[] } {
  const binary = lockedAfBinary(scope, afPath);
  return {
    command: binary,
    args: [...scopeExecPrefix(scope), exe, ...args],
  };
}

export function wrapperScript(
  scope: AfScope,
  exe: string,
  afPath?: string,
  launch?: ScopedWorkerLaunch,
): string {
  const binary = lockedAfBinary(scope, afPath);
  const parts = scopeExecPrefix(scope);
  const prefix = parts.map(shellQuote).join(" ");
  const escapedBinary = shellQuote(binary);
  const execSuffix =
    scope.execArgs && scope.execArgs.length > 0
      ? ` ${scope.execArgs.map(shellQuote).join(" ")}`
      : "";

  if (exe.startsWith("node ") || /\.[cm]?js$/i.test(exe)) {
    const script = exe.startsWith("node ") ? exe.slice(5).trim() : exe;
    if (launch) {
      const [file, args] = launch.command("node", [script], false, script);
      return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${[file, ...args].map(shellQuote).join(" ")}${execSuffix} "$@"\n`;
    }
    return `#!/bin/sh\nexec ${escapedBinary} ${prefix} node ${shellQuote(script)}${execSuffix} "$@"\n`;
  }
  if (launch) {
    const [file, args] = launch.command(exe, []);
    return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${[file, ...args].map(shellQuote).join(" ")}${execSuffix} "$@"\n`;
  }
  return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${shellQuote(exe)}${execSuffix} "$@"\n`;
}

type ScopeStatus = (
  | { scope: "admitted"; admittedAt: number; pid?: number }
  | { scope: "refused" }
) & {
  code?: string;
};

export function readScopeStatus(statusFile: string): ScopeStatus | null {
  try {
    const fd = openSync(statusFile, "r");
    try {
      const content = readFileSync(fd, "utf8").trim();
      if (!content) return null;
      const parsed = JSON.parse(content) as unknown;
      if (typeof parsed !== "object" || parsed === null) return null;
      const { scope, code, pid } = parsed as {
        scope?: unknown;
        code?: unknown;
        pid?: unknown;
      };
      const reason = typeof code === "string" ? { code } : {};
      if (scope === "refused") return { scope, ...reason };
      if (scope === "admitted") {
        return {
          scope,
          admittedAt: fstatSync(fd).mtimeMs,
          ...reason,
          ...(typeof pid === "number" && Number.isInteger(pid) && pid > 1 && pid <= 0x7fff_ffff
            ? { pid }
            : {}),
        };
      }
      return null;
    } finally {
      closeSync(fd);
    }
  } catch {
    return null;
  }
}

export function clearScopeStatus(scope: AfScope): void {
  rmSync(scope.statusFile, { force: true });
}

export function scopedWorkerIsAlive(scope?: AfScope): boolean {
  if (!scope || (scope.role ?? "worker") !== "worker") return false;
  const status = readScopeStatus(scope.statusFile);
  if (status?.scope !== "admitted" || !status.pid) return false;
  try {
    process.kill(status.pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}
