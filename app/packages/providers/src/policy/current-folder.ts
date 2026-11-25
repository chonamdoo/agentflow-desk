import type { ShellDialect } from "./shell-builder";

export interface FolderNaming {
  shell?: ShellDialect;
  platform?: NodeJS.Platform;
  redefines?: boolean;
}

const BOTH = /^(?:\$PWD|\$\{PWD\}|\$\(\s*pwd\s*\))/;
const PARENTHESES = /^\(\s*(?:pwd|gl|get-location)\s*\)(?:\.(?:path|providerpath))?/i;
const POSIX = /^(?:\$PWD|\$\{PWD\}|\$\(\s*pwd(?:\s+-[LP])?\s*\)|`\s*pwd(?:\s+-[LP])?\s*`)/;
const POWERSHELL =
  /^(?:\$(?:PWD|\{PWD\})|\$?\(\s*(?:\$PWD(?:\.Path)?|pwd|gl|Get-Location)\s*\))(?:\.(?:Path|ProviderPath))?/i;
const CMD = /^%CD%/i;
const ANY = /^(?:\$\{?pwd\}?|\$?\(\s*(?:\$pwd|pwd|gl|get-location)\b|`\s*pwd\b|%cd%)/i;

export function currentFolderLength(value: string, ctx: FolderNaming): number {
  if (ctx.redefines) return 0;
  const win = (ctx.platform ?? process.platform) === "win32";
  const shell = ctx.shell ?? "auto";
  const found =
    shell === "posix"
      ? POSIX.exec(value)
      : shell === "powershell"
        ? POWERSHELL.exec(value)
        : (BOTH.exec(value) ?? PARENTHESES.exec(value) ?? (win ? CMD.exec(value) : null));
  if (!found) return 0;
  const length = found[0].length;
  const next = value[length];
  return next === undefined || next === "/" || (win && next === "\\") ? length : 0;
}

export const namesCurrentFolder = (value: string): boolean => ANY.test(value);

const AT_COMMAND = String.raw`(?:^|[;&|({])\s*(?:(?:builtin|command)\s+)?`;

const REDEFINES = [
  /(?:^|[^\w-])(?:pwd|gl|get-location|git)\s*\(\s*\)/i,
  /\b(?:function|filter)\s+(?:\w+:)?(?:pwd|gl|get-location|git)(?![\w-])/i,
  new RegExp(`${AT_COMMAND}(?:alias|unalias|enable|source|\\.|eval|sal|nal|ipmo|iex)(?=\\s)`, "im"),
  /\b(?:set-alias|new-alias|import-module|invoke-expression)\b/i,
  /\b(?:function|alias):/i,
];

export const redefinesFolderCommands = (command: string): boolean =>
  REDEFINES.some((pattern) => pattern.test(command));
