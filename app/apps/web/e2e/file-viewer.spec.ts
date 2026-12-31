import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type BrowserContext, expect, type Locator, type Page, test } from "@playwright/test";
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
    writeFileSync(join(plainDir, "sheet.tsv"), "colA\tcolB\nalpha\t=1+1\n", "utf8");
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

    const ctx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      permissions: ["clipboard-read", "clipboard-write"],
    });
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
    await page
      .getByTestId("file-viewer-media-grid")
      .getByRole("button", { name: /a-first\.png/ })
      .click();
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

const TINY_PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

const ACCEPTANCE_CHART_JSON = JSON.stringify(
  {
    schema: "nara.report.v1",
    title: "2026 봄 동네 서점 포스터전 신청 집계",
    asOf: "2026-05-11 14:10 KST",
    kpis: [
      { label: "총 신청", value: 184, unit: "건", delta: "+42건" },
      { label: "예약 부수", value: 218, unit: "부", baseline: "목표 300부" },
    ],
    channels: [
      { name: "동네 서점 QR", applications: 78, copies: 94, sharePct: 42.4 },
      { name: "뉴스레터 링크", applications: 52, copies: 61, sharePct: 28.3 },
    ],
    posterMix: [
      { name: "A2 리소그래프", copies: 112, sharePct: 51.4 },
      { name: "A3 타이포그래피", copies: 68, sharePct: 31.2 },
    ],
  },
  null,
  2,
);

const ACCEPTANCE_NOTEBOOK_JSON = JSON.stringify(
  {
    nbformat: 4,
    nbformat_minor: 5,
    metadata: { language_info: { name: "python" } },
    cells: [
      {
        cell_type: "markdown",
        source: [
          "# 포스터 신청 집계 검증\n",
          "<script>window.__xss_nb_md=1</script>\n",
          "![remote-nb](https://example.invalid/nb-md.png)\n",
        ],
      },
      {
        cell_type: "code",
        execution_count: 1,
        source: ["print('OK: 품목 합계 218부')\n"],
        outputs: [
          {
            output_type: "stream",
            name: "stdout",
            text: ["OK: 품목 합계 218부 · 잔여 82부\n"],
          },
          {
            output_type: "display_data",
            data: {
              "text/html": ["<script>window.__xss_nb_out=1</script><p>blocked</p>"],
              "application/javascript": ["window.__xss_nb_js=1"],
              "text/plain": ["저장된 노트북 요약"],
              "image/png": TINY_PNG_B64,
              "image/svg+xml": [
                '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 24"><script>window.__xss_nb_svg=1</script><image href="https://example.invalid/nb-svg.png"/><rect width="90" height="14" fill="#4477e9"/></svg>',
              ],
            },
            metadata: {},
          },
        ],
      },
    ],
  },
  null,
  2,
);

const ACCEPTANCE_HTML = [
  "<!doctype html>",
  "<html><body>",
  "<h1>포스터 사전 신청 페이지</h1>",
  "<p>연남 생활문화센터 2층 현장 수령</p>",
  '<form action="https://example.invalid/submit"><button type="submit">사전 신청 접수</button></form>',
  "<script>window.__xss_html=1</script>",
  '<img src="https://example.invalid/html-track.png" alt="remote">',
  "</body></html>",
].join("\n");

const ACCEPTANCE_CSV = [
  "채널,신청 건수,예약 부수,비고",
  "동네 서점 QR,78,94,=SUM(C2:C3)",
  "뉴스레터 링크,52,61,정상",
].join("\n");

const ACCEPTANCE_MD = [
  "# 포스터전 요약",
  "",
  "![remote-md](https://example.invalid/md-track.png)",
  "",
  "<script>window.__xss_md=1</script>",
  "",
  "- **1위 유입**: `동네 서점 QR`",
].join("\n");

const ACCEPTANCE_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 160" onload="window.__xss_svg_on=1"><script>window.__xss_svg=1</script><image href="https://example.invalid/svg-track.png"/><rect width="240" height="160" fill="#F6F3EC"/><circle cx="120" cy="80" r="42" fill="#56DBCA"/></svg>';

const ACCEPTANCE_PLAIN_CONFIG_JSON = JSON.stringify(
  { theme: "dark", retries: 3, notifications: false },
  null,
  2,
);

const ACCEPTANCE_DAMAGED_CHART_JSON = '{"schema":"nara.report.v1","title":"broken"';

