import { readFileSync } from "node:fs";

const gallery = new URL("../../../design/ui/agentflow/index.html", import.meta.url);
export function readScreens(html = readFileSync(gallery, "utf8")) {
  const match = html.match(/^const cases=(.+),files=/m);
  if (!match) throw new Error("Missing screen registry");
  return JSON.parse(match[1]);
}

export async function preview(page, device, theme, id, embedded = true) {
  const url = new URL(gallery);
  url.search = new URLSearchParams({ device, theme, screen: id });
  if (embedded) url.searchParams.set("embed", "");
  url.hash = id;
  await page.goto(url.href);
  const frame = page.frameLocator("#viewport iframe").first();
  await frame.locator("body").waitFor({state:"attached"});
  await frame.locator("body").evaluate(async () => {
    await document.fonts.ready;
    await Promise.all(document.getAnimations().filter(a => a instanceof CSSTransition).map(a => a.finished.catch(() => {})));
  });
  return frame;
}
