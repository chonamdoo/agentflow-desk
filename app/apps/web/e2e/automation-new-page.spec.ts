import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const shot = async (page: Page, name: string) => {
  const dir = process.env.AF_EVIDENCE_DIR;
  if (dir) await page.screenshot({ path: join(dir, `${name}.png`) });
};

test("the new automation page speaks the screen language and fits a narrow screen at 200% text", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true, pinPath: true });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(`${server.url}/projects/${project.id}/automations/new`);
    const editor = page.getByTestId("automation-editor");
    await editor.getByTestId("advanced").locator("summary").click();
    await expect(editor.getByTestId("schedule-summary")).toHaveText("평일 09:00");
    await shot(page, "automation-new-ko-1440");

    const english = async () => {
      const text = (await editor.textContent()) ?? "";
      const names =
        /\{\{[\w.]+\}\}|\b(Markdown|AgentFlow|PM|PR|GitHub|cron|Asia\/Seoul|UTC|[A-Z][a-z]+\/[A-Z][A-Za-z_]+|Claude|Codex|Antigravity|AGY)\b/g;
      return text.replace(names, "").match(/[A-Za-z]{2,}( [A-Za-z]+)+/g) ?? [];
    };
    expect(await english()).toEqual([]);
    await editor.getByRole("button", { name: /^일이 생겼을 때/ }).click();
    await expect(editor.getByRole("combobox", { name: "이벤트" })).toHaveText(
      "PR 검사가 실패했을 때",
    );
    expect(await english()).toEqual([]);

    await page.setViewportSize({ width: 390, height: 844 });
    await page.evaluate(() => {
      document.documentElement.style.fontSize = "200%";
    });
    await editor.getByRole("button", { name: "이슈 분류" }).scrollIntoViewIfNeeded();
    await shot(page, "automation-new-ko-390-200");
    const cut = await editor.evaluate((root) =>
      [...root.querySelectorAll("input, button, textarea, [data-testid=prompt-editor]")]
        .filter((el) => {
          const box = el.getBoundingClientRect();
          return box.width > 0 && (box.right > window.innerWidth || box.left < 0);
        })
        .map((el) => el.getAttribute("aria-label") ?? el.textContent),
    );
    expect(cut).toEqual([]);

    await page.goto(`${server.url}/settings/notifications`);
    await page.evaluate(() => {
      document.documentElement.style.fontSize = "200%";
    });
    const track = page.locator("[data-slot=switch-track]").first();
    await expect(track).toBeVisible();
    const outside = await page.locator("[data-slot=switch-track]").evaluateAll(
      (tracks) =>
        tracks.filter((el) => {
          const box = el.getBoundingClientRect();
          const thumb = el.querySelector("[data-slot=switch-thumb]")?.getBoundingClientRect();
          return (
            !thumb ||
            thumb.left < box.left ||
            thumb.right > box.right ||
            thumb.top < box.top ||
            thumb.bottom > box.bottom
          );
        }).length,
    );
    expect(outside).toBe(0);
    await shot(page, "switch-ko-390-200");
  } finally {
    await server.stop();
  }
});