const ACCEPTANCE_DAMAGED_NOTEBOOK_JSON = '{"nbformat":4,"cells":"not-an-array"}';

const EXPECTED_RESULT_NAMES = [
  "poster-analysis.ipynb",
  "poster-apply.html",
  "poster-channel-chart.json",
  "poster-launch-brief.md",
  "poster-registrations.csv",
  "poster-shot.png",
  "poster-v2.svg",
] as const;

const EXCLUDED_RESULT_NAMES = [
  "poster-settings.json",
  "damaged-chart.json",
  "damaged-notebook.ipynb",
] as const;

async function assertNoXssGlobals(page: Page) {
  const xssGlobals = await page.evaluate(() => ({
    html: (window as unknown as Record<string, unknown>).__xss_html,
    md: (window as unknown as Record<string, unknown>).__xss_md,
    nbMd: (window as unknown as Record<string, unknown>).__xss_nb_md,
    nbOut: (window as unknown as Record<string, unknown>).__xss_nb_out,
    nbJs: (window as unknown as Record<string, unknown>).__xss_nb_js,
    nbSvg: (window as unknown as Record<string, unknown>).__xss_nb_svg,
    svg: (window as unknown as Record<string, unknown>).__xss_svg,
    svgOn: (window as unknown as Record<string, unknown>).__xss_svg_on,
  }));
  expect(Object.values(xssGlobals).every((v) => v === undefined)).toBe(true);
}

async function openResultsPanel(scope: Page | Locator): Promise<Locator> {
  const resultsTab = scope.getByRole("tab", { name: /^결과/ }).first();
  await expect(resultsTab).toBeVisible({ timeout: 10_000 });
  await resultsTab.click();
  const artifactsPanel = scope.getByTestId("artifacts-panel");
  await expect(artifactsPanel).toBeVisible({ timeout: 10_000 });
  return artifactsPanel;
}

async function verifyAllSessionResultsInPanel(artifactsPanel: Locator, ctx: BrowserContext) {
  const backBtn = artifactsPanel.getByTestId("artifacts-back-to-list");
  if (await backBtn.isVisible()) {
    await backBtn.click();
  }

  const listCards = artifactsPanel.locator('[data-part="out"] > button');
  await expect(listCards).toHaveCount(EXPECTED_RESULT_NAMES.length, { timeout: 10_000 });
  for (const name of EXPECTED_RESULT_NAMES) {
    await expect(artifactsPanel.getByText(name, { exact: true })).toBeVisible({
      timeout: 10_000,
    });
  }
  for (const excludedName of EXCLUDED_RESULT_NAMES) {
    await expect(artifactsPanel.getByText(excludedName, { exact: true })).toHaveCount(0);
  }

  await artifactsPanel.getByRole("button", { name: /poster-apply\.html/ }).click();
  await expect(artifactsPanel.getByTestId("file-viewer-html-structured")).toBeVisible({
    timeout: 10_000,
  });
  expect(await artifactsPanel.locator("iframe").count()).toBe(0);
  expect(ctx.pages()).toHaveLength(1);

  const stripButtons = artifactsPanel.locator('ul button[data-testid^="artifact-strip-"]');
  await expect(stripButtons).toHaveCount(EXPECTED_RESULT_NAMES.length, { timeout: 10_000 });
  const stripNames = (await stripButtons.allTextContents()).map((s) => s.trim()).sort();
  expect(stripNames).toEqual([...EXPECTED_RESULT_NAMES]);

  await artifactsPanel
    .getByRole("button", { name: "poster-channel-chart.json", exact: true })
    .click();
  await expect(artifactsPanel.getByTestId("file-viewer-chart")).toBeVisible({ timeout: 10_000 });
  await artifactsPanel.getByRole("button", { name: /뉴스레터 링크/ }).click();
  await expect(artifactsPanel.getByTestId("file-viewer-chart-note")).toContainText("뉴스레터 링크");

  await artifactsPanel
    .getByRole("button", { name: "poster-registrations.csv", exact: true })
    .click();
  await expect(artifactsPanel.getByTestId("file-viewer-csv")).toBeVisible({ timeout: 10_000 });
  await expect(artifactsPanel.getByText("=SUM(C2:C3)")).toBeVisible({ timeout: 10_000 });

  await artifactsPanel.getByRole("button", { name: "poster-launch-brief.md", exact: true }).click();
  await expect(artifactsPanel.getByTestId("file-viewer-markdown")).toBeVisible({
    timeout: 10_000,
  });
  await expect(artifactsPanel.getByTestId("md-blocked-image")).toBeVisible({ timeout: 10_000 });

  await artifactsPanel.getByRole("button", { name: "poster-analysis.ipynb", exact: true }).click();
  await expect(artifactsPanel.getByTestId("file-viewer-notebook")).toBeVisible({
    timeout: 10_000,
  });
  await expect(artifactsPanel.getByTestId("notebook-stripped-output-notice")).toBeVisible({
    timeout: 10_000,
  });
  await expect(artifactsPanel.getByText(/품목 합계 218부 · 잔여 82부/)).toBeVisible({
    timeout: 10_000,
  });

  await artifactsPanel.getByRole("button", { name: "poster-v2.svg", exact: true }).click();
  const artSvgImg = artifactsPanel.getByTestId("file-viewer-svg-img");
  await expect(artSvgImg).toBeVisible({ timeout: 10_000 });
  expect((await artSvgImg.getAttribute("src")) ?? "").not.toMatch(
    /script|onload|example\.invalid/i,
  );

  await artifactsPanel.getByRole("button", { name: "poster-shot.png", exact: true }).click();
  await expect(artifactsPanel.getByTestId("file-viewer-image")).toBeVisible({ timeout: 10_000 });
  await expect(artifactsPanel.getByTestId("file-viewer-mode-source")).toHaveCount(0);
  await expect(artifactsPanel.getByTestId("file-viewer-copy")).toHaveCount(0);
}

