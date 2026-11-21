import { existsSync, readFileSync } from "node:fs";

export interface AfScope {
  run: string;
  task?: string;
  role?: "worker" | "planner" | "reviewer";
  attempt: number;
  statusFile: string;
  afPath?: string;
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
  const binary = scope.afPath ?? afPath ?? "af";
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
  const binary = scope.afPath ?? afPath ?? "af";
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
): { scope: "admitted" | "refused"; code?: string } | null {
  try {
    if (!existsSync(statusFile)) return null;
    const content = readFileSync(statusFile, "utf8").trim();
    if (!content) return null;
    const parsed = JSON.parse(content) as unknown;
    if (typeof parsed !== "object" || parsed === null) return null;
    const scope = (parsed as { scope?: unknown }).scope;
    if (scope !== "admitted" && scope !== "refused") return null;
    const code = (parsed as { code?: unknown }).code;
    return {
      scope,
      ...(typeof code === "string" ? { code } : {}),
    };
  } catch {
    return null;
  }
}
