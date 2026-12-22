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
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
      await page.getByRole("button", { name: "Add project" }).first().click();
      const box = page.getByRole("dialog").getByRole("checkbox", { name: "hidden" });
      const look = () =>
        box.evaluate((element) => {
          const probe = document.createElement("i");
          probe.style.cssText = "background:var(--action);color:var(--action-ink)";
          element.after(probe);
          const wanted = getComputedStyle(probe);
          const action = [wanted.backgroundColor, wanted.color];
          probe.remove();
          const own = getComputedStyle(element);
          const mark = getComputedStyle(element, "::after");
          const { width, height } = element.getBoundingClientRect();
          return {
            size: [width, height],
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
