import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const repoRoot = resolve(root, "../../..");
const outDir = process.env.AFDESK_TSDOWN_OUT_DIR || "dist";
const assets = [
  ["../server/drizzle", `${outDir}/drizzle`],
  ["../server/templates", `${outDir}/templates`],
  ["../server/src/bots/scenarios/builtin-skills", `${outDir}/builtin-skills`],
  ["../web/dist", `${outDir}/web`],
  ["assets", `${outDir}/assets`],
  ["../../THIRD_PARTY_NOTICES.txt", `${outDir}/THIRD_PARTY_NOTICES.txt`],
  ["../../LICENSE", `${outDir}/LICENSE`],
];
for (const [from, to] of assets) {
  const src = resolve(root, from);
  if (!existsSync(src)) throw new Error(`Missing ${src}; build the workspace first`);
  rmSync(resolve(root, to), { recursive: true, force: true });
  cpSync(src, resolve(root, to), { recursive: true });
}

const binName = process.platform === "win32" ? "af-provider-exec.exe" : "af-provider-exec";
const explicitExec = process.env.AF_PROVIDER_EXEC_PATH?.trim();
const defaultExec = resolve(repoRoot, "target/release", binName);
const binSrc = explicitExec && existsSync(explicitExec) ? explicitExec : defaultExec;
if (!existsSync(binSrc)) {
  const cargoToml = resolve(repoRoot, "Cargo.toml");
  if (existsSync(cargoToml)) {
    const built = spawnSync("cargo", ["build", "--release", "--manifest-path", cargoToml], {
      stdio: "inherit",
    });
    if (built.status !== 0) {
      throw new Error(`Failed to build af-provider-exec via ${cargoToml}`);
    }
  }
}
if (!existsSync(binSrc)) {
  throw new Error(`Missing af-provider-exec binary at ${binSrc}`);
}
const binDir = resolve(root, `${outDir}/bin`);
mkdirSync(binDir, { recursive: true });
const binDest = resolve(binDir, binName);
copyFileSync(binSrc, binDest);
if (process.platform !== "win32") {
  chmodSync(binDest, 0o755);
}

const extDestRoot = resolve(root, `${outDir}/extensions`);
rmSync(extDestRoot, { recursive: true, force: true });
mkdirSync(extDestRoot, { recursive: true });
for (const extName of ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"]) {
  const extSrc = resolve(repoRoot, "extensions", extName);
  if (existsSync(extSrc)) {
    cpSync(extSrc, resolve(extDestRoot, extName), { recursive: true });
  }
}
console.log(
  "copied drizzle migrations, automation templates, web assets, icons, af-provider-exec and extensions",
);
