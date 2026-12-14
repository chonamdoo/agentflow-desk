import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

for (const language of ["en", "ko"]) {
  for (const theme of ["dark", "light"]) {
    test(`project mode: ${language} ${theme} confirms each persisted switch once`, async ({
      page,
    }, info) => {
      const server = await startE2eServer({ useAfStub: true });
      try {
        const ko = language === "ko";
        const headers = { authorization: `Bearer ${server.token}` };
        const api = async (method: string, path: string, data?: unknown) => {
          const res = await page.request.fetch(`${server.url}/api${path}`, {
            method,
            headers,
            data,
          });
          expect(res.ok(), `${method} ${path}: ${res.status()}`).toBe(true);
          return res.json();
        };
        await page.setViewportSize({ width: 1280, height: 800 });
        await page.addInitScript((preference) => {
          localStorage.setItem(
            "codeden.theme",
            JSON.stringify({ state: { preference }, version: 0 }),
          );
        }, theme);
        await page.goto(server.launchUrl);
        await api("POST", "/setup/complete", {});
        await api("PATCH", "/settings", { appearance: { language } });
        const { project } = await api("POST", "/projects", { path: server.repo });
        expect(project.autonomyMode).toBe("assisted");
        const path = `/projects/${project.id}`;
        const writes: string[] = [];
        page.on("request", (request) => {
          if (request.method() === "PUT" && request.url().endsWith("/autonomy")) {
            writes.push(request.postDataJSON().mode);
          }
        });
        await page.goto(server.url + path);
        await expect
          .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
          .toBe(theme === "dark");
        const toggle = page.getByTestId("autonomy-mode-button");
        await toggle.click();
        const dialog = page.getByRole("dialog");
        const factory = dialog.getByRole("button", {
          name: ko ? /^소프트웨어 팩토리/ : /^Software factory/,
        });
        await expect(factory).toContainText(ko ? "실험 기능" : "experimental");
        await factory.click();
        await expect(
          dialog.getByTestId("mode-requirements").locator("li[data-ok=false]"),
        ).toHaveCount(3);
        await expect(
          dialog.getByRole("button", {
            name: ko ? "소프트웨어 팩토리 모드로 변경" : "Switch to Software factory",
            exact: true,
          }),
        ).toBeDisabled();
        await page.screenshot({ path: info.outputPath("disabled.png") });
        expect(writes).toEqual([]);

        const expected: string[] = [];
        for (const [mode, label] of [
          ["manual", ko ? "수동" : "Manual"],
          ["assisted", ko ? "작업 보조" : "Assisted"],
        ] as const) {
          if (mode === "assisted") await toggle.click();
          await dialog.getByRole("button", { name: new RegExp(`^${label}`) }).click();
          const response = page.waitForResponse(
            (res) =>
              res.request().method() === "PUT" && res.url() === `${server.url}/api${path}/autonomy`,
          );
          await dialog
            .getByRole("button", {
              name: ko ? `${label} 모드로 변경` : `Switch to ${label}`,
              exact: true,
            })
            .click();
          const res = await response;
          expect(res.status()).toBe(200);
          expect(await res.json()).toMatchObject({
            projectId: project.id,
            mode,
            autonomyMode: mode,
            ok: true,
          });
          const snapshot = await api("GET", "/snapshot");
          expect(snapshot.projects).toContainEqual(
            expect.objectContaining({ id: project.id, autonomyMode: mode }),
          );
          expected.push(mode);
          const notice = ko
            ? `${project.name}의 자율 실행 모드를 ${label}(으)로 변경했어요.`
            : `${project.name} is now in ${label} mode`;
          await expect(
            page.locator("[data-sonner-toast]").filter({ hasText: notice }),
          ).toBeVisible();
          await expect(dialog).toBeHidden();
          await expect(toggle).toHaveText(label);
          await page.screenshot({ path: info.outputPath(`${mode}.png`) });
          expect(writes).toEqual(expected);
        }
      } finally {
        await server.stop();
      }
    });
  }
}
