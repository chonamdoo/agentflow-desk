import { createHash } from "node:crypto";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

function sha256Hex(data: Buffer | string): string {
  return createHash("sha256").update(data).digest("hex");
}

function buildValidBackupManifest(studioId: string): Record<string, unknown> {
  const reportBytes = Buffer.from("# Verified Report\n", "utf8");
  const catalogObj = {
    schema: 1,
    studios: [{ id: studioId, name: "E2E Studio" }],
    sessions: [{ id: "sess-e2e-1", studioId }],
    deliverables: [
      {
        id: "deliv-e2e-1",
        studioId,
        sessionId: "sess-e2e-1",
        storageKey: "report.md",
        sha256: sha256Hex(reportBytes),
      },
    ],
    evidence: [],
  };
  const catalogBytes = Buffer.from(JSON.stringify(catalogObj), "utf8");
  const f1 = {
    relativePath: "catalog.json",
    sizeBytes: catalogBytes.byteLength,
    sha256: sha256Hex(catalogBytes),
    contentBase64: catalogBytes.toString("base64"),
  };
  const f2 = {
    relativePath: `${studioId}/artifacts/report.md`,
    sizeBytes: reportBytes.byteLength,
    sha256: sha256Hex(reportBytes),
    contentBase64: reportBytes.toString("base64"),
  };
  const canonical = {
    files: [
      { relativePath: f1.relativePath, sha256: f1.sha256, sizeBytes: f1.sizeBytes },
      { relativePath: f2.relativePath, sha256: f2.sha256, sizeBytes: f2.sizeBytes },
    ],
    kind: "agentflow.studio.backup_manifest",
    schema: 1,
    scopeStudioId: studioId,
  };
  const manifestSha256 = sha256Hex(JSON.stringify(canonical));
  return {
    schema: 1,
    kind: "agentflow.studio.backup_manifest",
    scopeStudioId: studioId,
    createdAt: new Date().toISOString(),
    fileCount: 2,
    totalBytes: catalogBytes.byteLength + reportBytes.byteLength,
    files: [f1, f2],
    manifestSha256,
  };
}

async function openAppAndNavigateToStudios(page: Page, server: E2eServer) {
  await page.goto(server.launchUrl);
  const skipBtn = page.getByRole("button", { name: "Skip setup" });
  if (await skipBtn.isVisible().catch(() => false)) {
    await skipBtn.click();
  }
  await page.evaluate(async () => {
    await fetch("/api/setup/complete", {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: "{}",
    });
  });
  await page.goto(new URL("/", server.launchUrl).href);
  await page.getByTestId("sidebar-studios").click();
  await expect(page.getByTestId("studios-page")).toBeVisible();
  await expect(page.getByTestId("studio-hub")).toBeVisible();
}

