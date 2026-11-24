import { existsSync, readFileSync } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { join } from "node:path";
import { ProjectConfigFile } from "@codeden/contracts";

const MAX_CACHE_ENTRIES = 128;

interface CachedProjectConfig {
  mtimeMs: number;
  size: number;
  value: ProjectConfigFile | null;
}

const configCache = new Map<string, CachedProjectConfig>();
const inFlightReads = new Map<string, Promise<ProjectConfigFile | null>>();

function setCacheEntry(file: string, entry: CachedProjectConfig): void {
  if (configCache.has(file)) configCache.delete(file);
  configCache.set(file, entry);
  while (configCache.size > MAX_CACHE_ENTRIES) {
    const oldest = configCache.keys().next().value;
    if (oldest === undefined) break;
    configCache.delete(oldest);
  }
}

export function clearProjectConfigCache(): void {
  configCache.clear();
  inFlightReads.clear();
}

export async function readProjectConfigAsync(
  projectPath: string,
): Promise<ProjectConfigFile | null> {
  const file = join(projectPath, ".codeden", "project.json");
  const existing = inFlightReads.get(file);
  if (existing) return existing;

  const load = (async (): Promise<ProjectConfigFile | null> => {
    let info: { mtimeMs: number; size: number };
    try {
      info = await stat(file);
    } catch {
      configCache.delete(file);
      return null;
    }
    const cached = configCache.get(file);
    if (cached && cached.mtimeMs === info.mtimeMs && cached.size === info.size) {
      return cached.value;
    }
    try {
      const text = await readFile(file, "utf8");
      const parsed = ProjectConfigFile.safeParse(JSON.parse(text));
      const value = parsed.success ? parsed.data : null;
      setCacheEntry(file, { mtimeMs: info.mtimeMs, size: info.size, value });
      return value;
    } catch {
      configCache.delete(file);
      return null;
    }
  })();

  const tracked = load.finally(() => {
    if (inFlightReads.get(file) === tracked) inFlightReads.delete(file);
  });
  inFlightReads.set(file, tracked);
  return tracked;
}

/**
 * The repository's `.codeden/project.json` (§9) read from the project root, or null when it is
 * missing or invalid. Small and read on demand (new sessions), so edits apply right away.
 */
export function readProjectConfig(projectPath: string): ProjectConfigFile | null {
  const file = join(projectPath, ".codeden", "project.json");
  if (!existsSync(file)) return null;
  try {
    const parsed = ProjectConfigFile.safeParse(JSON.parse(readFileSync(file, "utf8")));
    return parsed.success ? parsed.data : null;
  } catch {
    return null;
  }
}

/**
 * The provider new sessions in a project default to: the project's own setting, else the
 * repository's `.codeden/project.json` `defaultProvider`, else null (role default / auto).
 */
export function projectDefaultProvider(project: {
  defaultProvider: string | null;
  path: string;
}): string | null {
  return project.defaultProvider ?? readProjectConfig(project.path)?.defaultProvider ?? null;
}
