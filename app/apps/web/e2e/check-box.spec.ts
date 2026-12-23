import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("a check box has the shared size and colours in both themes", async ({ page }) => {
  const server = await startE2eServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    for (const theme of ["light", "dark"] as const) {
      const saved = await page.request.patch(`${server.url}/api/settings`, {
        headers,
        data: { appearance: { language: "en", theme } },
      });
      expect(saved.ok(), await saved.text()).toBe(true);
      await page.goto(server.launchUrl);
      await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
      await page.getByRole("button", { name: "Add project" }).first().click();
      const box = page.getByRole("dialog").getByRole("checkbox", { name: "hidden" });
      const look = () =>
        box.evaluate((element: HTMLInputElement) => {
          const probe = document.createElement("i");
          probe.style.cssText = "background:var(--action);color:var(--action-ink)";
          element.after(probe);
          const wanted = getComputedStyle(probe);
          const action = [wanted.backgroundColor, wanted.color];
          probe.remove();
          const own = getComputedStyle(element);
          const mark = getComputedStyle(element, "::after");
          return {
            size: [element.offsetWidth, element.offsetHeight],
            radius: Number.parseFloat(own.borderRadius),
            action,
            fill: own.backgroundColor,
            mark: mark.content === "none" ? null : mark.borderRightColor,
          };
        });
      await expect(box).not.toBeChecked();
      const off = await look();
      expect(off.size).toEqual([20, 20]);
      expect(off.radius).toBeLessThanOrEqual(6);
      expect(off.mark).toBeNull();
      expect(off.fill).not.toBe(off.action[0]);
      await box.press("Space");
      await expect(box).toBeChecked();
      const on = await look();
      expect([on.fill, on.mark]).toEqual(on.action);
      expect(on.size).toEqual([20, 20]);
    }
  } finally {
    await server.stop();
  }
});

test("check boxes and radio marks keep their shape and mark in high contrast", async ({ page }) => {
  const server = await startE2eServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "en" } },
    });
    await page.goto(server.launchUrl);
    await page.emulateMedia({ forcedColors: "active" });
    await page.getByRole("button", { name: "Add project" }).first().click();
    const box = page.getByRole("dialog").getByRole("checkbox", { name: "hidden" });
    await box.press("Space");
    await expect(box).toBeChecked();
    const looks = await box.evaluate((element) => {
      const probe = document.createElement("i");
      probe.style.cssText = "forced-color-adjust:none;background:Highlight;color:HighlightText";
      const radio = document.createElement("span");
      radio.className = "check-mark";
      radio.dataset.kind = "radio";
      const picked = radio.cloneNode() as HTMLElement;
      picked.dataset.checked = "true";
      element.after(probe, radio, picked);
      const look = (node: Element) => {
        const own = getComputedStyle(node);
        const mark = getComputedStyle(node, "::after");
        return {
          size: [own.width, own.height],
          radius: own.borderRadius,
          fill: own.backgroundColor,
          mark: mark.content === "none" ? null : [mark.borderRightColor, mark.backgroundColor],
        };
      };
      const wanted = getComputedStyle(probe);
      const result = {
        fill: wanted.backgroundColor,
        ink: wanted.color,
        box: look(element),
        radio: look(radio),
        picked: look(picked),
      };
      for (const node of [probe, radio, picked]) node.remove();
      return result;
    });
    for (const one of [looks.box, looks.radio, looks.picked]) {
      expect(one.size).toEqual(["20px", "20px"]);
    }
    expect(looks.box.fill).toBe(looks.fill);
    expect(looks.box.mark?.[0]).toBe(looks.ink);
    expect(looks.radio.radius).toBe("50%");
    expect(looks.radio.mark).toBeNull();
    expect(looks.picked.radius).toBe("50%");
    expect(looks.picked.fill).toBe(looks.fill);
    expect(looks.picked.mark?.[1]).toBe(looks.ink);
  } finally {
    await server.stop();
  }
});