function writePreviewProviderBin(base: string): string {
  const scriptPath = join(base, "preview-acceptance-provider.mjs");
  const script = `
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const cwd = process.cwd();
writeFileSync(join(cwd, "poster-apply.html"), ${JSON.stringify(ACCEPTANCE_HTML)}, "utf8");
writeFileSync(join(cwd, "poster-channel-chart.json"), ${JSON.stringify(ACCEPTANCE_CHART_JSON)}, "utf8");
writeFileSync(join(cwd, "poster-registrations.csv"), ${JSON.stringify(ACCEPTANCE_CSV)}, "utf8");
writeFileSync(join(cwd, "poster-launch-brief.md"), ${JSON.stringify(ACCEPTANCE_MD)}, "utf8");
writeFileSync(join(cwd, "poster-analysis.ipynb"), ${JSON.stringify(ACCEPTANCE_NOTEBOOK_JSON)}, "utf8");
writeFileSync(join(cwd, "poster-v2.svg"), ${JSON.stringify(ACCEPTANCE_SVG)}, "utf8");
writeFileSync(join(cwd, "poster-shot.png"), Buffer.from(${JSON.stringify(TINY_PNG_B64)}, "base64"));
writeFileSync(join(cwd, "poster-settings.json"), ${JSON.stringify(ACCEPTANCE_PLAIN_CONFIG_JSON)}, "utf8");
writeFileSync(join(cwd, "damaged-chart.json"), ${JSON.stringify(ACCEPTANCE_DAMAGED_CHART_JSON)}, "utf8");
writeFileSync(join(cwd, "damaged-notebook.ipynb"), ${JSON.stringify(ACCEPTANCE_DAMAGED_NOTEBOOK_JSON)}, "utf8");

const args = process.argv.slice(2);
const reply = "포스터전 결과 파일 6종을 정리했습니다.";
if (args.includes("exec")) {
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-preview-thread" }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text: reply } }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
} else {
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-preview-session", result: reply }) + "\\n");
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "preview-acceptance-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

test("#4378 desktop result preview acceptance: 6 formats, project files + results tab, no scripts/remote/false-send, draft preserved, wide/narrow, light/dark", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, e2eEnv) => ({
      ...e2eEnv,
      AFDESK_TEST: "1",
      AFDESK_TEST_PROVIDER_BIN: writePreviewProviderBin(base),
    }),
  });
  const plainDir = mkdtempSync(join(tmpdir(), "af-preview-4378-e2e-"));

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
        purpose: "Desktop Preview 4378 E2E",
        title: "포스터 결과 정리",
        cwd: plainDir,
        input: { text: "포스터 결과 파일 6종 만들어 줘" },
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as { session?: { id: string }; sessionId?: string };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    await expect
      .poll(
        async () => {
          const res = await fetch(
            `${server.url}/api/artifacts?sessionId=${encodeURIComponent(sessionId)}&origin=turn`,
            { headers: authHeaders },
          );
          if (!res.ok) return [];
          const items = (await res.json()) as Array<{ name: string }>;
          return items.map((item) => item.name).sort();
        },
        { timeout: 30_000 },
      )
      .toEqual([...EXPECTED_RESULT_NAMES]);

    const ctx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      permissions: ["clipboard-read", "clipboard-write"],
    });
    const page = await ctx.newPage();

    const serverOrigin = new URL(server.url).origin;
    const externalRequests: string[] = [];
    let messagePostCount = 0;
    const messagesPath = `/api/sessions/${encodeURIComponent(sessionId)}/messages`;
    page.on("request", (req) => {
      const url = req.url();
      if (/^https?:/i.test(url) && !url.startsWith(serverOrigin)) {
        externalRequests.push(url);
      }
      if (req.method() === "POST" && url.includes(messagesPath)) {
        messagePostCount += 1;
      }
    });

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);

    await expect(page.getByTestId("html-result-card")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("html-result-stripped-notice")).toContainText("3");

    const draftText = "포스터 인쇄 전 확인 초안";
    const composer = page.getByRole("combobox", { name: "메시지" });
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.click();
    await page.keyboard.type(draftText);
    await expect(composer).toContainText(draftText);

    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await filesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const tree = page.getByTestId("files-tree");
    await expect(tree).toBeVisible({ timeout: 15_000 });

    await tree.getByRole("button", { name: "poster-apply.html" }).click();
    const htmlIframe = page.getByTestId("file-viewer-html-iframe");
    await expect(htmlIframe).toBeVisible({ timeout: 10_000 });
    expect(await htmlIframe.getAttribute("sandbox")).toBe("");
    expect(await htmlIframe.getAttribute("referrerpolicy")).toBe("no-referrer");
    const darkSrcDoc = (await htmlIframe.getAttribute("srcdoc")) ?? "";
    expect(darkSrcDoc).toContain("color-scheme:dark");
    expect(darkSrcDoc).not.toContain("window.__xss_html");

    await page.getByTestId("file-viewer-mode-source").click();
    await expect(page.getByTestId("file-viewer-source")).toBeVisible({ timeout: 10_000 });
    const findInput = page.getByTestId("file-viewer-find-input");
    await findInput.fill("사전 신청");
    await expect(page.getByTestId("file-viewer-find-count")).toContainText("1 / 2");
    await findInput.press("Enter");
    await expect(page.getByTestId("file-viewer-find-count")).toContainText("2 / 2");
    await page.getByTestId("file-viewer-mode-preview").click();
    await expect(htmlIframe).toBeVisible({ timeout: 10_000 });

    const expandBtn = page.getByTestId("file-viewer-expand");
    await page.getByTestId("file-viewer-copy").click();
    await expect(page.getByTestId("file-viewer-copy")).toContainText("복사됨");
    await expandBtn.click();
    const expandDialog = page.getByTestId("file-viewer-expand-dialog");
    await expect(expandDialog).toBeVisible({ timeout: 10_000 });
    await expandDialog.getByTestId("file-viewer-restore").click();
    await expect(expandDialog).toHaveCount(0);

    await tree.getByRole("button", { name: "poster-channel-chart.json" }).click();
    await expect(page.getByTestId("file-viewer-chart")).toBeVisible({ timeout: 10_000 });
    await page.getByRole("button", { name: /뉴스레터 링크/ }).click();
    await expect(page.getByTestId("file-viewer-chart-note")).toContainText("뉴스레터 링크");

    await tree.getByRole("button", { name: "poster-registrations.csv" }).click();
    await expect(page.getByTestId("file-viewer-csv")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("=SUM(C2:C3)")).toBeVisible({ timeout: 10_000 });

    await tree.getByRole("button", { name: "poster-launch-brief.md" }).click();
    await expect(page.getByTestId("files-markdown-preview")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("md-blocked-image")).toBeVisible({ timeout: 10_000 });
    expect(await page.locator('img[src="https://example.invalid/md-track.png"]').count()).toBe(0);

    await tree.getByRole("button", { name: "poster-analysis.ipynb" }).click();
    await expect(page.getByTestId("file-viewer-notebook")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("notebook-stripped-output-notice")).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.getByText(/품목 합계 218부 · 잔여 82부/)).toBeVisible({ timeout: 10_000 });

    await tree.getByRole("button", { name: "poster-v2.svg" }).click();
    const svgImg = page.getByTestId("file-viewer-svg-img");
    await expect(svgImg).toBeVisible({ timeout: 10_000 });
    const svgSrc = (await svgImg.getAttribute("src")) ?? "";
    expect(svgSrc.startsWith("data:image/svg+xml")).toBe(true);
    expect(svgSrc).not.toMatch(/script|onload|example\.invalid/i);
    await page.getByTestId("file-viewer-svg-zoom-in").click();
    await expect(page.getByTestId("file-viewer-svg-zoom-reset")).toContainText("125%");

    await tree.getByRole("button", { name: "poster-shot.png" }).click();
    await expect(page.getByTestId("file-viewer-image")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("file-viewer-mode-source")).toHaveCount(0);
    await expect(page.getByTestId("file-viewer-copy")).toHaveCount(0);
    await expect(page.getByTestId("file-viewer-expand")).toHaveCount(0);
    await page.getByTestId("file-viewer-open-lightbox").click();
    await expect(page.getByTestId("media-lightbox")).toBeVisible({ timeout: 10_000 });
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("media-lightbox")).toHaveCount(0);

    const artifactsPanel = await openResultsPanel(page);
    await verifyAllSessionResultsInPanel(artifactsPanel, ctx);

    const wideOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(wideOverflow).toBeLessThanOrEqual(1);
    await expect(composer).toContainText(draftText);

    await page.setViewportSize({ width: 640, height: 720 });
    await expect(composer).toBeVisible({ timeout: 10_000 });
    await expect(composer).toContainText(draftText);

    const togglePanelBtn = page.getByRole("button", { name: "오른쪽 패널 토글" }).first();
    await expect(togglePanelBtn).toBeVisible({ timeout: 10_000 });
    await togglePanelBtn.click();

    const rightSheet = page.getByTestId("right-sheet");
    await expect(rightSheet).toBeVisible({ timeout: 10_000 });
    const sheetBox = await rightSheet.boundingBox();
    expect(sheetBox?.width ?? 0).toBeGreaterThanOrEqual(638);
    const narrowDarkArtifactsPanel = await openResultsPanel(rightSheet);
    await verifyAllSessionResultsInPanel(narrowDarkArtifactsPanel, ctx);
    const backBtn = page.getByTestId("nara-dock-back");
    await expect(backBtn).toBeVisible({ timeout: 10_000 });
    await backBtn.click();
    await expect(rightSheet).toHaveCount(0);
    await expect(composer).toContainText(draftText);
    await assertNoXssGlobals(page);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({ appearance: { theme: "light", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.reload({ waitUntil: "domcontentloaded" });
    await assertUnlocked(page);

    const lightFilesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await lightFilesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(lightFilesTab).toBeVisible({ timeout: 15_000 });
    await lightFilesTab.click();
    await page.getByTestId("files-tree").getByRole("button", { name: "poster-apply.html" }).click();
    const lightIframe = page.getByTestId("file-viewer-html-iframe");
    await expect(lightIframe).toBeVisible({ timeout: 10_000 });
    expect((await lightIframe.getAttribute("srcdoc")) ?? "").toContain("color-scheme:light");

    const lightArtifactsPanel = await openResultsPanel(page);
    await verifyAllSessionResultsInPanel(lightArtifactsPanel, ctx);
    const lightWideOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(lightWideOverflow).toBeLessThanOrEqual(1);

    await page.setViewportSize({ width: 640, height: 720 });
    const lightTogglePanelBtn = page.getByRole("button", { name: "오른쪽 패널 토글" }).first();
    await expect(lightTogglePanelBtn).toBeVisible({ timeout: 10_000 });
    await lightTogglePanelBtn.click();

    const lightRightSheet = page.getByTestId("right-sheet");
    await expect(lightRightSheet).toBeVisible({ timeout: 10_000 });
    const lightSheetBox = await lightRightSheet.boundingBox();
    expect(lightSheetBox?.width ?? 0).toBeGreaterThanOrEqual(638);
    const narrowLightArtifactsPanel = await openResultsPanel(lightRightSheet);
    await verifyAllSessionResultsInPanel(narrowLightArtifactsPanel, ctx);
    const lightBackBtn = page.getByTestId("nara-dock-back");
    await expect(lightBackBtn).toBeVisible({ timeout: 10_000 });
    await lightBackBtn.click();
    await expect(lightRightSheet).toHaveCount(0);

    await assertNoXssGlobals(page);
    expect(externalRequests).toEqual([]);
    expect(messagePostCount).toBe(0);

    await ctx.close();
  } finally {
    await server.stop();
    rmSync(plainDir, { recursive: true, force: true });
  }
});
