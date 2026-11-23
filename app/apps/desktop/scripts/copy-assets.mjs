// Copies runtime assets next to the bundle, like the CLI build: drizzle migrations,
// automation templates and the prebuilt web UI, plus the app's tray, badge and window icons.
import { cpSync, existsSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const outDir = process.env.AFDESK_TSDOWN_OUT_DIR || "dist";
const assets = [
  ["../server/drizzle", `${outDir}/drizzle`],
  ["../server/templates", `${outDir}/templates`],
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
console.log("copied drizzle migrations, automation templates, web assets and icons");
