import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { chromium } from "playwright-core";

const root = resolve(import.meta.dirname, "..");
const BG = "#0B0D12";
const EMBER = "#F5A93C";
const SQUIRCLE_PATH =
  "M512 0C204.8 0 102.4 0 51.2 51.2 0 102.4 0 204.8 0 512s0 409.6 51.2 460.8C102.4 1024 204.8 1024 512 1024s409.6 0 460.8-51.2C1024 921.6 1024 819.2 1024 512s0-409.6-51.2-460.8C921.6 0 819.2 0 512 0Z";
const MONOGRAM_PATH =
  "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z";

const monogram = `<path d="${MONOGRAM_PATH}"/><rect x="372" y="588" width="280" height="90" rx="45"/>`;

const macosAppIcon = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <path d="${SQUIRCLE_PATH}" fill="${BG}"/>
  <g transform="translate(512 512) scale(0.72) translate(-512 -512)" fill="${EMBER}">
    ${monogram}
  </g>
</svg>`;

const trayGlyph = (color) => `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <g transform="translate(512 512) scale(0.86) translate(-512 -512)" fill="${color}">
    ${monogram}
  </g>
</svg>`;

const badge = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <circle cx="8" cy="8" r="7" fill="${EMBER}" stroke="${BG}" stroke-width="1.5"/>
</svg>`;

const outputs = [
  ["build/icon.png", macosAppIcon, 1024],
  ["assets/icon.png", macosAppIcon, 256],
  ["assets/tray.png", trayGlyph(EMBER), 16],
  ["assets/tray@2x.png", trayGlyph(EMBER), 32],
  ["assets/trayTemplate.png", trayGlyph("#000000"), 16],
  ["assets/trayTemplate@2x.png", trayGlyph("#000000"), 32],
  ["assets/badge.png", badge, 16],
  ["assets/badge@2x.png", badge, 32],
];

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
