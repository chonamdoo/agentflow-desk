import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const base = new URL("../../../design/ui/agentflow/assets/profiles/", import.meta.url);
const names = JSON.parse(readFileSync(new URL("names.json", base), "utf8"));
const browser = await chromium.launch();
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 940 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(5000);
  const frame = page.frameLocator("iframe").first();
  const button = (name) => frame.getByRole("button", { name, exact: true });
  const scene = async (screen, options) => {
    const url = new URL("Nara-설정-비교.html", import.meta.url);
    url.search = new URLSearchParams({ screen, layout: "b", ...options });
    await page.goto(url.href);
  };
  const seed = async (selector, index) => {
    const face = frame.locator(selector).locator("[data-avatar-seed]").first();
    await face.waitFor();
    assert.equal(await face.getAttribute("data-avatar-seed"), "preset:" + index);
  };
  for (const theme of ["light", "dark"]) {
    for (const platform of ["mac", "web"]) {
      await scene("botCharacter", { theme, platform });
      const choices = frame.getByRole("group", { name: "봇 캐릭터" });
      await choices.waitFor();
      const actual = await choices.locator("img:visible").evaluateAll(async (images) =>
        Promise.all(images.map(async (img) => {
          await img.decode();
          return [img.closest("button").getAttribute("aria-label"), img.src.split(",")[1]];
        })),
      );
      const suffix = theme === "dark" ? "-dark" : "";
      assert.equal(actual.length, names.length);
      for (const [i, name] of names.entries()) {
        const svg = readFileSync(new URL("preset-" + i + suffix + ".svg", base));
        assert.equal(actual[i][0], name);
        assert.ok(Buffer.from(actual[i][1], "base64").equals(svg), name);
      }
      await button("잎사귀").click();
      await button("검토하기").click();
      await seed(".bbProfile", 14);
      await button("봇 만들기").click();
      await seed(".sidebar .bots button.on", 14);
      await seed(".speaker", 14);
      await frame.locator(".sidebar footer").getByText("설정").click();
      await button("봇 관리").click();
      await frame.locator(".setcontent .row").filter({ hasText: "코드 리뷰" }).last().click();
      await seed(".identity", 14);
      await button("캐릭터 변경").click();
      assert.ok(await button("적용").isDisabled());
      await button("토끼").click();
      await button("취소").click();
      await seed(".identity", 14);
      await button("캐릭터 변경").click();
      await button("토끼").click();
      await button("적용").click();
      await seed(".identity", 12);
      await seed(".sidebar .bots button.on", 12);
      await seed(".speaker", 12);
      await scene("botDetail", { theme, platform });
      await seed(".identity", 8);
    }
    for (const device of ["ios", "android", "web"]) {
      await scene("botLibrary", { theme, platform: "phone", device, layout: device === "android" ? "a" : "b" });
      await seed(".botLibrary", 8);
      assert.equal(await frame.locator(".phonetabs").count(), 0);
      await frame.getByText("자료 조사", { exact: true }).click();
      await seed(".bbProfile", 7);
      await button("뒤로").click();
      await frame.getByText("보리", { exact: true }).click();
      await seed(".bbProfile", 15);
      await button("대화 열기").click();
      await seed(".speaker", 15);
    }
  }
  assert.deepEqual(errors, []);
  console.log("Bot profiles OK", names.length, "profiles, 2 themes, 5 clients");
} finally {
  await browser.close();
}
