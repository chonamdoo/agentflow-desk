import { readFileSync, writeFileSync } from "node:fs";

const read = name => JSON.parse(readFileSync(new URL(`../design/tokens/${name}.json`, import.meta.url), "utf8"));
const colors = read("colors");
const preview = read("preview");
const mobileShell = read("mobile-shell");
const navigationPolicy = read("mobile-navigation");

const depths = ["root", "botDirectory", "projectDetail", "task", "sheet"];
const rule = { always: "true", wide: "wide", never: "false" };
const upper = name => name.replace(/[A-Z]/g, letter => "_" + letter).toUpperCase();

function cssColor(value) {
  const match = /^(#[a-f0-9]{6})\/(0(?:\.\d+)?|1(?:\.0+)?)$/i.exec(value);
  if (!match) return value;
  return match[1] + Math.round(Number(match[2]) * 255).toString(16).padStart(2, "0");
}

function measurements(value) {
  if (!Number.isFinite(value)) throw new Error(`Invalid token value: ${value}`);
  return String(value);
}

const mobilePreviewWebColors = new Set(preview.mobilePreviewWebColors);
for (const id of mobilePreviewWebColors) {
  if (!colors.tokens.some(color => color.id === id)) throw new Error("Unknown preview color " + id);
}

function resolveThemeColors(theme) {
  const tokens = Object.create(null);
  for (const color of colors.tokens) {
    const source = mobilePreviewWebColors.has(color.id) ? "web" : "ios";
    const value = color[theme][source];
    if (!value) throw new Error(`Missing color ios.${theme}.${color.id}`);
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
  for (const [id, from] of Object.entries(preview.aliases)) {
    const source = colors.tokens.find(color => color.id === from)?.[theme]?.web;
    if (!source) throw new Error("Missing theme color " + from);
    tokens[id] = cssColor(source).replace(/^(#[a-f0-9]{6})ff$/i, "$1");
  }
  for (const [id, value] of Object.entries(preview.galleryColors.ios?.[theme] ?? {})) {
    if (!colors.tokens.some(color => color.id === id)) throw new Error("Unknown gallery color " + id);
    tokens[id] = cssColor(value);
  }
  for (const [id, value] of Object.entries(preview[theme])) {
    if (id in tokens) throw new Error("Duplicate theme token " + id);
    tokens[id] = value;
  }
  return tokens;
}

if (!navigationPolicy || Object.keys(navigationPolicy).length !== depths.length ||
    depths.some(name => typeof navigationPolicy[name] !== "string" || !Object.hasOwn(rule, navigationPolicy[name]))) {
  throw new Error("Invalid mobile navigation policy");
}

const swiftDepth = [
  "public enum AgentFlowMobileDepth: Sendable {",
  ...depths.map(name => "    case " + name),
  "",
  "    public func showsTabs(wide: Bool) -> Bool {",
  "        switch self {",
  ...depths.map(name => "        case ." + name + ": " + rule[navigationPolicy[name]]),
  "        }",
  "    }",
  "}",
  ""
].join("\n");

const kotlinDepth = [
  "package com.agentflow.mobile.core.designsystem.theme",
  "",
  "enum class AgentFlowMobileDepth {",
  "    " + depths.map(upper).join(", ") + ";",
  "",
  "    fun showsTabs(wide: Boolean): Boolean = when (this) {",
  ...depths.map(name => "        " + upper(name) + " -> " + rule[navigationPolicy[name]]),
  "    }",
  "}",
  ""
].join("\n");

const iosColors = {
  dark: resolveThemeColors("dark"),
  light: resolveThemeColors("light")
};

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
  const value = iosColors[theme][key];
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

const androidDepthPath = new URL("../mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedMobileDepth.kt", import.meta.url);
const iosDepthPath = new URL("../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedMobileDepth.swift", import.meta.url);
const iosShellPath = new URL("../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowShell.swift", import.meta.url);

const args = process.argv.slice(2);
if (!args.length) {
  writeFileSync(iosShellPath, swiftShell);
  writeFileSync(androidDepthPath, kotlinDepth);
  writeFileSync(iosDepthPath, swiftDepth);
} else if (args.length === 1 && args[0] === "--check") {
  if (readFileSync(androidDepthPath, "utf8") !== kotlinDepth ||
      readFileSync(iosDepthPath, "utf8") !== swiftDepth ||
      readFileSync(iosShellPath, "utf8") !== swiftShell) {
    throw new Error("Run node tools/generate-mobile-tokens.mjs");
  }
  console.log("Verified 3 generated mobile token files");
} else {
  console.error("Usage: node tools/generate-mobile-tokens.mjs [--check]");
  process.exitCode = 2;
}