test.describe("Studio tools real server E2E", () => {
  let server: E2eServer;

  test.beforeAll(async () => {
    server = await startE2eServer({ useAfStub: true });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("imports recipe, runs bot create/run/approve, checks 409 digest conflict, and verifies valid & tampered backups", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await openAppAndNavigateToStudios(page, server);

    await page.getByRole("tab", { name: "레시피" }).click();
    await page.getByTestId("studio-import-recipe-btn").click();
    await expect(page.getByTestId("studio-recipe-import-dialog")).toBeVisible();

    const importedRecipeBundle = {
      bundle: {
        version: 1,
        exportedAt: new Date().toISOString(),
        recipe: {
          recipeId: "e2e-shorts-recipe",
          name: "E2E Shorts Pipeline",
          category: "youtube",
          description: "Deterministic E2E studio recipe",
          targetPlatforms: ["youtube_shorts"],
          locales: ["ko", "en"],
          pipelineStages: ["Scout", "Draft", "Review"],
        },
      },
    };
    await page
      .getByTestId("studio-recipe-json-input")
      .fill(JSON.stringify(importedRecipeBundle, null, 2));
    await expect(page.getByTestId("studio-recipe-preview")).toBeVisible();

    const importRespPromise = page.waitForResponse(
      (res) =>
        res.url().endsWith("/api/studios/recipes/import") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-recipe-import-submit").click();
    const importResp = await importRespPromise;
    expect(importResp.status()).toBe(201);
    await expect(page.getByTestId("studio-recipe-import-success")).toBeVisible();

    await page.keyboard.press("Escape");
    await page.reload();
    await page.getByRole("tab", { name: "레시피" }).click();
    await expect(page.getByTestId("recipe-card-e2e-shorts-recipe")).toBeVisible();

    await page.getByTestId("studio-open-command-btn").click();
    await expect(page.getByTestId("studio-command-dialog")).toBeVisible();
    await page
      .getByTestId("studio-command-input")
      .fill("/bot create e2e-shorts-recipe E2E Launch Studio");
    await page.getByTestId("studio-command-submit").click();
    await expect(page.getByTestId("studio-command-confirm-panel")).toBeVisible();

    const createRespPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/studios/bot/command") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-command-confirm-submit").click();
    const createResp = await createRespPromise;
    expect(createResp.status()).toBe(201);
    const createBody = (await createResp.json()) as { studio: { id: string } };
    const studioId = createBody.studio.id;
    expect(studioId).toBeTruthy();

    await page.getByTestId("studio-command-input").fill(`/bot run ${studioId} Launch Episode 1`);
    await page.getByTestId("studio-command-submit").click();
    const runRespPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/studios/bot/command") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-command-confirm-submit").click();
    const runResp = await runRespPromise;
    expect(runResp.status()).toBe(201);
    const runBody = (await runResp.json()) as {
      session?: { id: string; status: string };
      artifacts: Array<{ id: string; artifactId?: string; sha256: string }>;
    };
    expect(runBody.session?.status).toBe("not_executed");
    const runSessionId = runBody.session?.id ?? "";
    expect(runSessionId).toBeTruthy();
    await expect(page.getByTestId("studio-command-dialog")).toContainText(
      "세션이 아직 실행되지 않았습니다.",
    );
    await expect(page.getByTestId("studio-command-dialog")).not.toContainText(
      "세션이 시작되었습니다.",
    );
    const firstArtifact = runBody.artifacts[0];
    expect(firstArtifact).toBeTruthy();
    const artifactId = firstArtifact?.artifactId ?? firstArtifact?.id ?? "";

    await page.getByTestId("studio-command-input").fill(`/bot approve ${studioId} ${artifactId}`);
    await page.getByTestId("studio-command-sha-input").fill("0".repeat(64));
    await page.getByTestId("studio-command-submit").click();
    const conflictRespPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/studios/bot/command") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-command-confirm-submit").click();
    const conflictResp = await conflictRespPromise;
    expect(conflictResp.status()).toBe(409);
    await expect(page.getByTestId("studio-command-error")).toBeVisible();

    await page.keyboard.press("Escape");
    await page.getByRole("tab", { name: "스튜디오" }).click();
    await page.getByTestId(`studio-card-${studioId}`).getByRole("button").click();
    await expect(page.getByRole("tab", { name: "세션" })).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("studio-session-view")).toBeVisible();
    await expect(page.getByTestId("studio-session-view")).toContainText("실행되지 않음");
    await expect(page.getByTestId("context-window-pill")).toHaveCount(0);
    await expect(page.getByLabel("모델 선택")).toHaveCount(0);
    await expect(page.getByLabel("추론 강도")).toHaveCount(0);

    await page.getByRole("tab", { name: "창고" }).click();
    await expect(page.getByTestId("studio-vault-tab")).toBeVisible();
    await page.getByRole("button", { name: "확인 완료" }).first().click();
    await page.getByLabel("창고 검수자 이름").fill("owner");
    const approveRespPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/studios/bot/command") && res.request().method() === "POST",
    );
    await page.getByRole("button", { name: "사람 확인 확정" }).click();
    const approveResp = await approveRespPromise;
    expect(approveResp.status()).toBe(200);

    const manifestRespPromise = page.waitForResponse(
      (res) =>
        res.url().endsWith("/api/studios/backup/manifest") && res.request().method() === "GET",
    );
    await page.getByTestId("studio-open-backup-btn").click();
    const manifestResp = await manifestRespPromise;
    expect(manifestResp.status()).toBe(200);
    await expect(page.getByTestId("studio-backup-manifest-count")).toBeVisible();

    const validManifest = buildValidBackupManifest(studioId);
    const fileInput = page.getByTestId("studio-backup-file-input");
    await fileInput.setInputFiles({
      name: "valid-backup.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(validManifest), "utf8"),
    });
    const verifyOkPromise = page.waitForResponse(
      (res) =>
        res.url().endsWith("/api/studios/backup/verify") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-backup-verify-submit").click();
    const verifyOk = await verifyOkPromise;
    expect(verifyOk.status()).toBe(200);
    await expect(page.getByTestId("studio-backup-verify-valid")).toBeVisible();

    const tamperedManifest = {
      ...validManifest,
      manifestSha256: "f".repeat(64),
    };
    await fileInput.setInputFiles({
      name: "tampered-backup.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(tamperedManifest), "utf8"),
    });
    const verifyFailPromise = page.waitForResponse(
      (res) =>
        res.url().endsWith("/api/studios/backup/verify") && res.request().method() === "POST",
    );
    await page.getByTestId("studio-backup-verify-submit").click();
    const verifyFail = await verifyFailPromise;
    expect(verifyFail.status()).toBe(422);
    await expect(page.getByTestId("studio-backup-verify-invalid")).toBeVisible();

    const evidenceDir = process.env.AF_EVIDENCE_DIR ?? process.env.AF_CAPTURE_DIR;
    if (evidenceDir) {
      await page.keyboard.press("Escape");
      let expectedSessionCount = 1;
      for (const theme of ["light", "dark"] as const) {
        await page.setViewportSize({ width: 1280, height: 800 });
        await page.evaluate(async (nextTheme) => {
          await fetch("/api/settings", {
            method: "PATCH",
            credentials: "include",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ appearance: { theme: nextTheme, language: "ko" } }),
          });
        }, theme);
        await page.reload();
        await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
        await expect(page.getByTestId("studio-hub")).toBeVisible();
        await page.getByRole("tab", { name: "스튜디오" }).click();
        const studioCard = page.getByTestId(`studio-card-${studioId}`);
        await expect(studioCard).toBeVisible();
        await studioCard.getByRole("button").click();
        await expect(page.getByRole("tab", { name: "세션" })).toHaveAttribute(
          "aria-selected",
          "true",
        );
        await expect(page.getByTestId("studio-session-view")).toContainText("실행되지 않음");
        await expect(page.getByTestId("context-window-pill")).toHaveCount(0);
        await expect(page.getByLabel("모델 선택")).toHaveCount(0);
        await expect(page.getByLabel("추론 강도")).toHaveCount(0);
        for (const width of [320, 1440]) {
          await page.setViewportSize({ width, height: 800 });
          const overflow = await page.evaluate(
            () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
          );
          expect(overflow, `session ${theme} ${width}px overflow`).toBe(0);
          await page.screenshot({
            path: `${evidenceDir}/session-${theme}-${width}.png`,
            fullPage: false,
            animations: "disabled",
          });
        }

        await page.getByTestId("studio-open-command-btn").click();
        await expect(page.getByTestId("studio-command-dialog")).toBeVisible();
        await page.getByTestId("studio-command-input").fill(`/bot status ${studioId}`);
        await page.getByTestId("studio-command-submit").click();
        await expect(page.getByTestId("studio-command-result")).toContainText(
          `E2E Launch Studio (${studioId}) — ${expectedSessionCount}`,
        );

        await page
          .getByTestId("studio-command-input")
          .fill(`/bot run ${studioId} Capture Episode ${theme}`);
        await page.getByTestId("studio-command-submit").click();
        await expect(page.getByTestId("studio-command-confirm-panel")).toBeVisible();
        const captureRunRespPromise = page.waitForResponse(
          (res) =>
            res.url().endsWith("/api/studios/bot/command") && res.request().method() === "POST",
        );
        await page.getByTestId("studio-command-confirm-submit").click();
        const captureRunResp = await captureRunRespPromise;
        expect(captureRunResp.status()).toBe(201);
        const captureRunBody = (await captureRunResp.json()) as {
          session?: { id: string; status: string };
        };
        expect(captureRunBody.session?.status).toBe("not_executed");
        expectedSessionCount += 1;
        await expect(page.getByTestId("studio-command-dialog")).toContainText(
          "세션이 아직 실행되지 않았습니다.",
        );
        await expect(page.getByTestId("studio-command-dialog")).not.toContainText(
          "세션이 시작되었습니다.",
        );
        for (const width of [320, 1440]) {
          await page.setViewportSize({ width, height: 800 });
          const overflow = await page.evaluate(
            () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
          );
          expect(overflow, `command ${theme} ${width}px overflow`).toBe(0);
          await page.screenshot({
            path: `${evidenceDir}/command-${theme}-${width}.png`,
            fullPage: false,
            animations: "disabled",
          });
        }
        await page.keyboard.press("Escape");
      }
    }
  });

  test("resolves Nara SSOT tokens without overflow across light/dark and 320/1280px", async ({
    page,
  }) => {
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    const unexpectedHttpErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("response", (res) => {
      if (res.status() >= 400) {
        unexpectedHttpErrors.push(`${res.status()} ${new URL(res.url()).pathname}`);
      }
    });
    await openAppAndNavigateToStudios(page, server);
    const outDir = process.env.AF_CAPTURE_DIR;
    for (const theme of ["light", "dark"] as const) {
      await page.evaluate(async (nextTheme) => {
        await fetch("/api/settings", {
          method: "PATCH",
          credentials: "include",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ appearance: { theme: nextTheme, language: "ko" } }),
        });
      }, theme);
      await page.reload();
      await expect(page.getByTestId("studio-hub")).toBeVisible();
      await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
      const tokens = await page.evaluate(() => {
        const s = getComputedStyle(document.documentElement);
        return {
          hl: s.getPropertyValue("--hl").trim(),
          hl2: s.getPropertyValue("--hl-2").trim(),
          sealed: s.getPropertyValue("--sealed").trim(),
          lift1: s.getPropertyValue("--lift-1").trim(),
          lift2: s.getPropertyValue("--lift-2").trim(),
          lift3: s.getPropertyValue("--lift-3").trim(),
        };
      });
      for (const [k, v] of Object.entries(tokens)) {
        expect(v, `${theme} token --${k}`).not.toBe("");
      }
      for (const width of [320, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        await expect(page.getByTestId("studio-hub")).toBeVisible();
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        expect(overflow, `${theme} ${width}px overflow`).toBe(0);
        if (outDir) {
          await page.screenshot({
            path: `${outDir}/studios-${theme}-${width}.png`,
            fullPage: false,
            animations: "disabled",
          });
        }
      }
    }
    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
    expect(unexpectedHttpErrors).toEqual([]);
  });
});
