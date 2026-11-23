import { existsSync, realpathSync } from "node:fs";
import { parseArgs } from "node:util";
import type { RunnerLock } from "@codeden/contracts";
import type { ProcessRow } from "./process/inside";

function isRunnerScript(scriptPath: string | undefined): boolean {
  if (!scriptPath) return false;
  const normalized = scriptPath.replace(/\\/g, "/");
  const scriptBase = normalized.split("/").pop()?.toLowerCase() ?? "";
  if (/^runner(?:\.[cm]?[jt]s)?$/i.test(scriptBase)) {
    return true;
  }
  if (
    /^(?:main|index)\.[cm]?[jt]s$/i.test(scriptBase) &&
    /(?:^|\/)runner\/(?:src|dist)\//i.test(normalized)
  ) {
    return true;
  }
  return false;
}

const RUNTIME_EXES = new Set([
  "node",
  "node.exe",
  "bun",
  "bun.exe",
  "tsx",
  "deno",
  "deno.exe",
  "electron",
  "electron.exe",
]);

const RUNTIME_VALUE_FLAGS = new Set([
  "-r",
  "--require",
  "--import",
  "--loader",
  "--experimental-loader",
]);
const RUNTIME_SWITCHES = new Set([
  "--inspect",
  "--inspect-brk",
  "--enable-source-maps",
  "--no-warnings",
]);

export const runnerArgOptions = {
  home: { type: "string" },
  fake: { type: "boolean", default: false },
  "no-builtin": { type: "boolean", default: false },
  replay: { type: "string", multiple: true },
  "mcp-upstream": { type: "string" },
  opencode: { type: "string" },
  backend: { type: "string" },
} as const;

function runnerArguments(args: string[], exe: string): number | undefined {
  const base = exe.split(/[\\/]/).pop()?.toLowerCase() ?? "";
  if (/^(?:codeden-)?runner(?:\.exe)?$/.test(base)) return 0;
  const app = /^(?:codeden|agentflow(?: desk)?)(?:\.exe)?$/.test(base);
  if (app && args[0] === "runner") return 1;
  const selfExe = process.execPath.split(/[\\/]/).pop()?.toLowerCase();
  if (
    !app &&
    !RUNTIME_EXES.has(base) &&
    base !== selfExe &&
    !/^(?:codeden|agentflow) helper/.test(base)
  ) {
    return undefined;
  }

  let index = 0;
  while (args[index]?.startsWith("-")) {
    const token = args[index] ?? "";
    if (token === "--") {
      index += 1;
      break;
    }
    const [flag = ""] = token.split("=", 1);
    if (RUNTIME_VALUE_FLAGS.has(flag)) {
      index += token === flag ? 2 : 1;
    } else if (RUNTIME_SWITCHES.has(flag)) {
      index += 1;
    } else {
      return undefined;
    }
  }
  return isRunnerScript(args[index]) ? index + 1 : undefined;
}

function flatExecutable(line: string, exe: string | null): [string, string] {
  const knownExe = [exe, process.execPath].find((path) => path && line.startsWith(`${path} `));
  if (knownExe) return [knownExe, line.slice(knownExe.length + 1)];
  const first = /^(?:"([^"]+)"|'([^']+)'|(\S+))(?:\s|$)/.exec(line);
  const path = first?.[1] ?? first?.[2] ?? first?.[3] ?? "";
  if (first?.[3] && /^(?:\/|\w:\/)/.test(path) && !existsSync(path)) {
    const bundle =
      /^((?:\/|\w:\/).*?\.app\/Contents\/(?:MacOS|Frameworks\/[^/]+\.app\/Contents\/MacOS)\/(?:AgentFlow Desk|(?:CodeDen|AgentFlow) Helper(?: \([^)]*\))?|\S+))(?:\s|$)/i.exec(
        line,
      );
    if (bundle?.[1] && existsSync(bundle[1])) {
      return [exe ?? bundle[1], line.slice(bundle[0].length)];
    }
  }
  return [exe ?? path, line.slice(first?.[0].length ?? 0)];
}

