const EXECUTABLE_EXT_RE =
  /\.(sh|app|command|tool|bat|cmd|exe|ps1|msi|vbs|scr|csh|zsh|bash|fish|ksh|pkg|dmg|run|bin|appimage)$/i;

function fileBasename(nameOrPath: string): string {
  const trimmed = nameOrPath.trim().replace(/[\\/]+$/, "");
  const sep = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return sep === -1 ? trimmed : trimmed.slice(sep + 1);
}

export function isExecutableFile(nameOrPath: string, serverIsExecutable?: boolean): boolean {
  if (typeof serverIsExecutable === "boolean") return serverIsExecutable;
  const base = fileBasename(nameOrPath);
  if (!base) return false;
  return EXECUTABLE_EXT_RE.test(base);
}
