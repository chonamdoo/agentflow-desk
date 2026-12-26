import { mobileNavigation } from "./mobile-navigation.mjs";
import { readScreens } from "./preview.mjs";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";

const read = name => JSON.parse(readFileSync(new URL(`../../../design/tokens/${name}.json`, import.meta.url), "utf8"));
const colors = read("colors");
const primitives = read("primitives");
const spacing = read("spacing");
const preview = read("preview");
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

const mobilePreviewWebColors = new Set(preview.mobilePreviewWebColors);
for (const id of mobilePreviewWebColors) {
  if (!colors.tokens.some(color => color.id === id)) throw new Error("Unknown preview color " + id);
}

function previewColor(color, theme, platform) {
  const mobile = platform === "android" || platform === "ios";
  const source = mobile && mobilePreviewWebColors.has(color.id) ? "web" : platform;
  return color[theme][source];
}

function previewValues(token, platform) {
  const mobile = platform === "android" || platform === "ios";
  const source = mobile && token.targets === "web_gpui" ? "web" : platform;
  return token.values[source];
}

function themeTokens(platform, theme) {
  const tokens = Object.create(null);
  for (const color of colors.tokens) {
    const value = previewColor(color, theme, platform);
    if (!value) throw new Error(`Missing color ${platform}.${theme}.${color.id}`);
    tokens[color.id] = cssColor(value);
  }
  const cssToId = new Map(colors.tokens.map(color => [color.symbols.css, color.id]));
  const resolveColor = (id, seen = new Set()) => {
    const value = tokens[id];
    const ref = /^var\((--[a-zA-Z0-9_-]+)\)$/.exec(value);
    if (!ref) return value;
    const targetId = cssToId.get(ref[1]);
    if (!targetId || seen.has(id)) throw new Error(`Invalid color var reference ${id}: ${value}`);
    seen.add(id);
    const resolved = resolveColor(targetId, seen);
    tokens[id] = resolved;
    return resolved;
  };
  for (const color of colors.tokens) resolveColor(color.id);
  for (const token of spacing.tokens) tokens[token.id] = measurements(token.px, "px");
  for (const token of primitives.component_sizes) tokens[token.id] = measurements(previewValues(token, platform), "px");
  for (const token of primitives.radii) tokens[`r_${token.id}`] = measurements(previewValues(token, platform), "px");
  for (const token of primitives.borders) tokens[`border_${token.id}`] = measurements(token.px, "px");
  for (const token of primitives.typography) {
    const { size, line_height } = previewValues(token, platform);
    tokens[`type_${token.id}`] = measurements(size, "px");
    tokens[`line_${token.id}`] = platform === "ios" && line_height === undefined
      ? "normal"
      : measurements(line_height, "px");
  }
  for (const token of primitives.durations) tokens[token.id] = measurements(token.ms, "ms");
  for (const token of primitives.opacity) tokens[token.id] = measurements(token.value);
  for (const [id, token] of Object.entries(primitives.motion)) tokens[id] = measurements(token.value);
  const message = primitives.typography.find(item => item.id === "message");
  const defaults = previewValues(message, platform);
  const selected = defaults.line_height === undefined ? message.values.web : defaults;
  tokens.line_message = measurements(selected.line_height / selected.size);
  for (const [id, from] of Object.entries(preview.aliases)) {
    const source = colors.tokens.find(color => color.id === from)?.[theme]?.web;
    if (!source) throw new Error("Missing theme color " + from);
    tokens[id] = cssColor(source).replace(/^(#[a-f0-9]{6})ff$/i, "$1");
  }
  for (const [id, value] of Object.entries(preview.galleryColors[platform]?.[theme] ?? {})) {
    if (!colors.tokens.some(color => color.id === id)) throw new Error("Unknown gallery color " + id);
    tokens[id] = cssColor(value);
  }
  if (!tokens.stroke) throw new Error("Missing gallery stroke");
  tokens.line = tokens.stroke;
  for (const [id, value] of Object.entries(preview[theme])) {
    if (id in tokens) throw new Error("Duplicate theme token " + id);
    tokens[id] = value;
  }
  const tail = new Set(preview.galleryTail);
  if (tail.size !== preview.galleryTail.length) throw new Error("Duplicate gallery token");
  const first = Object.keys(tokens).filter(id => !tail.has(id));
  return Object.fromEntries([...first, ...tail].map(id => {
    if (!Object.hasOwn(tokens, id)) throw new Error("Unknown gallery token " + id);
    return [id, tokens[id]];
  }));
}

const tokens = {};
for (const [device, platform] of Object.entries(platforms)) {
  tokens[device] = { dark: themeTokens(platform, "dark"), light: themeTokens(platform, "light") };
}

const target = new URL("../../../design/ui/agentflow/index.html", import.meta.url);
const html = readFileSync(target, "utf8");
const output = `window.afDesignTokens = ${JSON.stringify(tokens, null, 2)};`;
const block = /^window\.afDesignTokens = \{[\s\S]*?^\};/gm;
const matches = [...html.matchAll(block)];
if (matches.length !== 1) throw new Error("Expected one shared theme block");
const keySource = /^const keys=\(\)=>Object\.keys\(window\.afDesignTokens\[dev\.value\]\[theme\.value\]\)(?:\.filter\(id=>id!=='border_focus'\))?$/gm;
const visibleKeys = "const keys=()=>Object.keys(window.afDesignTokens[dev.value][theme.value]).filter(id=>id!=='border_focus')";
if ([...html.matchAll(keySource)].length !== 1) throw new Error("Expected one gallery key list");
const navigation = mobileNavigation(read("mobile-navigation"), html.replace(block, () => output).replace(keySource, () => visibleKeys));
const generated = navigation.preview;
const androidDepth = new URL("../../../mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedMobileDepth.kt", import.meta.url);
const iosDepth = new URL("../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedMobileDepth.swift", import.meta.url);
const iosShell = new URL("../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowShell.swift", import.meta.url);
const mobileShell = read("mobile-shell");
const shellKeys = [
  "tabletMinWidth", "projectSplitMinWidth", "projectListWidth", "tabHeight", "tabHorizontalInset", "tabGap", "tabPadding", "tabBottomGap",
  "composerHeight", "composerHorizontalInset", "composerTabGap", "iosStartCardHeight",
  "startHeadingSize", "startHeadingMax", "startHeadingWidthPermille", "startHeadingLinePercent",
  "statusDotSize", "statusDotBorder", "drawerShadowOffsetX", "drawerShadowBlur"
];
const shadowBytes = ["Red", "Green", "Blue", "AlphaByte"].map(channel => {
  const value = mobileShell["drawerShadow" + channel];
  if (!Number.isInteger(value) || value < 0 || value > 255) throw new Error("Invalid drawer shadow " + channel);
  return value;
});
function swiftRGBA(name, bytes) {
  return "    static let " + name + ": (UInt8, UInt8, UInt8, UInt8) = (" + bytes.join(", ") + ")";
}
function swiftColor(theme, name, key) {
  const value = tokens.iOS[theme][key];
  if (!/^#[0-9a-f]{6}$/i.test(value)) throw new Error("Invalid " + key + " color for " + theme);
  const rgb = Buffer.from(value.slice(1), "hex");
  return swiftRGBA(theme + name, [...rgb, 255]);
}
function mobileSize(key) {
  const size = mobileShell[key];
  if (!Number.isFinite(size) || size <= 0) throw new Error("Invalid mobile shell dimension " + key);
  return measurements(size);
}
for (const key of ["startCardHeight", "androidComposerHeight", "androidComposerControlInset"]) {
  mobileSize(key);
}
function swiftSize(key) {
  return "    static let " + key + ": CGFloat = " + mobileSize(key);
}
const swiftShell = [
  "import CoreGraphics", "", "enum GeneratedAgentFlowShell {",
  ...["dark", "light"].flatMap(theme => [
    swiftColor(theme, "Drawer", "sidebar"),
    swiftColor(theme, "Canvas", "canvas"),
    swiftColor(theme, "MintSoft", "mintSoft"),
    swiftColor(theme, "MintInk", "mintInk"),
    swiftColor(theme, "QuietInk", "fg2")
  ]),
  swiftRGBA("drawerShadow", shadowBytes), ...shellKeys.map(swiftSize), "}", ""
].join("\n");
const args = process.argv.slice(2);
if (!args.length) {
  writeFileSync(target, generated);
  writeFileSync(iosShell, swiftShell);
  writeFileSync(androidDepth, navigation.kotlin);
  writeFileSync(iosDepth, navigation.swift);
} else if (args.length === 1 && args[0] === "--check") {
  const entries = readdirSync(new URL("./", target), { recursive: true }).filter(n => n.endsWith(".html"));
  if (entries.length !== 1 || entries[0] !== "index.html") throw new Error("Expected a single design gallery");
  if (readFileSync(androidDepth, "utf8") !== navigation.kotlin || readFileSync(iosDepth, "utf8") !== navigation.swift || html !== generated || readFileSync(iosShell, "utf8") !== swiftShell) throw new Error("Run node docs/design/agentflow-1215/generate-tokens.mjs");
  for (const name of ["afVariables", "mountProjectRail", "mountAgentSidebar", "mountComposerCandidates", "mountFinalComposer", "reviewRender", "openScreen"]) {
    const definition = "function " + name + "(";
    const start = html.indexOf(definition);
    if (start < matches[0].index || html.lastIndexOf(definition) !== start) throw new Error("Missing or duplicate " + name);
    if (html.split(name).length < 3) throw new Error("Unused component " + name);
  }
  for (const match of html.matchAll(/"[\w-]+":"([A-Za-z0-9+/]{512,}={0,2})"/g)) {
    const page = Buffer.from(match[1], "base64").toString();
    if (/menu\.id\s*=\s*["']af-candidates|function mountComposerCandidates\s*\(/.test(page)) {
      throw new Error("Embedded pages must use the shared composer");
    }
  }
  const screens = readScreens(html);
  const seen = new Set();
  const files = JSON.parse(html.match(/,files=(\{.+\}),views=/m)[1]);
  for (const { id, views } of screens) {
    if (seen.has(id) || !Object.keys(views).length) throw new Error("Invalid screen " + id);
    seen.add(id);
    for (const [platform, [kind]] of Object.entries(views)) {
      const content = files[kind === "base" ? "final" : kind];
      if (!(platform in platforms) || !content || !Buffer.from(content, "base64").toString().includes("<html")) throw new Error("Broken screen " + id);
    }
  }
  for (const id of ["d-start", "d-writing", "base-home", "flow-addressed", "flow-offline", "usage-ok"]) {
    if (!seen.has(id)) throw new Error("Missing screen " + id);
  }
  console.log(screens.length, "design screens linked to the shared theme");
} else {
  console.error("Usage: node generate-tokens.mjs [--check]");
  process.exitCode = 2;
}
