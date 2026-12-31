import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { SkillEvaluationState } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

test.setTimeout(120_000);

const evaluationProvider = "claude";

function mismatchHash(hash: string): string {
  return `${hash.startsWith("0") ? "1" : "0"}${hash.slice(1)}`;
}

function buildCliRows(qaHash: string, runIds: readonly [string, string, string, string]) {
  const tasks = [
    {
      task: "simple",
      arm: "pre",
      inputHash: "a".repeat(64),
      tokens: 500,
      elapsedMs: 1200,
      runId: runIds[0],
    },
    {
      task: "simple",
      arm: "post",
      inputHash: "a".repeat(64),
      tokens: 320,
      elapsedMs: 900,
      runId: runIds[1],
    },
    {
      task: "complex",
      arm: "pre",
      inputHash: "b".repeat(64),
      tokens: 900,
      elapsedMs: 2400,
      runId: runIds[2],
    },
    {
      task: "complex",
      arm: "post",
      inputHash: "b".repeat(64),
      tokens: 610,
      elapsedMs: 1800,
      runId: runIds[3],
    },
  ] as const;
  return tasks.map((entry, idx) => ({
    provider: evaluationProvider,
    model: "fixed-cli",
    task: entry.task,
    arm: entry.arm,
    passed: true,
    tokens: entry.tokens,
    elapsedMs: entry.elapsedMs,
    runId: entry.runId,
    inputHash: entry.inputHash,
    graderHash: "e".repeat(64),
    evidenceHash: (idx + 1).toString(16).repeat(64),
    delivered: true,
    completed: true,
    profile: {
      qaHash,
      cliHash: "1".repeat(64),
      permissionsHash: "d".repeat(64),
      settingsHash: "f".repeat(64),
      checksPassed: true,
      reportMatched: true,
      sideEffects: 0,
      cacheRead: 100,
      cacheWrite: 20,
      toolCalls: 4,
      redirects: 0,
    },
  }));
}

