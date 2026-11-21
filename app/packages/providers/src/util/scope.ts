import { existsSync, readFileSync } from "node:fs";

export interface AfScope {
  run: string;
  task: string;
  attempt: number;
  statusFile: string;
}

export function shellQuote(arg: string): string {
  return `'${arg.replace(/'/g, "'\\''")}'`;
}

export function wrapCommand(
  scope: AfScope,
  exe: string,
  args: string[],
  afPath?: string,
): { command: string; args: string[] } {
  return {
    command: afPath ?? "af",
    args: [
      "scope",
      "exec",
      "--run",
      scope.run,
      "--task",
      scope.task,
      "--attempt",
      String(scope.attempt),
      "--status-file",
      scope.statusFile,
      "--",
      exe,
      ...args,
    ],
  };
}

export function wrapperScript(scope: AfScope, exe: string, afPath?: string): string {
  const af = afPath ?? "af";
  const commonArgs = [
    shellQuote(af),
    "scope",
    "exec",
    "--run",
    shellQuote(scope.run),
    "--task",
    shellQuote(scope.task),
    "--attempt",
    shellQuote(String(scope.attempt)),
    "--status-file",
    shellQuote(scope.statusFile),
    "--",
  ];
  let target: string;
  if (exe.startsWith("node ") || /\.[cm]?js$/i.test(exe)) {
    const script = exe.startsWith("node ") ? exe.slice(5).trim() : exe;
    target = `node ${shellQuote(script)}`;
  } else {
    target = shellQuote(exe);
  }
  return `#!/bin/sh\nexec ${commonArgs.join(" ")} ${target} "$@"\n`;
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
