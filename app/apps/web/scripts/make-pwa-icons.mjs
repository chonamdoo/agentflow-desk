import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { chromium } from "@playwright/test";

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
const BG = darkColor("tile_bg");
const EMBER = darkColor("tile_fg");
const SQUIRCLE_PATH =
  "M512 0C204.8 0 102.4 0 51.2 51.2 0 102.4 0 204.8 0 512s0 409.6 51.2 460.8C102.4 1024 204.8 1024 512 1024s409.6 0 460.8-51.2C1024 921.6 1024 819.2 1024 512s0-409.6-51.2-460.8C921.6 0 819.2 0 512 0Z";
const MONOGRAM_PATH =
  "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z";

const mark = `
  <path d="${MONOGRAM_PATH}" fill="${EMBER}"/>
  <rect x="372" y="588" width="280" height="90" rx="45" fill="${EMBER}"/>`;

const tile = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <path d="${SQUIRCLE_PATH}" fill="${BG}"/>${mark}
</svg>`;

const fullBleed = (scale) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <rect width="1024" height="1024" fill="${BG}"/>
  <g transform="translate(512 512) scale(${scale}) translate(-512 -512)">${mark}
  </g>
</svg>`;

const favicon = tile
  .replace("viewBox=", 'width="1024" height="1024" role="img" aria-label="AgentFlow" viewBox=')
  .replace(
    mark,
    `<g fill="${EMBER}" stroke="${EMBER}" stroke-linejoin="round">
    <path d="${MONOGRAM_PATH}" stroke-width="36"/>
    <rect x="358" y="574" width="308" height="118" rx="59" stroke="none"/>
  </g>`,
  );
writeFileSync(resolve(root, "public/favicon.svg"), `${favicon}\n`);

const outputs = [
  ["public/icons/icon-192.png", tile, 192],
  ["public/icons/icon-512.png", tile, 512],
  ["public/icons/maskable-192.png", fullBleed(0.72), 192],
  ["public/icons/maskable-512.png", fullBleed(0.72), 512],
  ["public/apple-touch-icon.png", fullBleed(1), 180],
];

if (process.argv.includes("--native")) {
  const ios =
    "../../../mobile/ios/AgentFlowApp/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png";
  outputs.push([
    ios,
    fullBleed(1)
      .replaceAll(BG, darkColor("tile_bg", "ios"))
      .replaceAll(EMBER, darkColor("tile_fg", "ios")),
    1024,
  ]);
  const mac = resolve(root, "../../../experiments/desk-gpui/assets/app-icon-macos.svg");
  const svg = readFileSync(mac, "utf8");
  writeFileSync(
    mac,
    svg
      .replace(
        /(<path [^>]*fill=")#[0-9a-f]{6}/i,
        (_, prefix) => prefix + darkColor("tile_bg", "gpui"),
      )
      .replace(
        /(<g [^>]*fill=")#[0-9a-f]{6}/i,
        (_, prefix) => prefix + darkColor("tile_fg", "gpui"),
      ),
  );
}

const browser = await chromium.launch(
  process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
    ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }
    : undefined,
);
try {
  const page = await browser.newPage();
  for (const [file, svg, size] of outputs) {
    await page.setViewportSize({ width: size, height: size });
    await page.setContent(
      `<html><body style="margin:0;background:transparent">${svg.replace(
        "<svg ",
        `<svg width="${size}" height="${size}" `,
      )}</body></html>`,
    );
    const png = await page.screenshot({
      omitBackground: true,
      clip: { x: 0, y: 0, width: size, height: size },
    });
    const out = resolve(root, file);
    mkdirSync(dirname(out), { recursive: true });
    writeFileSync(out, png);
    console.log(`wrote ${file} (${size}px)`);
  }
} finally {
  await browser.close();
}
