import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
let count = 0;
let arrowCount = 0;
try {
  for (const device of ["Android", "iOS", "Web", "Mac"]) {
    const mobile = ["Android", "iOS"].includes(device);
    const viewport = mobile ? { width: 360, height: 740 } : { width: 1440, height: 900 };
    const page = await browser.newPage({ viewport, offline: true });
    page.on("pageerror", error => errors.push(error.message));
    for (const theme of ["dark", "light"]) {
      for (const flow of ["notice", "updates", "release", "install", "current", "updateerror"]) {
        const name = mobile ? "Mobile" : "AgentFlow";
        const url = new URL("../../../design/ui/agentflow/" + name + ".html", import.meta.url);
        url.search = new URLSearchParams({ p: device === "Web" ? "웹" : device, theme, flow });
        await page.goto(url.href);
        const key = [device, theme, flow].join(" ");
        const info = await page.locator(mobile ? ".phone" : "#view").first().evaluate((root, theme) => {
          const style = getComputedStyle(root);
          const tokens = window.afDesignTokens[document.querySelector("[data-preview]").dataset.preview === "mobile" ? "Android" : "Web"][theme];
          const rgb = hex => "rgb(" + hex.slice(1).match(/../g).map(n => parseInt(n, 16)).join(", ") + ")";
          const visible = [...root.querySelectorAll("button,a,input,textarea,summary")].filter(node => node.getClientRects().length);
          const primary = visible.filter(node => node.classList.contains("release-btn") && getComputedStyle(node).backgroundColor === rgb(tokens.action));
          const retired = visible.filter(node => [getComputedStyle(node).backgroundColor, getComputedStyle(node).color].includes(rgb(window.afDesignTokens.Android[theme].merged)));
          return {
            visible: visible.length,
            token: ["action", "ring", "tile_fg", "bg"].every(k => style.getPropertyValue("--af-" + k).trim() === tokens[k]),
            logo: style.getPropertyValue("--af-logo").includes("data:image/svg+xml"),
            retired: retired.length,
            primary: primary.length,
            ink: primary.every(node => getComputedStyle(node).color === rgb(tokens.action_ink)),
            overflow: document.documentElement.scrollWidth - innerWidth
          };
        }, theme);
        assert(info.visible && info.token && info.logo && !info.retired && info.ink && info.overflow <= 0, key + JSON.stringify(info));
        if (flow === "updates") assert(info.primary > 0, key + JSON.stringify(info));
        for (const summary of await page.locator(".release-card summary:visible").all()) {
          const inset = await summary.evaluate(el => {
            const arrow = el.querySelector("svg");
            return el.getBoundingClientRect().right - arrow.getBoundingClientRect().right;
          });
          assert.equal(inset, 12, key);
          arrowCount++;
        }
        count++;
      }
    }
    await page.close();
  }
  assert(arrowCount >= 8);
  assert.deepEqual(errors, []);
  console.log(arrowCount + " release arrows passed");
  console.log(count + " preview color checks passed");
} finally {
  await browser.close();
}