async function apiJson<T>(
  page: Page,
  server: E2eServer,
  method: string,
  path: string,
  data?: object,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    ...(data === undefined ? {} : { data }),
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function readEvaluationState(
  page: Page,
  server: E2eServer,
  projectId: string,
): Promise<SkillEvaluationState> {
  const raw = await apiJson<unknown>(
    page,
    server,
    "GET",
    `/projects/${encodeURIComponent(projectId)}/skill-evaluation`,
  );
  return SkillEvaluationState.parse(raw);
}

test("CLI profile evaluation approval, export, reload persistence, and isolation", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    await apiJson(page, server, "POST", "/setup/complete", {});
    await apiJson(page, server, "PATCH", "/settings", { appearance: { language: "ko" } });

    const otherParent = join(server.home, "other-project");
    mkdirSync(otherParent, { recursive: true });
    const otherRepo = makeTempRepo(otherParent);

    const { project: projectA } = await apiJson<{ project: { id: string; name: string } }>(
      page,
      server,
      "POST",
      "/projects",
      {
        name: "평가 기준 프로젝트",
        source: { type: "local", path: server.repo },
      },
    );
    const { project: projectB } = await apiJson<{ project: { id: string; name: string } }>(
      page,
      server,
      "POST",
      "/projects",
      {
        name: "분리 확인 프로젝트",
        source: { type: "local", path: otherRepo },
      },
    );

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.goto(`${server.url}/settings/autonomy`, { waitUntil: "domcontentloaded" });

    const section = page.getByTestId("skill-evaluation");
    await expect(section).toBeVisible();

    const projectSelect = section.getByLabel("평가 대상 프로젝트");
    const autoEvalSwitch = section.getByRole("switch", { name: "자동 평가" });
    const claudeChip = section.getByRole("button", { name: "Claude", exact: true });
    const { providers } = await apiJson<{ providers: { id: string; displayName: string }[] }>(
      page,
      server,
      "GET",
      "/snapshot",
    );
    expect(providers.map(({ displayName }) => displayName)).toEqual(
      expect.arrayContaining(["Claude", "Codex", "Antigravity", "Grok Build"]),
    );
    const otherChips = providers
      .filter(({ id }) => id !== evaluationProvider)
      .map(({ displayName }) => section.getByRole("button", { name: displayName, exact: true }));
    const saveButton = section.getByRole("button", { name: "설정 저장" });
    const cliApprove = section.getByRole("button", { name: "CLI 경량 비교 계획 승인" });
    const exportLink = section.getByRole("link", { name: "CLI 비교 계획 내보내기" });
    const fileInput = section.locator('input[type="file"][aria-label="실측 결과 JSON"]');

    await test.step("opt into one provider and save", async () => {
      await projectSelect.selectOption(projectA.id);
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "false");

      await autoEvalSwitch.click();
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "true");
      await expect(claudeChip).toHaveAttribute("aria-pressed", "true");

      for (const chip of otherChips) {
        await expect(chip).toBeVisible();
        if ((await chip.getAttribute("aria-pressed")) === "true") {
          await chip.click();
        }
        await expect(chip).toHaveAttribute("aria-pressed", "false");
      }
      await expect(claudeChip).toBeDisabled();

      await expect(saveButton).toBeEnabled();
      await saveButton.click();
      await expect(cliApprove).toBeEnabled();
      await expect(saveButton).toBeDisabled();
    });

    await test.step("open CLI profile approval, cancel first, then confirm", async () => {
      const dialog = page.getByRole("alertdialog");
      await cliApprove.click();
      await expect(dialog).toBeVisible();
      await expect(dialog).toContainText("CLI 기본 vs 경량 비교 계획을 승인할까요?");
      await expect(dialog).toContainText(projectA.name);
      await expect(dialog).toContainText("Claude");
      await expect(dialog).toContainText("최대 4회");
      await expect(dialog).toContainText("QA를 제거하는 실험이 아닙니다");

      await dialog.getByRole("button", { name: "취소" }).click();
      await expect(dialog).toBeHidden();
      await expect(exportLink).toHaveCount(0);
      await expect(cliApprove).toBeEnabled();

      const afterCancel = await readEvaluationState(page, server, projectA.id);
      expect(afterCancel.plan).toBeNull();
      expect(afterCancel.planId).toBeNull();

      await cliApprove.click();
      await expect(dialog).toBeVisible();
      await dialog.getByRole("button", { name: "CLI 비교 계획 승인" }).click();
      await expect(dialog).toBeHidden();
      await expect(exportLink).toBeVisible();
      await expect(cliApprove).toBeDisabled();
    });

    const { exportedPlan, qaHash } = await test.step("export CLI plan JSON", async () => {
      const downloadPromise = page.waitForEvent("download");
      await exportLink.click();
      const download = await downloadPromise;
      expect(download.suggestedFilename()).toBe("cli-profile-evaluation.json");
      const downloadPath = await download.path();
      if (!downloadPath) {
        throw new Error("Expected downloaded CLI evaluation plan path");
      }
      const parsedExport = JSON.parse(readFileSync(downloadPath, "utf8")) as unknown;
      const approvedState = await readEvaluationState(page, server, projectA.id);
      const plan = approvedState.plan;
      if (!plan?.qaHash) {
        throw new Error("Expected approved CLI evaluation plan with qaHash");
      }
      const hash = plan.qaHash;

      expect(parsedExport).toEqual(plan);
      expect(approvedState.planId).toBe(plan.id);
      expect(plan.projectId).toBe(projectA.id);
      expect(plan.providers).toEqual([evaluationProvider]);
      expect(plan.axis).toBe("cli");
      expect(hash).toMatch(/^[a-f0-9]{64}$/);
      expect(Date.parse(plan.expiresAt)).toBeGreaterThan(Date.now());
      expect(approvedState.used).toBe(0);
      expect(approvedState.history).toEqual([]);
      await expect(section).toContainText(`QA 해시 · ${hash}`);
      return { exportedPlan: plan, qaHash: hash };
    });

    await test.step("verify reload persistence and isolation from other projects", async () => {
      await page.reload({ waitUntil: "domcontentloaded" });
      await expect(section).toBeVisible();
      await projectSelect.selectOption(projectA.id);
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "true");
      await expect(claudeChip).toHaveAttribute("aria-pressed", "true");
      for (const chip of otherChips) {
        await expect(chip).toHaveAttribute("aria-pressed", "false");
      }
      await expect(exportLink).toBeVisible();
      await expect(section).toContainText(`QA 해시 · ${qaHash}`);

      const href = await exportLink.getAttribute("href");
      const encoded = href?.split(",")[1];
      if (!encoded) {
        throw new Error("Expected data URI href on exported CLI plan link");
      }
      expect(JSON.parse(decodeURIComponent(encoded))).toEqual(exportedPlan);

      await projectSelect.selectOption(projectB.id);
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "false");
      await expect(exportLink).toHaveCount(0);
      await expect(cliApprove).toHaveCount(0);
      await expect(section).not.toContainText(qaHash);

      const otherState = await readEvaluationState(page, server, projectB.id);
      expect(otherState.config.enabled).toBe(false);
      expect(otherState.plan).toBeNull();
      expect(otherState.planId).toBeNull();

      await projectSelect.selectOption(projectA.id);
      await expect(exportLink).toBeVisible();
      await expect(section).toContainText(`QA 해시 · ${qaHash}`);
    });

    await test.step("reject invalid measurements and keep the approved plan intact", async () => {
      const evaluationPath = `/projects/${encodeURIComponent(projectA.id)}/skill-evaluation`;
      let clientRejectedPosts = 0;
      const trackPosts = (req: { method(): string; url(): string }) => {
        if (req.method() === "POST" && req.url().includes(evaluationPath)) {
          clientRejectedPosts += 1;
        }
      };
      page.on("request", trackPosts);
      try {
        await fileInput.setInputFiles({
          name: "mismatched-qa-hash.json",
          mimeType: "application/json",
          buffer: Buffer.from(
            JSON.stringify({
              planId: exportedPlan.id,
              rows: buildCliRows(mismatchHash(qaHash), ["r1", "r2", "r3", "r4"]),
            }),
            "utf8",
          ),
        });
        await expect(section.getByRole("alert")).toContainText(
          "결과 파일의 QA 해시가 승인한 계획의 qaHash와 일치하지 않습니다.",
        );
        expect(clientRejectedPosts).toBe(0);
      } finally {
        page.off("request", trackPosts);
      }
      await expect(exportLink).toBeVisible();

      const serverRejectPromise = page.waitForResponse(
        (res) => res.request().method() === "POST" && res.url().includes(evaluationPath),
      );
      await fileInput.setInputFiles({
        name: "duplicate-run-id.json",
        mimeType: "application/json",
        buffer: Buffer.from(
          JSON.stringify({
            planId: exportedPlan.id,
            rows: buildCliRows(qaHash, [
              "dup-cli-run",
              "dup-cli-run",
              "dup-cli-run",
              "dup-cli-run",
            ]),
          }),
          "utf8",
        ),
      });
      const serverReject = await serverRejectPromise;
      expect(serverReject.status()).toBe(400);
      await expect(section.getByRole("alert")).toContainText(
        "평가 조건과 실측 계획, 결과 파일 형식을 확인하세요.",
      );
      await expect(exportLink).toBeVisible();
      await expect(section).toContainText(`QA 해시 · ${qaHash}`);

      const afterInvalid = await readEvaluationState(page, server, projectA.id);
      expect(afterInvalid.planId).toBe(exportedPlan.id);
      expect(afterInvalid.plan).toEqual(exportedPlan);
      expect(afterInvalid.used).toBe(0);
      expect(afterInvalid.history).toEqual([]);
    });
  } finally {
    await server.stop();
  }
});
