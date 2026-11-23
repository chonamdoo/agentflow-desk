import { closeSync, fstatSync, openSync, readFileSync } from "node:fs";
import { isAbsolute } from "node:path";
import type { ScopedWorkerLaunch } from "./worker-launch";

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

export function wrapperScript(
  scope: AfScope,
  exe: string,
  afPath?: string,
  launch?: ScopedWorkerLaunch,
): string {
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
    if (launch) {
      const [file, args] = launch.command("node", [script], false, script);
      return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${[file, ...args].map(shellQuote).join(" ")} "$@"\n`;
    }
    return `#!/bin/sh\nexec ${escapedBinary} ${prefix} node ${shellQuote(script)} "$@"\n`;
  }
  if (launch) {
    const [file, args] = launch.command(exe, []);
    return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${[file, ...args].map(shellQuote).join(" ")} "$@"\n`;
  }
  return `#!/bin/sh\nexec ${escapedBinary} ${prefix} ${shellQuote(exe)} "$@"\n`;
}

type ScopeStatus = ({ scope: "admitted"; admittedAt: number } | { scope: "refused" }) & {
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
      const { scope, code } = parsed as { scope?: unknown; code?: unknown };
      const reason = typeof code === "string" ? { code } : {};
      if (scope === "refused") return { scope, ...reason };
      if (scope === "admitted") return { scope, admittedAt: fstatSync(fd).mtimeMs, ...reason };
      return null;
    } finally {
      closeSync(fd);
    }
  } catch {
    return null;
  }
}
