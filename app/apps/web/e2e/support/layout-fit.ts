import { expect, type Locator, type Page } from "@playwright/test";

const SIZES = [
  { width: 1280, height: 800 },
  { width: 320, height: 640 },
] as const;

async function applyTheme(page: Page, theme: "light" | "dark") {
  await page.evaluate((next) => {
    window.localStorage.setItem(
      "codeden.theme",
      JSON.stringify({ state: { preference: next }, version: 0 }),
    );
    document.documentElement.classList.toggle("dark", next === "dark");
    document.documentElement.setAttribute("data-theme", next);
    document.documentElement.style.colorScheme = next;
  }, theme);
}

export async function expectFitsEverywhere(
  page: Page,
  name: string,
  target: () => Promise<Locator>,
) {
  for (const size of SIZES) {
    for (const theme of ["light", "dark"] as const) {
      await page.setViewportSize(size);
      await applyTheme(page, theme);
      const region = await target();
      await expect(region).toBeVisible();
      await expect
        .poll(() =>
          region.evaluate((root) => {
            const elements = [root, ...root.querySelectorAll<HTMLElement>("li, p, span, button")];
            const outside = elements
              .filter((el) => {
                const rect = el.getBoundingClientRect();
                return rect.width > 0 && (rect.left < -0.5 || rect.right > window.innerWidth + 0.5);
              })
              .map(
                (el) =>
                  `${el.tagName}.${el.className} ${Math.round(el.getBoundingClientRect().left)}..${Math.round(el.getBoundingClientRect().right)} ${el.textContent?.slice(0, 30)}`,
              );
            const clipped = elements.filter((el) => {
              const style = getComputedStyle(el);
              return (
                !el.closest(".sr-only") &&
                style.textOverflow !== "ellipsis" &&
                style.webkitLineClamp === "none" &&
                style.overflowX === "hidden" &&
                el.scrollWidth > el.clientWidth + 1
              );
            }).length;
            const page = document.documentElement.scrollWidth - window.innerWidth;
            return { page: Math.max(0, page), outside, clipped };
          }),
        )
        .toEqual({ page: 0, outside: [], clipped: 0 });
      const shots = process.env.AF_FIT_SHOT_DIR;
      if (shots)
        await page.screenshot({
          path: `${shots}/${name}-${size.width}-${theme}.png`,
          animations: "disabled",
        });
    }
  }
  await page.setViewportSize(SIZES[0]);
  await applyTheme(page, "light");
}
