import { preview, readScreens } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const screens = readScreens();
const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const rgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
const setupStates = {
  boot: ".splash progress",
  splash: ".splash [data-step=welcome]",
  welcome: ".welcome [data-step=device]",
  device: "[data-step=connect]",
  tools: "[data-step=provider-0]",
  install: "[data-step=working]",
  login: "[data-step=auth]",
  model: "#firstAccount",
  access: "[data-step=finish]",
  delay: ".splash [role=status]",
  failure: ".splash [role=status]",
  cancel: "[role=alert]",
};

async function checkSetup(frame, step, device, mode, colors, label) {
  const host = frame.locator("#af-first-run");
  await host.waitFor({ state: "visible" });
  const state = await host.evaluate((el, selector) => {
    const target = el.shadowRoot?.querySelector(selector);
    const rect = target?.getBoundingClientRect();
    const style = getComputedStyle(el);
    return {
      visible: Boolean(rect?.width && rect.height && target.checkVisibility({checkOpacity:true, visibilityProperty:true})),
      content: Boolean(el.shadowRoot?.querySelector("h1,[role=status]")?.innerText.trim()),
      platform: window.afFirstConfig.platform,
      light: el.hasAttribute("day"),
      colors: [style.backgroundColor, style.color, style.getPropertyValue("--af-ring").trim()],
      overflow: el.scrollWidth - el.clientWidth,
      alert: Boolean(el.shadowRoot?.querySelector("[role=alert]")),
      message: el.shadowRoot?.querySelector(".splash [role=status]")?.innerText,
    };
  }, setupStates[step]);
  assert(state.visible && state.content, label);
  assert.equal(state.platform, device, label);
  assert.equal(state.light, mode === "light", label);
  assert.deepEqual(state.colors, [rgb(colors.canvas), rgb(colors.fg), colors.ring], label);
  assert.equal(state.overflow, 0, label);
  if (step === "login" || step === "cancel") assert.equal(state.alert, step === "cancel", label);
  if (step === "delay") assert.match(state.message, /오래/, label);
  if (step === "failure") assert.match(state.message, /불러오지 못/, label);
}

