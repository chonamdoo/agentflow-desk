import { rmSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const outDir = resolve(root, "dist");

const requireFromVitest = createRequire(import.meta.resolve("vitest"));
const viteEntry = requireFromVitest.resolve("vite");
const requireFromVite = createRequire(viteEntry);
const { rolldown } = requireFromVite("rolldown");

rmSync(outDir, { recursive: true, force: true });

const bundle = await rolldown({
  input: resolve(root, "src/index.ts"),
  platform: "node",
  external: [/^node:/, "@anthropic-ai/claude-agent-sdk", "@decimalturn/toml-patch"],
});

try {
  await bundle.write({
    file: resolve(outDir, "index.js"),
    format: "esm",
    sourcemap: true,
  });
} finally {
  await bundle.close();
}
