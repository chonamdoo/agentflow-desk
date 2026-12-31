import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { SkillEvaluationState, Snapshot } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

test.setTimeout(120_000);

function mismatchHash(hash: string): string {
  return `${hash.startsWith("0") ? "1" : "0"}${hash.slice(1)}`;
}

function sorted(values: readonly string[]): string[] {
  return [...values].sort();
}

function expectUnique(values: readonly string[], label: string): void {
  expect(new Set(values).size, `${label} must not contain duplicates`).toBe(values.length);
}

function buildProviderLabels(
  descriptors: ReadonlyArray<{ id: string; displayName?: string }>,
  runnerProviders: ReadonlyArray<{ id: string; displayName: string }>,
): Map<string, string> {
  const labels = new Map<string, string>();
  for (const provider of runnerProviders) {
    if (provider.displayName) labels.set(provider.id, provider.displayName);
  }
  for (const provider of descriptors) {
    if (provider.displayName) labels.set(provider.id, provider.displayName);
  }
  return labels;
}

function labelForProvider(labels: ReadonlyMap<string, string>, id: string): string {
  return labels.get(id) ?? id;
}

async function expectProviderChipSet(
  chips: Locator,
  expectedAll: readonly string[],
  expectedPressed: readonly string[],
): Promise<void> {
  const states = await chips.evaluateAll((buttons) =>
    buttons.map((button) => {
      const clone = button.cloneNode(true) as Element;
      for (const hidden of clone.querySelectorAll('[aria-hidden="true"], [aria-hidden=""]')) {
        hidden.remove();
      }
      return {
        label: (clone.textContent ?? "").trim(),
        pressed: button.getAttribute("aria-pressed"),
      };
    }),
  );
  expect(sorted(states.map(({ label }) => label))).toEqual(sorted(expectedAll));
  expect(states.every(({ pressed }) => pressed === "true" || pressed === "false")).toBe(true);
  expect(
    sorted(states.filter(({ pressed }) => pressed === "true").map(({ label }) => label)),
  ).toEqual(sorted(expectedPressed));
}

function buildCliRows(
  provider: string,
  qaHash: string,
  runIds: readonly [string, string, string, string],
) {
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
    provider,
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
    const serviceRow = section
      .locator(".set-option")
      .filter({ has: page.locator(".set-label", { hasText: /^서비스$/ }) });
    const providerChips = serviceRow.locator('button[data-slot="filter-chip"]');
    const snapshot = Snapshot.parse(await apiJson<unknown>(page, server, "GET", "/snapshot"));
    expect(Array.isArray(snapshot.providers)).toBe(true);
    const descriptors = snapshot.providers ?? [];
    const runnerProviders = snapshot.runner.providers;
    expect(descriptors.length).toBeGreaterThan(0);

    const descriptorIds = descriptors.map(({ id }) => id);
    const runnerIds = runnerProviders.map(({ id }) => id);
    expectUnique(descriptorIds, "snapshot.providers");
    expectUnique(runnerIds, "snapshot.runner.providers");
    for (const runnerId of runnerIds) {
      expect(descriptorIds).toContain(runnerId);
    }

    const initialState = await readEvaluationState(page, server, projectA.id);
    expect(initialState.config.enabled).toBe(false);
    expect(initialState.config.providers.length).toBeGreaterThan(0);
    expectUnique(initialState.config.providers, "skill-evaluation.config.providers");
    expect(sorted(initialState.config.providers)).toEqual(sorted(descriptorIds));
    expect(descriptorIds.length).toBeGreaterThan(1);

    const providerLabels = buildProviderLabels(descriptors, runnerProviders);
    const expectedLabels = descriptorIds.map((id) => labelForProvider(providerLabels, id));
    expect(expectedLabels.every((label) => label.trim().length > 0)).toBe(true);
    expectUnique(expectedLabels, "provider labels");
    const initialConfigLabels = initialState.config.providers.map((id) =>
      labelForProvider(providerLabels, id),
    );

    const targetProvider = descriptorIds[0];
    if (!targetProvider) {
      throw new Error("Expected at least one registered provider");
    }
    const targetLabel = labelForProvider(providerLabels, targetProvider);
    const otherLabels = descriptorIds
      .filter((id) => id !== targetProvider)
      .map((id) => labelForProvider(providerLabels, id));
    const targetChip = serviceRow.getByRole("button", { name: targetLabel, exact: true });
    const saveButton = section.getByRole("button", { name: "설정 저장" });
    const cliApprove = section.getByRole("button", { name: "CLI 경량 비교 계획 승인" });
    const exportLink = section.getByRole("link", { name: "CLI 비교 계획 내보내기" });
    const fileInput = section.locator('input[type="file"][aria-label="실측 결과 JSON"]');

    await test.step("opt into one provider and save", async () => {
      await projectSelect.selectOption(projectA.id);
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "false");

      await autoEvalSwitch.click();
      await expect(autoEvalSwitch).toHaveAttribute("aria-checked", "true");
      await expect(targetChip).toBeVisible();
      await expectProviderChipSet(providerChips, expectedLabels, initialConfigLabels);

      for (const otherLabel of otherLabels) {
        const chip = serviceRow.getByRole("button", { name: otherLabel, exact: true });
        await expect(chip).toBeVisible();
        await expect(chip).toHaveAttribute("aria-pressed", "true");
        await chip.click();
        await expect(chip).toHaveAttribute("aria-pressed", "false");
      }
      await expectProviderChipSet(providerChips, expectedLabels, [targetLabel]);
      await expect(targetChip).toBeDisabled();

      await expect(saveButton).toBeEnabled();
      await saveButton.click();
      await expect(cliApprove).toBeEnabled();
      await expect(saveButton).toBeDisabled();

      const savedState = await readEvaluationState(page, server, projectA.id);
      expect(savedState.config.enabled).toBe(true);
      expect(savedState.config.providers).toEqual([targetProvider]);
    });

    await test.step("open CLI profile approval, cancel first, then confirm", async () => {
      const dialog = page.getByRole("alertdialog");
      await cliApprove.click();
      await expect(dialog).toBeVisible();
      await expect(dialog).toContainText("CLI 기본 vs 경량 비교 계획을 승인할까요?");
      await expect(dialog).toContainText(`${projectA.name}에서 ${targetLabel} 구독을 사용합니다.`);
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
      expect(approvedState.config.providers).toEqual([targetProvider]);
      expect(approvedState.planId).toBe(plan.id);
      expect(plan.projectId).toBe(projectA.id);
      expect(plan.providers).toEqual([targetProvider]);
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
      await expect(targetChip).toBeVisible();
      await expectProviderChipSet(providerChips, expectedLabels, [targetLabel]);
      await expect(targetChip).toBeDisabled();
      await expect(exportLink).toBeVisible();
      await expect(section).toContainText(`QA 해시 · ${qaHash}`);

      const reloadedState = await readEvaluationState(page, server, projectA.id);
      expect(reloadedState.config.enabled).toBe(true);
      expect(reloadedState.config.providers).toEqual([targetProvider]);
      expect(reloadedState.plan?.providers).toEqual([targetProvider]);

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
      expect(sorted(otherState.config.providers)).toEqual(sorted(descriptorIds));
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
              rows: buildCliRows(targetProvider, mismatchHash(qaHash), ["r1", "r2", "r3", "r4"]),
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
            rows: buildCliRows(targetProvider, qaHash, [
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
