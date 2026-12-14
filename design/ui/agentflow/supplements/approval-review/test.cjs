const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const { chromium } = require(
  path.resolve(
    __dirname,
    "../../../../../app/apps/web/node_modules/@playwright/test",
  ),
);
const get = (f) => fs.readFileSync(path.join(__dirname, f), "utf8");
const save = (f, data) => fs.writeFileSync(path.join(__dirname, f), data);
const sizes = {
  android: [
    [360, 740],
    [320, 640],
    [412, 915],
    [740, 360],
  ],
  ios: [
    [390, 844],
    [375, 667],
    [430, 932],
    [844, 390],
  ],
  web: [
    [1280, 800],
    [1440, 900],
    [1024, 768],
    [768, 640],
    [390, 844],
  ],
  mac: [
    [1440, 900],
    [1280, 800],
    [1024, 640],
    [800, 600],
    [600, 520],
  ],
};
const decisions = [],
  layout = [],
  pixels = [],
  flows = [],
  errors = [];
const fixture = get("screen.html")
  .replace(
    /<link[^>]+review.css[^>]+>/,
    "<style>" + get("review.css") + "</style>",
  )
  .replace('<script src="review.js"></script>', "");
async function show(p, query) {
  await p.setContent(fixture);
  await p.addScriptTag({
    content:
      "(()=>{" +
      get("review.js").replace(
        "new URLSearchParams(location.search)",
        "new URLSearchParams(" + JSON.stringify(query) + ")",
      ) +
      "})()",
  });
  await p.locator("header button").first().waitFor();
}
async function check(p, id) {
  let res = await p.evaluate(() => {
    const boxes = [
      ...document.querySelectorAll(
        "body,.desk,#app,main,header,footer,form,.sheet,#rail,#queue,.file,.actions,.panel,.diff,.example,.bubble,.item,.by,.copy,button,.box,.problem,.stick,textarea",
      ),
    ];
    const obstacles = boxes
      .filter((x) => x.clientWidth && x.scrollWidth > x.clientWidth + 1)
      .map((x) => x.id || x.className || x.tagName);
    const r = (e) => e.getBoundingClientRect();
    const buttons = [...document.querySelectorAll("header button")].map((x) => {
      let b = r(x);
      return [
        b.x,
        b.y,
        b.width,
        b.height,
        x.contains(
          document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2),
        ),
      ];
    });
    const file = document.querySelector(".file"),
      arrow = file
        ? Math.round(r(file).right - r(file.lastElementChild).right)
        : null;
    const main = r(document.querySelector("main"));
    if (main.bottom > innerHeight + 1 || main.top < 0)
      obstacles.push("mainBounds");
    for (const x of document.querySelectorAll(
      "header button, .actions button,.file,button.item,.send,.nav button",
    )) {
      if (x.clientWidth && x.scrollHeight > x.clientHeight + 1)
        obstacles.push("clipped-" + x.dataset.act);
    }
    const low = [...document.querySelectorAll("button")]
      .filter((x) => x.clientHeight && r(x).height < 43.9)
      .map((x) => x.dataset.act);
    return {
      obstacles,
      buttons,
      arrow,
      low,
      main: main.height,
      excess: document.documentElement.scrollWidth - innerWidth,
      vertical: document.documentElement.scrollHeight - innerHeight,
    };
  });
  layout.push({ id, ...res });
  if (
    res.obstacles.length ||
    res.low.length ||
    res.excess > 0 ||
    res.vertical > 0 ||
    res.buttons.some(
      ([x, y, w, h, v]) => x < 0 || y < 0 || !v || w < 44 || h < 44,
    ) ||
    res.main < 60 ||
    (res.arrow !== null && res.arrow < 12)
  )
    errors.push({ id, ...res });
}
async function pixel(p, key) {
  const boxes = await p.locator("header button").evaluateAll((nodes) =>
    nodes.map((e) => {
      let b = e.getBoundingClientRect();
      return [
        Math.round(b.left + b.width / 2),
        Math.round(b.top + b.height / 2),
      ];
    }),
  );
  const png = await p.screenshot({
    clip: { x: 0, y: 0, width: p.viewportSize().width, height: 96 },
  });
  const values = await p.evaluate(
    async ({ boxes, src }) => {
      const img = new Image();
      img.src = "data:image/png;base64," + src;
      await img.decode();
      const c = document.createElement("canvas");
      c.width = img.width;
      c.height = img.height;
      const ctx = c.getContext("2d", { willReadFrequently: true });
      ctx.drawImage(img, 0, 0);
      function lum(x, y) {
        let rgb = Array.from(ctx.getImageData(x, y, 1, 1).data)
          .slice(0, 3)
          .map((v) => v / 255)
          .map((v) =>
            v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4,
          );
        return 0.05 + rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
      }
      return boxes.map(([x, y]) => {
        const bg = lum(x, y - 14),
          values = [];
        for (let i = -10; i <= 10; i++)
          for (let j = -10; j <= 10; j++) {
            let ratio = lum(x + i, y + j) / bg;
            values.push(Math.max(ratio, 1 / ratio));
          }
        return {
          solid: values.filter((x) => x >= 4.5).length,
          contrastAt20: +values.sort((a, b) => b - a)[19].toFixed(2),
        };
      });
    },
    { boxes, src: png.toString("base64") },
  );
  pixels.push({ key, values });
  if (values.some((v) => v.solid < 20)) errors.push({ key, values });
}
const snap = async (p, name) =>
  save(name + ".png", await p.screenshot({ animations: "disabled" }));
