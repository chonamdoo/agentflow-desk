import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const TINY_PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
  "base64",
);

async function assertUnlocked(page: Page) {
  const status = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(status).toBe(200);
}

test("FileViewer + MediaLightbox E2E: HTML sandbox, Markdown policy, CSV, executable gate, gallery & lightbox navigation", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  const plainDir = mkdtempSync(join(tmpdir(), "af-file-viewer-e2e-"));

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    expect(
      (
        await fetch(`${server.url}/api/setup/complete`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({}),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

    writeFileSync(
      join(plainDir, "report.html"),
      "<!doctype html><html><body><h1>E2E Report</h1><script>window.__xss=1</script></body></html>",
      "utf8",
    );
    writeFileSync(
      join(plainDir, "note.md"),
      "# Safe Note\n\n![remote](https://example.invalid/pic.png)\n\n<script>alert(1)</script>\n",
      "utf8",
    );
    writeFileSync(
      join(plainDir, "sheet.tsv"),
      "colA\tcolB\nalpha\t=1+1\n",
      "utf8",
    );
    const execPath = join(plainDir, "run.sh");
    writeFileSync(execPath, "#!/bin/sh\necho safe-read-only\n", "utf8");
    chmodSync(execPath, 0o755);
    writeFileSync(join(plainDir, "a-first.png"), TINY_PNG);
    writeFileSync(join(plainDir, "b-second.png"), TINY_PNG);

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: plainDir } }),
    });
    expect(projRes.status).toBeLessThan(300);
    const projJson = (await projRes.json()) as { project?: { id: string }; id?: string };
    const projectId = projJson.project?.id ?? projJson.id ?? "";
    expect(projectId).not.toBe("");

    const sessRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId,
        role: "agent",
        provider: "claude",
        purpose: "FileViewer E2E",
        title: "FileViewer E2E",
        workKey: `task:file-viewer-e2e-${Date.now()}`,
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as { session?: { id: string }; sessionId?: string };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);

    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await filesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const tree = page.getByTestId("files-tree");
    await expect(tree).toBeVisible({ timeout: 15_000 });

    await tree.getByRole("button", { name: "report.html" }).click();
    const iframe = page.getByTestId("file-viewer-html-iframe");
    await expect(iframe).toBeVisible({ timeout: 10_000 });
    expect(await iframe.getAttribute("sandbox")).toBe("");
    const srcDoc = (await iframe.getAttribute("srcdoc")) ?? "";
    expect(srcDoc).toContain("color-scheme:dark");
    expect(srcDoc).not.toContain("window.__xss=1");

    await tree.getByRole("button", { name: "note.md" }).click();
    await expect(page.getByTestId("files-markdown-preview")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("md-blocked-image")).toBeVisible({ timeout: 10_000 });
    expect(await page.locator('img[src="https://example.invalid/pic.png"]').count()).toBe(0);

    await tree.getByRole("button", { name: "sheet.tsv" }).click();
    await expect(page.getByTestId("file-viewer-csv")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("=1+1")).toBeVisible({ timeout: 10_000 });

    await page.getByRole("button", { name: "갤러리 보기" }).click();
    await expect(page.getByTestId("file-viewer-media-grid")).toBeVisible({ timeout: 10_000 });
    await page.getByTestId("file-viewer-media-grid").getByRole("button", { name: /a-first\.png/ }).click();
    await expect(page.getByTestId("file-viewer-open-lightbox")).toBeVisible({ timeout: 10_000 });
    await page.getByTestId("file-viewer-open-lightbox").click();

    await expect(page.getByTestId("media-lightbox")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("lightbox-title")).toContainText("(1/2)");
    await page.getByTestId("lightbox-next").click();
    await expect(page.getByTestId("lightbox-title")).toContainText("(2/2)");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("media-lightbox")).toHaveCount(0);

    await page.getByRole("button", { name: "갤러리 보기" }).click();
    await expect(page.getByTestId("file-viewer-media-grid")).toBeVisible({ timeout: 10_000 });

    await tree.getByRole("button", { name: "run.sh" }).click();
    await expect(page.getByText(/실행|Executable/i).first()).toBeVisible({ timeout: 10_000 });
    const viewContentBtn = page.getByRole("button", { name: "내용 보기" });
    if (await viewContentBtn.isVisible()) {
      await viewContentBtn.click();
    }
    await expect(page.getByTestId("file-viewer-executable-gate")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("file-viewer-source")).toHaveCount(0);
    await page.getByTestId("exec-view-source-btn").click();
    await expect(page.getByTestId("file-viewer-source")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("file-viewer-source")).toContainText("safe-read-only");

    await ctx.close();
  } finally {
    await server.stop();
    rmSync(plainDir, { recursive: true, force: true });
  }
});
