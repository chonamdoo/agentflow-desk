import { readdirSync, readFileSync, writeFileSync } from "node:fs";

const read = name => JSON.parse(readFileSync(new URL(`../../../design/tokens/${name}.json`, import.meta.url), "utf8"));
const colors = read("colors");
const primitives = read("primitives");
const spacing = read("spacing");
const platforms = { Mac: "gpui", Web: "web", Android: "android", iOS: "ios" };

function cssColor(value) {
  const match = /^(#[a-f0-9]{6})\/(0(?:\.\d+)?|1(?:\.0+)?)$/i.exec(value);
  if (!match) return value;
  return match[1] + Math.round(Number(match[2]) * 255).toString(16).padStart(2, "0");
}

function measurements(value, unit = "") {
  if (!Number.isFinite(value)) throw new Error(`Invalid token value: ${value}`);
  return String(value) + unit;
}

function themeTokens(platform, theme) {
  const tokens = Object.create(null);
  for (const color of colors.tokens) {
    const value = color[theme][platform];
    if (!value) throw new Error(`Missing color ${platform}.${theme}.${color.id}`);
    tokens[color.id] = cssColor(value);
  }
  for (const token of spacing.tokens) tokens[token.id] = measurements(token.px, "px");
  for (const token of primitives.component_sizes) tokens[token.id] = measurements(token.values[platform], "px");
  for (const token of primitives.radii) tokens[`r_${token.id}`] = measurements(token.values[platform], "px");
  for (const token of primitives.borders) tokens[`border_${token.id}`] = measurements(token.px, "px");
  for (const token of primitives.typography) {
    const { size, line_height } = token.values[platform];
    tokens[`type_${token.id}`] = measurements(size, "px");
    tokens[`line_${token.id}`] = platform === "ios" && line_height === undefined
      ? "normal"
      : measurements(line_height, "px");
  }
  for (const token of primitives.durations) tokens[token.id] = measurements(token.ms, "ms");
  for (const token of primitives.opacity) tokens[token.id] = measurements(token.value);
  for (const [id, token] of Object.entries(primitives.motion)) tokens[id] = measurements(token.value);
  return tokens;
}

const tokens = {};
for (const [device, platform] of Object.entries(platforms)) {
  tokens[device] = { dark: themeTokens(platform, "dark"), light: themeTokens(platform, "light") };
}

const target = new URL("./tokens.js", import.meta.url);
const output = `window.afDesignTokens = ${JSON.stringify(tokens, null, 2)};\n`;
const args = process.argv.slice(2);
if (!args.length) {
  writeFileSync(target, output);
} else if (args.length === 1 && args[0] === "--check") {
  const dir = new URL("./", import.meta.url);
  for (const file of readdirSync(dir).filter(name => name.endsWith(".html"))) {
    const source = readFileSync(new URL(file, dir), "utf8");
    const shared = ["tokens.js", "theme.js"];
    if (file === "project-flow.html" || file === "wireframes.html") shared.push("project-rail.js", "composer-candidates.js");
    if (shared.includes("composer-candidates.js")) {
      const embedded = [...source.matchAll(/"[\w-]+":"([A-Za-z0-9+/]{512,}={0,2})"/g)];
      const pages = [source, ...embedded.map(match => Buffer.from(match[1], "base64").toString())];
      if (pages.some(page => /(?:menu\.id\s*=\s*["']af-candidates|function mountComposerCandidates\s*\()/.test(page))) {
        throw new Error(file + " must use the shared composer instead of an inline copy");
      }
      if (!source.includes("mountComposerCandidates")) throw new Error(file + " does not mount the composer");
    }
    let previous = -1;
    for (const component of shared) {
      readFileSync(new URL(component, dir), "utf8");
      const tag = `<script src="${component}"></script>`;
      const index = source.indexOf(tag);
      if (index <= previous || source.lastIndexOf(tag) !== index) throw new Error(`${file} must load ${shared.join(", ")} in order`);
      previous = index;
    }
  }
  if (readFileSync(target, "utf8") !== output) {
    console.error("tokens.js is stale. Run node docs/design/agentflow-1215/generate-tokens.mjs");
    process.exitCode = 1;
  }
} else {
  console.error("Usage: node generate-tokens.mjs [--check]");
  process.exitCode = 2;
}
