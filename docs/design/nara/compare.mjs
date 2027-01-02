import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { parseArgs } from "node:util";

const usage =
  "node docs/design/nara/compare.mjs --screen action949 --platform web --size 1440x900 --theme light --actual 실제화면.png --out 비교.png";
const { values } = parseArgs({
  options: {
    screen: { type: "string" },
    platform: { type: "string", default: "web" },
    size: { type: "string", default: "1440x900" },
    theme: { type: "string", default: "light" },
    layout: { type: "string", default: "b" },
    actual: { type: "string" },
    out: { type: "string" },
  },
});
const fail = (message) => {
  console.error(`${message}\n${usage}`);
  process.exit(2);
};
if (!values.screen || !values.out) fail("--screen과 --out이 필요합니다.");
if (!/^\d+x\d+$/.test(values.size)) fail("--size는 1440x900 형식입니다.");
if (values.actual && !existsSync(values.actual)) fail(`실제 화면 파일이 없습니다: ${values.actual}`);

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const [width, height] = values.size.split("x").map(Number);
const gallery = new URL("Nara-설정-비교.html", import.meta.url);
for (const key of ["screen", "platform", "layout", "size", "theme"]) {
  gallery.searchParams.set(key, values[key]);
}

const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: width + 320, height: height + 260 },
    offline: true,
    reducedMotion: "reduce",
  });
  await page.goto(gallery.href);
  const known = await page
    .locator("#screen option")
    .evaluateAll((options, id) => options.some((option) => option.value === id), values.screen);
  if (!known) fail(`${values.platform} 시안에 없는 화면입니다: ${values.screen}`);
  const frame = page.locator("iframe").first();
  await frame.waitFor();
  await frame.contentFrame().locator("button:visible").first().waitFor();
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(400);
  const box = await frame.boundingBox();
  const design = await frame.screenshot(values.actual ? {} : { path: values.out });
  if (values.actual) {
    const sheet = await browser.newPage({ viewport: { width: width * 2 + 56, height: height + 80 } });
    const url = (bytes) => `data:image/png;base64,${bytes.toString("base64")}`;
    const card = (title, bytes) =>
      `<figure><figcaption>${title}</figcaption><img width="${width}" src="${url(bytes)}"></figure>`;
    await sheet.setContent(
      `<style>body{margin:16px;background:#fff;display:flex;gap:24px;align-items:flex-start;font:600 16px system-ui}figure{margin:0}figcaption{margin-bottom:8px}img{display:block;outline:1px solid #bbb}</style>${card(`시안 ${values.screen}`, design)}${card("실제 화면", readFileSync(values.actual))}`,
    );
    await sheet.screenshot({ path: values.out, fullPage: true });
  }
  console.log(
    JSON.stringify({ screen: values.screen, size: values.size, design: box && [Math.round(box.width), Math.round(box.height)], out: values.out }),
  );
} finally {
  await browser.close();
}
