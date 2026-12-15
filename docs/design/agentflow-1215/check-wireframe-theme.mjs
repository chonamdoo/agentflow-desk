import assert from "node:assert/strict"
import { createRequire } from "node:module"

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url))
const { chromium } = require("@playwright/test")
const browser = await chromium.launch({ headless: true })
const samples = [
  ["final", "Web", "base-home", "#view", "shortcut", "img"],
  ["new", "Mac", "d-start", "body", "home", "img"],
  ["mob", "Android", "flow-home", ".phone", "outer", "img"],
  ["usage", "Web", "usage-ok", "body", "outer", ".logo"],
  ["task", "Web", "task-tasks", "body", "task", "img"],
  ["supp", "iOS", "supp-a2ui-decision", "body", "select"],
  ["states", "Web", "extra-stored-page-blocks", "body", "select"],
  ["approve", "Android", "approve-normal", "body", "menu"]
]
try {
  const page = await browser.newPage({ offline: true, viewport: {width: 1440, height: 900} })
  page.setDefaultTimeout(3500)
  const errors = []
  page.on("pageerror", error => errors.push(error.message))
  for (const [kind, device, id, surface, control, logo] of samples) {
    const url = new URL("wireframes.html", import.meta.url)
    url.searchParams.set("device", device)
    url.hash = id
    await page.goto(url.href)
    const current = await page.evaluate(() => item.views[dev.value][0])
    assert.equal(current === "base" ? "final" : current, kind)
    const frame = page.frameLocator("#stage iframe")
    for (const [step, mode] of ["dark", "light", "dark"].entries()) {
      const label = [device, id, mode].join(" ")
      const palette = await page.evaluate(([d, t]) => window.afDesignTokens[d][t], [device, mode])
      const rgb = hex => "rgb(" + hex.slice(1).match(/../g).map(n => parseInt(n, 16)).join(", ") + ")"
      await page.waitForFunction(t => document.querySelector("#theme").value === t, mode, { timeout: 3000 })
      const actual = await frame.locator(surface).first().evaluate(node => {
        const s = getComputedStyle(node)
        return [s.backgroundColor, s.color, s.getPropertyValue("--af-ring").trim(), s.getPropertyValue("--primary").trim()]
      })
      assert.deepEqual(actual, [rgb(palette.bg), rgb(palette.fg), palette.ring, palette.action], label)
      for (const mark of [page.locator(".mark"), ...(logo ? [frame.locator(logo === "img" ? "img[data-af-logo]" : logo).first()] : [])]) {
        const colors = await mark.evaluate(async element => {
          const src = element.tagName === "IMG" ? element.src : getComputedStyle(element).backgroundImage
          const data = src.match(/data:image\/svg\+xml;base64,([A-Za-z0-9+/=]+)/)?.[1]
          if (!data) return []
          if (element.tagName === "IMG") await element.decode()
          return atob(data).match(/#[0-9a-f]{6}/gi).map(color => color.toLowerCase())
        })
        assert.deepEqual(colors, [palette.tile_bg, palette.tile_fg, palette.tile_fg].map(c => c.toLowerCase()), label)
      }
      if (step === 2) break
      const next = mode === "dark" ? "light" : "dark"
      if (control === "shortcut") await frame.locator("#view button:visible").first().press("Control+Shift+t")
      if (control === "home") await frame.locator("[data-k=theme]").first().click()
      if (control === "menu") {
        await frame.locator("[data-act=more]").first().click()
        await frame.locator("[data-act=theme]").click()
      }
      if (control === "task") await frame.locator("#theme").click()
      if (control === "select") await frame.locator("#selTheme").evaluate((e, value) => {
        e.value = value
        e.dispatchEvent(new Event("change", { bubbles: true }))
      }, next)
      if (control === "outer") await page.locator("#theme").selectOption(next)
    }
    console.log(kind, device, id, "OK")
  }
  assert.deepEqual(errors, [])
} finally {
  await browser.close()
}