try {
  const sizes = { Android: [360, 740], iOS: [390, 844], Web: [1280, 800], Mac: [1440, 900] };
  const registry = await browser.newPage({ offline: true });
  registry.on("pageerror", e => errors.push(["registry", registry.url(), e.message]));
  await preview(registry, "Mac", "light", "d-start");
  const ids = await registry.locator("#links [data-go]").evaluateAll(nodes => nodes.map(el => el.dataset.go));
  await registry.close();
  const base = new Set(screens.map(s => s.id));
  const added = ids.filter(id => !base.has(id));
  const setup = added.filter(id => id.startsWith("setup-"));
  const flows = added.filter(id => !id.startsWith("setup-"));
  assert.equal(base.size, 325);
  assert.equal(new Set(ids).size, ids.length);
  assert.deepEqual(new Set(ids), new Set([...base, ...added]));
  assert.deepEqual(new Set(setup), new Set(Object.keys(setupStates).map(s => "setup-" + s)));
  assert.deepEqual(new Set(flows), new Set(["project-flow", "group-flow", "delivery"]));
  const counts = await Promise.all(Object.entries(sizes).map(async ([device, [width, height]]) => {
    const open = async () => {
      const page = await browser.newPage({ offline: true, viewport: {width, height} });
      page.setDefaultTimeout(15000);
      page.on("pageerror", e => errors.push([device, page.url(), e.message]));
      return page;
    };
    const main = await open();
    const held = await open();
    await held.addInitScript(() => {
      const start = window.setTimeout.bind(window);
      window.setTimeout = (run, wait, ...rest) => wait >= 1000 ? 0 : start(run, wait, ...rest);
    });
    const views = screens.filter(s => s.views[device]);
    assert.equal(new Set(views.map(v => v.id)).size, views.length);
    const byKind = {base: 0, setup: 0, flow: 0};
    const routes = new Map(views.map(s => [s.id, s.views[device][0]]));
    for (const id of [...added, ...routes.keys()]) {
      const step = setup.includes(id) ? id.slice(6) : null;
      const p = step === "boot" ? held : main;
      const kind = routes.get(id) ?? (step ? "new" : id);
      for (const mode of ["light", "dark"]) {
        const label = [device, id, mode].join(" ");
        const frame = await preview(p, device, mode, id).catch(error => {
          throw new Error(label, { cause: error });
        });
        if (device !== "Mac" && ["install", "login", "cancel"].includes(step)) {
          assert.equal(await p.locator("#dev").inputValue(), "Mac", label);
          continue;
        }
        const colors = await p.evaluate(([d,t]) => window.afDesignTokens[d][t], [device, mode]);
        assert.equal(await p.locator("#dev").inputValue(), device);
        assert.equal(await p.locator("#themes .on").getAttribute("data-theme"), mode);
        const surface = ["base", "final"].includes(kind) ? "#view" : kind === "mob" ? ".phone" : "body";
        const selection = await p.evaluate(() => {
          const room = document.querySelector(".screenwork:not([hidden])")?.dataset.room;
          return room ? JSON.parse(room)[1] : document.querySelector("#links [aria-current=page]")?.dataset.go;
        });
        assert.equal(selection, id, label);
        if (step) await checkSetup(frame, step, device, mode, colors, label);
        const actual = await frame.locator(surface).first().evaluate(el => {
          const style = getComputedStyle(el);
          return [style.backgroundColor, style.color, style.getPropertyValue("--af-ring").trim(),
            document.documentElement.scrollWidth - innerWidth, Boolean(document.body.innerText.trim()),
            document.body.innerText.match(/.*(?:\bundefined\b|\bNaN\b|\[object Object\]).*/)?.[0] ?? ""];
        });
        assert.deepEqual(actual.slice(0, 4), [rgb(colors.bg), rgb(colors.fg), colors.ring, 0], label);
        if (!step) assert.equal(actual[4], true, label);
        assert.equal(actual[5], "", label);
        if (id.startsWith("g-")) assert.equal(await frame.locator('.afg:is([data-page="' + id.slice(2) + '"],[data-page="panel-' + id.slice(2) + '"])').count(), 1, label + " opened another screen");
        assert.deepEqual(await frame.locator("button.af-switch:visible").evaluateAll((switches) => switches.flatMap((el) => {
          const track = el.getBoundingClientRect(), knob = el.firstElementChild.getBoundingClientRect();
          return [Math.round(track.width), Math.round(track.height), Math.round(knob.top + knob.bottom - track.top - track.bottom)];
        })).then((sizes) => sizes.filter((value, index) => value !== [44, 26, 0][index % 3])), [], label + " switch shape");
        assert.deepEqual(await frame.locator("button.afg-tog:visible").evaluateAll((switches) => switches.map((el) => {
          const box = el.getBoundingClientRect(), track = el.firstElementChild.getBoundingClientRect();
          const knob = getComputedStyle(el.firstElementChild, "::after");
          return [track.width, track.height, track.top + track.bottom - box.top - box.bottom, parseFloat(knob.width), parseFloat(knob.height)].map(Math.round).join();
        }).filter((shape) => shape !== "40,24,0,18,18")), [], label + " switch shape");
        byKind[step ? "setup" : routes.has(id) ? "base" : "flow"]++;
        assert.deepEqual(await frame.locator("body").evaluate(() => [innerWidth,innerHeight]), [width,height], label);
      }
    }
    await Promise.all([main.close(), held.close()]);
    console.log(device, byKind);
    return byKind;
  }));
  assert.deepEqual(errors, []);
  const total = key => counts.reduce((sum, part) => sum + part[key], 0);
  assert.equal(total("base"), 1994);
  assert.equal(total("setup"), 78);
  assert.equal(total("flow"), 24);
  const count = total("base") + total("setup") + total("flow");
  assert.equal(count, 2096);
  console.log(count, "light and dark gallery routes passed");
} finally {
  await browser.close();
}
