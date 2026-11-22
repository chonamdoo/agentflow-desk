import { existsSync, readFileSync, rmSync } from "node:fs";
import { isAbsolute } from "node:path";

export interface AfScope {
  run: string;
  task?: string;
  role?: "worker" | "planner" | "reviewer";
  attempt: number;
  statusFile: string;
  afPath?: string;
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

export function wrapCommand(
  scope: AfScope,
  exe: string,
  args: readonly string[] = [],
  afPath?: string,
): { command: string; args: string[] } {
  const binary = lockedAfBinary(scope, afPath);
  const cmdArgs = [
    "scope",
    "exec",
    "--run",
    scope.run,
    "--role",
    scope.role ?? "worker",
    ...(scope.task && scope.task.length > 0 ? ["--task", scope.task] : []),
    "--attempt",
    String(scope.attempt),
    "--status-file",
    scope.statusFile,
    "--",
    exe,
    ...args,
  ];
  return {
    command: binary,
    args: cmdArgs,
  };
}

export function wrapperScript(scope: AfScope, exe: string, afPath?: string): string {
  const binary = lockedAfBinary(scope, afPath);
  const parts = [
    "scope",
    "exec",
    "--run",
    scope.run,
    "--role",
    scope.role ?? "worker",
    ...(scope.task && scope.task.length > 0 ? ["--task", scope.task] : []),
    "--attempt",
    String(scope.attempt),
    "--status-file",
    scope.statusFile,
    "--",
  ];
  const prefix = parts.map(shellQuote).join(" ");
  const escapedBinary = shellQuote(binary);

  if (exe.startsWith("node ") || /\.[cm]?js$/i.test(exe)) {
    const script = exe.startsWith("node ") ? exe.slice(5).trim() : exe;
    return `#!/bin/sh\nexec ${escapedBinary} ${prefix} node ${shellQuote(script)} "$@"\n`;
  }
  return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${shellQuote(exe)} "$@"\n`;
}

export function readScopeStatus(
  statusFile: string,
): { scope: "admitted" | "refused"; code?: string; pid?: number } | null {
  try {
    if (!existsSync(statusFile)) return null;
    const content = readFileSync(statusFile, "utf8").trim();
    if (!content) return null;
    const parsed = JSON.parse(content) as unknown;
    if (typeof parsed !== "object" || parsed === null) return null;
    const scope = (parsed as { scope?: unknown }).scope;
    if (scope !== "admitted" && scope !== "refused") return null;
    const code = (parsed as { code?: unknown }).code;
    const pid = (parsed as { pid?: unknown }).pid;
    return {
      scope,
      ...(typeof code === "string" ? { code } : {}),
      ...(typeof pid === "number" && Number.isInteger(pid) && pid > 1 && pid <= 0x7fff_ffff
        ? { pid }
        : {}),
    };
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
