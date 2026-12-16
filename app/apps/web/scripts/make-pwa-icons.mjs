import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const colors = JSON.parse(
  readFileSync(resolve(root, "../../../design/tokens/colors.json"), "utf8"),
);
const darkColor = (id, platform = "web") =>
  colors.tokens.find((token) => token.id === id).dark[platform];
const background = darkColor("bg");
const indexPath = resolve(root, "index.html");
const manifestPath = resolve(root, "public/manifest.webmanifest");
writeFileSync(
  indexPath,
  readFileSync(indexPath, "utf8").replace(
    /(<meta name="theme-color" content=")#[a-f0-9]{6}/i,
    (_, prefix) => prefix + background,
  ),
);
writeFileSync(
  manifestPath,
  readFileSync(manifestPath, "utf8").replace(
    /("(?:theme|background)_color": ")#[a-f0-9]{6}/gi,
    (_, prefix) => prefix + background,
  ),
);
const icons = resolve(root, "../../../design/ui/agentflow/icons");
const outputs = [
  ["web/favicon.svg", "public/favicon.svg"],
  ["web/apple-touch-icon.png", "public/apple-touch-icon.png"],
];
for (const size of [192, 512]) {
  outputs.push(
    [`web/icon-${size}x${size}.png`, `public/icons/icon-${size}.png`],
    [`web/icon-maskable-${size}x${size}.png`, `public/icons/maskable-${size}.png`],
  );
}

if (process.argv.includes("--native")) {
  outputs.push([
    "ios/AppIcon.appiconset/AppIcon-ios-marketing-1024@1x.png",
    "../../../mobile/ios/AgentFlowApp/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png",
  ]);
}

for (const [asset, output] of outputs) {
  const target = resolve(root, output);
  mkdirSync(dirname(target), { recursive: true });
  copyFileSync(resolve(icons, asset), target);
}
