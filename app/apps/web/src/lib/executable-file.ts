const EXECUTABLE_EXT_RE =
  /\.(sh|app|command|tool|bat|cmd|exe|ps1|msi|vbs|scr|csh|zsh|bash|fish|ksh|pkg|dmg|run|bin|appimage|mpkg|action|workflow|terminal|scpt|jar|com|deb|rpm)$/i;

const APP_BUNDLE_INNER_RE = /\.app\/contents\//i;

function normalizeSlashes(path: string): string {
  return path.trim().replaceAll("\\", "/");
}

function fileBasename(nameOrPath: string): string {
  const trimmed = normalizeSlashes(nameOrPath).replace(/\/+$/, "");
  const sep = trimmed.lastIndexOf("/");
  return sep === -1 ? trimmed : trimmed.slice(sep + 1);
}

export function isExecutableFile(nameOrPath: string, serverIsExecutable?: boolean): boolean {
  if (typeof serverIsExecutable === "boolean") return serverIsExecutable;
  const normalized = normalizeSlashes(nameOrPath);
  if (!normalized) return false;
  if (APP_BUNDLE_INNER_RE.test(normalized)) return true;
  const base = fileBasename(normalized);
  if (!base) return false;
  return EXECUTABLE_EXT_RE.test(base);
}
