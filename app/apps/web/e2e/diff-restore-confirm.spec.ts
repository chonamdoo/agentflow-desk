import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("Restore file asks first, keeps the file on No and restores only that file on Yes", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ legacyFixture: true });
  try {
    const call = async <T>(method: "GET" | "POST" | "PATCH", path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path} ${response.status()}`).toBe(true);
      return (await response.json()) as T;
    };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await call<{ project: { id: string } }>("POST", "/projects", {
      name: "Restore confirm",
      path: server.repo,
      defaultBranch: "main",
    });
    const { sessionId } = await call<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "fake",
      purpose: "Restore confirm",
      workKey: "e2e:restore-confirm",
      input: { text: "Say hello" },
    });
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByText("Echo: Say hello")).toBeVisible({ timeout: 30_000 });

    const { sessions } = await call<{ sessions: { id: string; cwd: string }[] }>(
      "GET",
      "/snapshot",
    );
    const cwd = sessions.find((session) => session.id === sessionId)?.cwd ?? "";
    expect(cwd).not.toBe("");
    const readme = join(cwd, "README.md");
    const notes = join(cwd, "notes.txt");
    const original = readFileSync(readme, "utf8");
    appendFileSync(readme, "\nApplications close on the 20th.\n");
    writeFileSync(notes, "Call the venue.\n");
    const changed = readFileSync(readme, "utf8");

    const restores: unknown[] = [];
    page.on("request", (request) => {
      if (request.url().endsWith(`/api/sessions/${sessionId}/restore`)) {
        restores.push(request.postDataJSON());
      }
    });

    await page.keyboard.press("Alt+1");
    const changes = page.getByTestId("diff-panel");
    const restore = changes.getByRole("button", { name: "Restore README.md" });
    await expect(async () => {
      await changes.getByRole("button", { name: "Refresh diff" }).click();
      await expect(restore).toBeAttached({ timeout: 2_000 });
    }).toPass({ timeout: 30_000 });

    const dialog = page.getByRole("alertdialog", { name: "파일을 되돌릴까요?" });
    await restore.focus();
    await restore.press("Enter");
    await expect(dialog).toContainText("README.md");
    await dialog.getByRole("button", { name: "취소" }).click();
    await expect(dialog).toBeHidden();
    await expect(restore).toBeFocused();
    expect(restores).toEqual([]);
    expect(readFileSync(readme, "utf8")).toBe(changed);

    await restore.press("Enter");
    await dialog.getByRole("button", { name: "되돌리기" }).click();
    await expect.poll(() => readFileSync(readme, "utf8")).toBe(original);
    expect(restores).toEqual([{ index: 0, paths: ["README.md"] }]);
    expect(existsSync(notes)).toBe(true);
  } finally {
    await server.stop();
  }
});
