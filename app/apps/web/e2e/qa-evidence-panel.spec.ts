import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

function seedBoard(server: E2eServer, snapshot: Record<string, unknown>) {
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

test("QaEvidencePanel loads real server manual evidence in TaskQaTab, restores layer filter, survives re-entry, and fits light/dark widths", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const addProj = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(addProj.ok()).toBe(true);
    const project = ((await addProj.json()) as { project: { id: string; path: string } }).project;

    const runId = "run-qa-evidence-1";
    const qaDir = join(server.home, "qa-evidence", "qa");
    mkdirSync(qaDir, { recursive: true });
    const pngBytes = Buffer.from(
      "89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de",
      "hex",
    );
    writeFileSync(join(qaDir, "frames.png"), pngBytes);
    const pngSha = createHash("sha256").update(pngBytes).digest("hex");
    const sha40 = "a".repeat(40);

    const postAndroid = await page.request.post(`${server.url}/api/qa-evidence`, {
      headers,
      data: {
        projectId: project.id,
        runId,
        layer: "android_qa_observation",
        hostCli: "manual_external",
        externalManualHandoff: true,
        build: {
          platform: "android",
          packageName: "com.example.desk",
          sourceCommitSha: sha40,
          artifactSha256: pngSha,
          versionCode: 12,
          versionName: "1.0.12",
          buildVariant: "release",
          producer: "ci",
        },
        device: {
          deviceAlias:
            "pixel-lab-01-very-long-unbroken-device-alias-identifier-for-narrow-drawer-wrap-check",
          deviceSerialHash: pngSha,
          dedicatedTestDevice: true,
          dedicatedTestAccount: true,
          notificationsDisabled: true,
          preCaptureConsentRecorded: true,
          screenWidthPx: 1080,
          screenHeightPx: 2400,
          resetAfterRunStatus: "pending_human_reset",
        },
        artifacts: [
          {
            artifactId: "art-strip",
            kind: "moru_record_frames_png_strip",
            relativePath: "qa/frames.png",
            mimeType: "image/png",
            sha256: pngSha,
            sizeBytes: pngBytes.length,
            capturedAt: "2026-12-22T02:00:00.000Z",
            humanExportApproved: false,
            frameCount: 12,
            durationSec: 6,
            fps: 2,
          },
        ],
      },
    });
    expect(postAndroid.status()).toBe(201);
    const androidRec = (await postAndroid.json()) as { evidenceId: string };

    const postStatic = await page.request.post(`${server.url}/api/qa-evidence`, {
      headers,
      data: {
        projectId: project.id,
        runId,
        layer: "static_preflight",
        hostCli: "manual_external",
        externalManualHandoff: true,
        build: {
          platform: "android",
          packageName: "com.example.desk",
          sourceCommitSha: sha40,
          artifactSha256: null,
          versionCode: 12,
          versionName: "1.0.12",
          buildVariant: "release",
          producer: "ci",
        },
        staticPreflight: {
          toolName: "app-store-compliance-guard",
          toolVersion: "45248a7",
          invocationMode: "standalone_guard",
          appDirId: "android",
          expectedPlatform: "android",
          actualPlatform: "android",
          exitCode: 2,
          blockingCount: 1,
          highSeverityRemaining: 1,
          uncheckedCount: 2,
          exceptionCount: 0,
          coverageComplete: false,
          executedAt: "2026-12-22T02:00:00.000Z",
          excludeFromModelMemoryAndRag: true,
        },
        artifacts: [],
      },
    });
    expect(postStatic.status()).toBe(201);
    const staticRec = (await postStatic.json()) as { evidenceId: string };

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: project.id,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            cards: [
              {
                key: "card:qa-evidence-e2e",
                origin: "card:qa-evidence-e2e",
                title: "Manual QA evidence E2E card",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-qa-ev-1",
                run: runId,
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: runId,
                desired: "done",
                intent_pending: false,
                origin: "card:qa-evidence-e2e",
                request_id: "req-qa-ev-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", runId),
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);

    await page.getByTestId(`af-card-select-run-${runId}`).click();
    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toBeVisible();
    await runPanel.getByTestId("af-run-tab-qa").click();

    const panel = runPanel.getByTestId("qa-evidence-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("qa-non-approval-disclaimer")).toContainText(
      "관찰·참고 자료 전용 · 최종 완료 검증 및 스토어 승인 아님",
    );
    await expect(panel.getByRole("group", { name: "자료 계층 필터" })).toBeVisible();
    await expect(panel.getByTestId("qa-layer-filter-all")).toContainText("전체 (2)");
    await expect(panel.getByTestId("qa-layer-filter-all")).toHaveAttribute("aria-pressed", "true");
    await expect(panel.getByTestId(`qa-evidence-card-${androidRec.evidenceId}`)).toBeVisible();
    await expect(panel.getByTestId(`qa-evidence-card-${staticRec.evidenceId}`)).toBeVisible();
    await expect(panel.getByTestId(`qa-coexist-${staticRec.evidenceId}`)).toContainText(
      "차단 발견",
    );
    await expect(panel.getByTestId(`qa-coexist-${staticRec.evidenceId}`)).toContainText(
      "범위 불완전",
    );

    await panel.getByTestId("qa-layer-filter-static_preflight").click();
    await expect(panel.getByTestId(`qa-evidence-card-${androidRec.evidenceId}`)).toHaveCount(0);
    await expect(panel.getByTestId(`qa-evidence-card-${staticRec.evidenceId}`)).toBeVisible();
    await expect(panel.getByTestId("qa-layer-filter-static_preflight")).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await runPanel.getByTestId("af-run-tab-overview").click();
    await expect(runPanel.getByTestId("qa-evidence-panel")).toHaveCount(0);
    await runPanel.getByTestId("af-run-tab-qa").click();
    await expect(runPanel.getByTestId("qa-evidence-panel")).toBeVisible();
    await expect(runPanel.getByTestId("qa-layer-filter-all")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(runPanel.getByTestId("qa-layer-filter-static_preflight")).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    await expect(runPanel.getByTestId(`qa-evidence-card-${androidRec.evidenceId}`)).toBeVisible();
    await expect(runPanel.getByTestId(`qa-evidence-card-${staticRec.evidenceId}`)).toBeVisible();

    await panel.getByTestId("qa-layer-filter-static_preflight").click();
    await expect(panel.getByTestId(`qa-evidence-card-${androidRec.evidenceId}`)).toHaveCount(0);
    await panel.getByTestId("qa-layer-filter-all").click();
    await expect(panel.getByTestId(`qa-evidence-card-${androidRec.evidenceId}`)).toBeVisible();
    await expect(panel.getByTestId("qa-layer-filter-all")).toHaveAttribute("aria-pressed", "true");

    for (const width of [1280, 767, 390]) {
      await page.setViewportSize({ width, height: 800 });
      const activeRunPanel =
        width <= 767
          ? page.getByRole("dialog", { name: "작업 상세 서랍" }).getByTestId("af-run-panel")
          : page.getByTestId("af-run-panel");
      await expect(activeRunPanel).toBeVisible();
      const qaTab = activeRunPanel.getByTestId("af-run-tab-qa");
      if ((await qaTab.getAttribute("aria-selected")) !== "true") {
        await qaTab.click();
      }
      const activeEvidencePanel = activeRunPanel.getByTestId("qa-evidence-panel");
      await expect(activeEvidencePanel).toBeVisible();
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate((nextTheme) => {
          document.documentElement.classList.toggle("dark", nextTheme === "dark");
        }, theme);
        const overflow = await activeEvidencePanel.evaluate(
          (el) => el.scrollWidth - el.clientWidth,
        );
        expect(
          overflow,
          `QaEvidencePanel horizontal overflow at ${width}px (${theme})`,
        ).toBeLessThanOrEqual(1);
      }
    }
  } finally {
    await server.stop();
  }
});
