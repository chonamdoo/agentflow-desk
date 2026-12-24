import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join, sep } from "node:path";

export interface ProviderCli {
  id: string;
  binaryName: string;
}

const REGISTERED = /^supported_providers!\s*\{([^}]*)\}/m;
const DESCRIBED = /ProviderDescriptor\s*\{\s*id: "([^"]+)",[^{}]*?binary_name: "([^"]+)"/g;

export function serverProviderClis(providersDir: string): ProviderCli[] {
  const sources = readdirSync(providersDir)
    .filter((name) => name.endsWith(".rs"))
    .map((name) => readFileSync(join(providersDir, name), "utf8"));
  const registered = sources.flatMap(
    (source) => REGISTERED.exec(source)?.[1]?.match(/=>/g) ?? [],
  ).length;
  const clis = sources.flatMap((source) =>
    Array.from(source.matchAll(DESCRIBED), ([, id, binaryName]) => ({
      id: id as string,
      binaryName: binaryName as string,
    })),
  );
  if (registered === 0 || clis.length !== registered) {
    throw new Error(
      `Cannot read the provider CLI names in ${providersDir}: ${registered} registered, ${clis.length} read`,
    );
  }
  return clis;
}

export function blockProviderClis(
  runDir: string,
  env: NodeJS.ProcessEnv,
  clis: ProviderCli[],
  platform: NodeJS.Platform = process.platform,
): NodeJS.ProcessEnv {
  const dir = join(runDir, "blocked-provider-cli");
  mkdirSync(dir, { recursive: true });
  if (platform === "win32") {
    const blocked = { ...env };
    for (const { id } of clis) {
      blocked[`AFDESK_TEST_DISCOVERY_BIN_${id.toUpperCase()}`] ??= join(dir, "absent");
    }
    return blocked;
  }
  for (const { binaryName } of clis) {
    writeFileSync(join(dir, binaryName), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  }
  const entries = (env.PATH ?? "").split(delimiter).filter((entry) => entry && entry !== dir);
  const outside = entries.findIndex((entry) => !entry.startsWith(`${runDir}${sep}`));
  entries.splice(outside < 0 ? entries.length : outside, 0, dir);
  return { ...env, PATH: entries.join(delimiter) };
}
