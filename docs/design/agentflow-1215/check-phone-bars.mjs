import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const screens = ["d-start", "d-plan", "d-draft", "g-moved", "g-phone", "base-inbox1", "base-prefs", "base-menu", "approve-normal"];
const jobs = ["iOS", "Android"].flatMap(device => screens.flatMap(id => ["light", "dark"].map(mode => [device, id, mode])));
const total = jobs.length;
const wrong = [];

async function rows(page) {
  const frame = page.frameLocator("#viewport iframe").first();
  const box = await frame.locator("#product").boundingBox();
  const points = [box.y - 5, box.y + 2, box.y + box.height - 3, box.y + box.height + 4].map((y, i) => [box.x + (i === 3 ? box.width * 0.2 : 7), y].map(Math.round));
  const shot = (await page.screenshot()).toString("base64");
  return page.evaluate(async ([data, spots]) => {
    const image = new Image();
    image.src = "data:image/png;base64," + data;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const paint = canvas.getContext("2d");
    paint.drawImage(image, 0, 0);
    return spots.map(([x, y]) => [...paint.getImageData(x, y, 1, 1).data].slice(0, 3));
  }, [shot, points]);
}

const same = (a, b) => a.every((value, i) => Math.abs(value - b[i]) < 2);
const joined = ([bar, top, bottom, end]) => same(bar, top) && same(bottom, end);

try {
  await Promise.all([0, 1, 2].map(async () => {
    const page = await browser.newPage({ offline: true, viewport: { width: 1100, height: 1100 }, reducedMotion: "reduce" });
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const [device, id, mode] = job;
      await preview(page, device, mode, id, false);
      let colors;
      const until = Date.now() + 8000;
      do colors = await rows(page); while (!joined(colors) && Date.now() < until);
      if (!joined(colors)) wrong.push([device, id, mode, colors.join(" | ")].join(" "));
    }
    await page.close();
  }));
  assert.deepEqual(wrong, []);
  console.log(total, "phone bars match the page in light and dark");
} finally {
  await browser.close();
}
