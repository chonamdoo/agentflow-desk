import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve, sep } from "node:path";

export interface ProviderClis {
  ids: string[];
  binaryNames: string[];
}

const SERVER_CRATES_DIR = resolve(import.meta.dirname, "../../../../../server-rs/crates");
const ADAPTERS = /^supported_providers!\s*\{([^}]*)\}/m;
const BINARY_NAME = /binary_name: "([^"]*)"/g;
const REGISTRY_ID = /=>\s*ProviderRegistration\s*\{\s*id: "([^"]+)"/g;
const TEST_MODULE = /^#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{/gm;

function stripTestModules(source: string): string {
  let out = "";
  let cursor = 0;
  TEST_MODULE.lastIndex = 0;
  for (let match = TEST_MODULE.exec(source); match !== null; match = TEST_MODULE.exec(source)) {
    out += source.slice(cursor, match.index);
    let depth = 1;
    let index = match.index + match[0].length;
    while (index < source.length && depth > 0) {
      const ch = source[index];
      if (ch === "{") depth += 1;
      else if (ch === "}") depth -= 1;
      index += 1;
    }
    cursor = index;
    TEST_MODULE.lastIndex = index;
  }
  return out + source.slice(cursor);
}

function captures(source: string, pattern: RegExp): string[] {
  return Array.from(source.matchAll(pattern), (match) => match[1] as string);
}

export function serverProviderClis(cratesDir = SERVER_CRATES_DIR): ProviderClis {
  const adapterDir = join(cratesDir, "af-desk-server/src/providers");
  const adapters = readdirSync(adapterDir)
    .filter((name) => name.endsWith(".rs"))
    .map((name) => stripTestModules(readFileSync(join(adapterDir, name), "utf8")));
  const registered = adapters.flatMap(
    (source) => ADAPTERS.exec(source)?.[1]?.match(/=>/g) ?? [],
  ).length;
  const binaryNames = adapters.flatMap((source) => captures(source, BINARY_NAME));
  const ids = captures(
    readFileSync(join(cratesDir, "af-policy/src/providers.rs"), "utf8"),
    REGISTRY_ID,
  );
  if (registered === 0 || binaryNames.length !== registered || ids.length !== registered) {
    throw new Error(
      `Cannot read the provider CLIs in ${cratesDir}: ${registered} adapters, ${binaryNames.length} CLI names, ${ids.length} ids`,
    );
  }
  return { ids, binaryNames };
}

export function blockProviderClis(
  runDir: string,
  env: NodeJS.ProcessEnv,
  { ids, binaryNames }: ProviderClis,
  platform: NodeJS.Platform = process.platform,
): NodeJS.ProcessEnv {
  const dir = join(runDir, "blocked-provider-cli");
  mkdirSync(dir, { recursive: true });
  if (platform === "win32") {
    const blocked = { ...env };
    for (const id of ids) {
      blocked[`AFDESK_TEST_DISCOVERY_BIN_${id.toUpperCase()}`] ??= join(dir, "absent");
    }
    return blocked;
  }
  for (const binaryName of binaryNames.filter(Boolean)) {
    writeFileSync(join(dir, binaryName), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  }
  const entries = (env.PATH ?? "").split(delimiter).filter((entry) => entry && entry !== dir);
  const outside = entries.findIndex(
    (entry) => entry !== runDir && !entry.startsWith(`${runDir}${sep}`),
  );
  entries.splice(outside < 0 ? entries.length : outside, 0, dir);
  return { ...env, PATH: entries.join(delimiter) };
}