function flatEntrypointArgs(text: string): { args: string[]; ends: number[] } {
  const args: string[] = [];
  const ends: number[] = [];
  const words = [...text.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)];
  const absolutePath = /^(?:[\\/]|\w:[\\/])/;
  const scriptSuffix = /\.[cm]?[jt]sx?$/i;
  for (let index = 0; index < words.length; index++) {
    const match = words[index];
    if (!match || match[0] === "--home" || match[0].startsWith("--home=")) break;
    let value = match[1] ?? match[2] ?? match[0];
    let end = match.index + match[0].length;
    if (match[3] && absolutePath.test(value) && !scriptSuffix.test(value) && !existsSync(value)) {
      for (let next = index + 1; next < words.length; next++) {
        const part = words[next];
        const tail = part?.[3];
        if (!part || !tail || tail.startsWith("-") || absolutePath.test(tail)) break;
        if (!scriptSuffix.test(tail)) continue;
        if (/[\\/]/.test(tail)) {
          const pathEnd = part.index + tail.length;
          const path = text.slice(match.index, pathEnd);
          const archive = /^(.*?\.asar)(?:[\\/])/.exec(path)?.[1];
          if (existsSync(path) || (archive && existsSync(archive))) {
            end = pathEnd;
            value = path;
            index = next;
          }
        }
        break;
      }
    }
    args.push(value);
    ends.push(end);
  }
  return { args, ends };
}

const FLAT_RUNNER_FLAG = new RegExp(
  ` (?=--(?:${Object.keys(runnerArgOptions).join("|")})(?:[ =]|$)|--(?: |$))`,
);

function flatRunnerArgs(rest: string): string[] {
  const args: string[] = [];
  while (rest.length > 0) {
    const flag = /^--[^ =]+/.exec(rest)?.[0];
    if (flag === undefined) return [...args, rest];
    rest = rest.slice(flag.length);
    const option = runnerArgOptions[flag.slice(2) as keyof typeof runnerArgOptions];
    if (option?.type !== "string") {
      args.push(flag);
      if (rest && !rest.startsWith(" ")) return [...args, rest];
      rest = rest.slice(1);
      continue;
    }
    const equals = rest.startsWith("=");
    if (!equals && !rest.startsWith(" ")) return [...args, flag];
    rest = rest.slice(1);
    const quoted = /^(?:"([^"]*)"|'([^']*)')(?= |$)/.exec(rest);
    const end = quoted?.[0].length ?? rest.search(FLAT_RUNNER_FLAG);
    const value = quoted?.[1] ?? quoted?.[2] ?? rest.slice(0, end < 0 ? undefined : end);
    if (equals) args.push(`${flag}=${value}`);
    else args.push(flag, value);
    rest = end < 0 ? "" : rest.slice(end + 1);
  }
  return args;
}

function passesHome(row: ProcessRow, home: string): boolean {
  if (!home) return false;
  let args: string[];
  if (row.argv?.length) {
    const [exe = "", ...runtimeArgs] = row.argv;
    const index = runnerArguments(runtimeArgs, row.exe ?? exe);
    if (index === undefined) return false;
    args = runtimeArgs.slice(index);
  } else {
    const [exe, rest] = flatExecutable(row.commandLine ?? "", row.exe);
    const { args: runtimeArgs, ends } = flatEntrypointArgs(rest);
    const index = runnerArguments(runtimeArgs, exe);
    if (index === undefined) return false;
    args = flatRunnerArgs(index === 0 ? rest : rest.slice((ends[index - 1] ?? 0) + 1));
  }

  try {
    const actual = parseArgs({ args, options: runnerArgOptions, allowPositionals: false }).values
      .home;
    if (actual === home) return true;
    if (!actual) return false;
    try {
      return realpathSync(actual) === realpathSync(home);
    } catch {
      return false;
    }
  } catch {
    return false;
  }
}

export function isLockOwner(row: ProcessRow | undefined, lock: RunnerLock, home: string): boolean {
  if (
    row?.pid !== lock.pid ||
    row.startedAt === null ||
    (!row.commandLine && (!row.argv || row.argv.length === 0))
  ) {
    return false;
  }
  const written = Date.parse(lock.startedAt);
  return row.startedAt <= written && passesHome(row, home);
}