async function original(p, platform) {
  const mobile = ["android", "ios"].includes(platform);
  const q = mobile
    ? "?p=" +
      (platform === "android" ? "Android" : "iOS") +
      "&theme=light&flow=approval"
    : "?clean&theme=light&logo=A&n=24&to=2&s=review&scene=approval&p=" +
      (platform === "mac" ? "Mac" : "웹");
  const fixture = get("../../" + (mobile ? "Mobile" : "AgentFlow") + ".html")
    .replace(
      '<link rel="stylesheet" href="updates.css">',
      () => "<style>" + get("../../updates.css") + "</style>",
    )
    .replace(
      '<script src="updates.js"></script>',
      () => "<script>" + get("../../updates.js") + "</script>",
    )
    .replaceAll("location.search", JSON.stringify(q));
  await p.setContent(fixture);
  await p.evaluate(() => document.fonts.ready);
  await snap(p, platform + "-before");
}
async function run(p, platform) {
  const click = (k) =>
    p
      .locator('[data-act="' + k + '"]')
      .first()
      .click();
  const press = (k) =>
    p.locator('header [data-act="' + k + '"]').press("Enter");
  const open = async (q = "") => show(p, "p=" + platform + "&" + q);
  await open();
  await pixel(p, platform + "-dark");
  await press("more");
  assert(await p.isVisible(".sheet"));
  await click("theme");
  await pixel(p, platform + "-switch");
  await p.evaluate(
    () =>
      new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
  );
  await pixel(p, platform + "-light");
  await click("more");
  await p.keyboard.press("Escape");
  await press("back");
  assert(await p.isVisible("main input"));
  await p.locator("main .item").first().press("Enter");
  await click("diff");
  assert(await p.isHidden("#diff"));
  await p.keyboard.press("Enter");
  assert(await p.isVisible("#diff"));
  await click("edit");
  const val = await p.inputValue("textarea");
  assert(val.includes("문서는 그대로"));
  await click("back");
  await p.locator("main .item").nth(1).click();
  assert.equal(await p.inputValue("textarea"), "");
  await click("back");
  await p.locator("main .item").first().click();
  assert.equal(await p.inputValue("textarea"), val);
  await p.click(".send");
  await click("finish-revise");
  assert.equal(await p.textContent("#sent"), val);
  for (const k of ["reject", "accept"]) {
    await open();
    await click(k);
    await p.keyboard.press("Escape");
    assert(await p.isHidden(".overlay"));
    await click(k);
    if (k === "accept" && platform === "android") await snap(p, "confirm");
    await click("finish-" + k);
    assert(await p.isVisible(".resolved"));
    assert(await p.isHidden(".actions"));
  }
  await open("case=offline");
  assert(await p.isHidden(".actions"));
  await click("retry");
  assert(await p.isVisible(".actions"));
  await open("view=home");
  await p.fill("textarea", "새 초안");
  assert(await p.isDisabled(".send"));
  await p.locator("main .item").first().click();
  await click("reject");
  await click("finish-reject");
  await click("back");
  assert.equal(await p.inputValue("textarea"), "새 초안");
  assert(await p.isEnabled(".send"));
  await open("view=list&case=long");
  await click("moreRows");
  assert.equal(await p.locator("main .item").count(), 50);
  await p.fill("main input", "AF-1000");
  assert.equal(await p.locator("main .item").count(), 1);
  await p.locator("main .item").first().click();
  assert((await p.innerText(".by")).includes("AF-1000"));
  await click("back");
  assert.equal(await p.inputValue("main input"), "AF-1000");
  await open("case=long");
  await p.fill("textarea", "초안 내용".repeat(500));
  await check(p, platform + "-draft");
  await p.setViewportSize({ width: 320, height: 420 });
  await check(p, platform + "-keyboard");
  assert.equal(await p.inputValue("textarea"), "초안 내용".repeat(500));
  await p.fill("textarea", "");
  await click("accept");
  assert(await p.isVisible(".sheet"));
  await p.keyboard.press("Escape");
  await open("case=long&view=list");
  await p.fill("main input", "no-match");
  assert(await p.isVisible("#results .note"));
  await click("clear");
  assert.equal(await p.locator("main .item").count(), 25);
  flows.push(platform);
}
(async () => {
  const b = await chromium.launch();
  try {
    for (const [platform, dims] of Object.entries(sizes)) {
      const [width, height] = dims[0];
      const page = async () => {
        const p = await b.newPage({
          viewport: { width, height },
          offline: true,
        });
        p.setDefaultTimeout(2600);
        p.on("pageerror", (e) => errors.push({ platform, error: e.message }));
        return p;
      };
      const before = await page();
      await original(before, platform);
      await before.close();
      const p = await page();
      for (const [w, h] of dims) {
        await p.setViewportSize({ width: w, height: h });
        for (const theme of ["light", "dark"])
          for (const q of [
            "view=detail",
            "view=list",
            "view=home",
            "case=long",
            "case=offline",
            "case=missing",
            "case=view",
            "case=stale",
            "view=list&case=long",
            "wire=1",
          ]) {
            const id = [platform, w, h, theme, q].join("/");
            await show(p, "p=" + platform + "&theme=" + theme + "&" + q);
            await check(p, id);
            if (q === "view=detail") {
              await pixel(p, id);
              await p.locator("[data-act=accept]").click();
              const measurement = await p.evaluate(() => {
                const sheet = document.querySelector(".sheet"),
                  buttons = [...sheet.querySelectorAll("button")],
                  a = buttons[0].getBoundingClientRect(),
                  b = buttons[1].getBoundingClientRect();
                return {
                  gap: b.top - a.bottom,
                  widthDelta: Math.abs(a.width - b.width),
                  height: [a.height, b.height],
                  radii: buttons.map((x) => getComputedStyle(x).borderRadius),
                  overflow: sheet.scrollWidth - sheet.clientWidth,
                };
              });
              decisions.push({ id, ...measurement });
              assert.equal(measurement.gap, 12);
              assert.equal(measurement.widthDelta, 0);
              assert.deepEqual(measurement.radii, ["0px", "0px"]);
              assert(measurement.height.every((h) => h >= 52));
              assert.equal(measurement.overflow, 0);
              if (platform === "ios" && theme === "light" && w === 390)
                await snap(p, "confirm-light");
              await p.locator(".cancel").click();
              assert(await p.isHidden(".overlay"));
            }
            if (q === "view=list" || q === "view=list&case=long") {
              const search = await p.locator("main .search").boundingBox();
              assert(search.height >= 44 && search.width >= 200);
            }
            if (q.startsWith("case=") && q !== "case=long")
              assert(await p.isHidden(".actions"));
            if (w === width && theme === "light" && q === "view=detail")
              await snap(p, platform + "-after");
            if (
              platform === "android" &&
              w === width &&
              theme === "dark" &&
              ["view=home", "wire=1", "case=offline"].includes(q)
            )
              await snap(
                p,
                q.split("=")[0] === "wire" ? "wire" : q.split("=")[1],
              );
            if (
              platform === "ios" &&
              w === width &&
              theme === "dark" &&
              q === "view=detail"
            )
              await snap(p, "ios-dark");
            if (
              platform === "mac" &&
              w === 800 &&
              theme === "dark" &&
              q === "case=long"
            )
              await snap(p, "mac-long");
          }
      }
      await p.setViewportSize({ width, height });
      await run(p, platform);
      const bounds = ["web", "mac"].includes(platform)
        ? [719, 720, 721, 1079, 1080, 1081]
        : [320, 350, 351];
      for (const w of bounds) {
        await p.setViewportSize({ width: w, height: 640 });
        for (const q of [
          "view=detail",
          "view=list&case=long",
          "view=home",
          "case=long",
        ]) {
          await show(p, "p=" + platform + "&theme=light&" + q);
          await p.evaluate(() => {
            const sizing = [
              ...document.querySelectorAll("body *:not(svg):not(path)"),
            ].map((n) => [n, parseFloat(getComputedStyle(n).fontSize)]);
            for (const [n, size] of sizing)
              n.style.fontSize = size * 1.5 + "px";
          });
          await check(p, [platform, w, "150%", q].join("/"));
          if (platform === "android" && w === 320 && q === "view=detail")
            await snap(p, "zoom");
        }
      }
      await p.close();
      console.log(platform, layout.length, errors.length);
    }
  } finally {
    const summary = {
      engine: b.version(),
      layouts: layout.length,
      headerFrames: pixels.length,
      confirmations: decisions.length,
      flows,
      errors: errors.length,
    };
    save(
      "results.json",
      JSON.stringify({ summary, errors, decisions, pixels, layout }, null, 2) +
        "\n",
    );
    console.log(summary, errors.slice(0, 4));
    await b.close();
  }
  assert.equal(errors.length, 0);
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
