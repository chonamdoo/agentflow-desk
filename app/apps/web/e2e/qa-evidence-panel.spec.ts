import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { type QaEvidenceRecord, QaEvidenceSubmitRequest } from "@codeden/contracts";
import { expect, type Locator, test } from "@playwright/test";
import { startProxiedServer } from "./support/proxied-server";
import type { E2eServer } from "./support/server";

const RUN_ID = "run-qa-evidence-1";
const LONG_PACKAGE = `com.example.${"verylongunbrokenpackagesegment".repeat(4)}.desk`;
const LONG_ALIAS = `pixel-lab-01-${"unbroken-alias-".repeat(5)}end`;
const SUBMITTED_SHA = "a".repeat(40);
const TARGET_SHA = "c".repeat(40);

function seedBoard(server: E2eServer, project: { id: string; path: string }) {
  const card = {
    key: "card:qa-evidence-e2e",
    origin: "card:qa-evidence-e2e",
    request_id: "req-qa-ev-1",
    run: RUN_ID,
    card_state: "PR_OPEN",
  };
  const snapshot = {
    schema: "af-board/1",
    state_root: server.afStateDir,
    projects: [
      {
        id: project.id,
        path: project.path,
        kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
        board: {
          cards: [{ ...card, title: "Manual QA evidence E2E card" }],
          runs: [
            {
              run: RUN_ID,
              desired: "done",
              intent_pending: false,
              origin: card.origin,
              request_id: card.request_id,
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              worktree: join(project.path, "wt", RUN_ID),
              card_state: "PR_OPEN",
            },
          ],
          requests: [],
          scope: { grade: "A", root: project.path },
          control: { hold: null },
        },
      },
    ],
  };
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

function withDatabase(server: E2eServer, work: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    work(db);
  } finally {
    db.close();
  }
}

function insertLegacyRow(
  server: E2eServer,
  row: { evidenceId: string; projectId: string; runId: string | null; record: unknown },
) {
  withDatabase(server, (db) => {
    db.prepare(
      `INSERT INTO qa_evidence_records
       (evidence_id, project_id, run_id, layer, host_cli, external_manual_handoff, submitted_by,
        submitted_at, verdict_status, record_json, created_seq)
       VALUES (?, ?, ?, 'android_qa_observation', 'manual_external', 1,
        'desktop_owner:local-human', '2026-11-02T03:04:05+00:00', 'observed_valid', ?,
        (SELECT COALESCE(MAX(created_seq), 0) + 1 FROM qa_evidence_records))`,
    ).run(row.evidenceId, row.projectId, row.runId, JSON.stringify(row.record));
  });
}

async function expectInsidePanel(panel: Locator, label: string) {
  const outside = await panel.evaluate((root) => {
    const frame = root.getBoundingClientRect();
    const nodes = [root, ...root.querySelectorAll("*")];
    return {
      scroll: root.scrollWidth - root.clientWidth,
      pastViewport: frame.right - document.documentElement.clientWidth,
      spilled: nodes.filter((node) => node.getBoundingClientRect().right > frame.right + 1).length,
    };
  });
  expect(outside.scroll, `${label}: panel scroll overflow`).toBeLessThanOrEqual(1);
  expect(outside.pastViewport, `${label}: panel past the viewport`).toBeLessThanOrEqual(1);
  expect(outside.spilled, `${label}: elements past the panel edge`).toBe(0);
}

test("task QA tab shows manual evidence from the real server as observations, not approvals", async ({
  page,
}, testInfo) => {
  const server = await startProxiedServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);
    const added = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(added.ok()).toBe(true);
    const { project } = (await added.json()) as { project: { id: string; path: string } };
    seedBoard(server, project);

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await page.getByTestId(`af-card-select-run-${RUN_ID}`).click();
    const runPanel = page.getByTestId("af-run-panel");
    const panel = runPanel.getByTestId("qa-evidence-panel");
    const reenter = async () => {
      await runPanel.getByTestId("af-run-tab-overview").click();
      await expect(panel).toHaveCount(0);
      await runPanel.getByTestId("af-run-tab-qa").click();
    };

    await runPanel.getByTestId("af-run-tab-qa").click();
    await expect(panel).toContainText("등록된 관찰·심사 자료가 없습니다.");
    await expect(panel.getByTestId("qa-layer-filter-all")).toContainText("전체 (0)");

    const qaDir = join(server.home, "qa-evidence", "qa");
    mkdirSync(qaDir, { recursive: true });
    const frames = Buffer.from("frames for the evidence panel");
    writeFileSync(join(qaDir, "frames.png"), frames);
    const framesSha = createHash("sha256").update(frames).digest("hex");
    const build = {
      platform: "android",
      packageName: LONG_PACKAGE,
      sourceCommitSha: SUBMITTED_SHA,
      artifactSha256: framesSha,
      versionCode: 12,
      versionName: "1.0.12",
      buildVariant: "release",
      producer: "ci",
    };
    const submit = async (runId: string, layer: string, detail: Record<string, unknown>) => {
      const response = await page.request.post(`${server.url}/api/qa-evidence`, {
        headers,
        data: QaEvidenceSubmitRequest.parse({
          projectId: project.id,
          runId,
          layer,
          hostCli: "manual_external",
          build,
          ...detail,
        }),
      });
      expect(response.status(), layer).toBe(201);
      return (await response.json()) as QaEvidenceRecord;
    };
    const android = await submit(RUN_ID, "android_qa_observation", {
      device: {
        deviceAlias: LONG_ALIAS,
        deviceSerialHash: framesSha,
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
          sha256: framesSha,
          sizeBytes: frames.length,
          capturedAt: "2026-12-22T02:00:00.000Z",
          humanExportApproved: true,
          frameCount: 12,
          durationSec: 6,
          fps: 2,
        },
      ],
    });
    const preflight = await submit(RUN_ID, "static_preflight", {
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
    });
    const manual = await submit(RUN_ID, "manual_verification", {
      manualVerification: {
        checkKind: "in_app_account_deletion",
        checkedAt: "2026-12-22T02:00:00.000Z",
        targetBuildSha: TARGET_SHA,
        targetBuildArtifactSha256: null,
        declarationVersion: null,
        deviceAlias: null,
        webUrl: null,
        verifiedByHuman: true,
        summary: "Checked on another build",
      },
    });
    const otherRun = await submit("run-qa-evidence-2", "release_build", {});
    expect(android.verdict.status).toBe("observed_valid");
    expect(manual.verdict.status).toBe("build_unverified");
    const legacyRecord = {
      projectId: project.id,
      runId: RUN_ID,
      layer: "android_qa_observation",
      artifacts: [{ artifactId: "old-shot", kind: "screenshot", relativePath: "qa/old.png" }],
      verdict: { status: "observed_valid" },
    };
    insertLegacyRow(server, {
      evidenceId: "qa-old-row",
      projectId: project.id,
      runId: RUN_ID,
      record: legacyRecord,
    });
    insertLegacyRow(server, {
      evidenceId: "qa-old-row-without-run",
      projectId: project.id,
      runId: null,
      record: { ...legacyRecord, runId: null },
    });

    let release = () => {};
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const stopHolding = server.onPageRequest("/api/qa-evidence", async () => {
      await held;
      return undefined;
    });
    await reenter();
    await expect(runPanel.getByTestId("qa-manual-evidence-loading")).toBeVisible();
    await expect(panel).toHaveCount(0);
    release();
    await expect(panel.getByTestId("qa-layer-filter-all")).toContainText("전체 (4)");
    stopHolding();

    const card = (evidenceId: string) => panel.getByTestId(`qa-evidence-card-${evidenceId}`);
    await expect(panel.getByTestId("qa-non-approval-disclaimer")).toContainText(
      "최종 완료 검증 및 스토어 승인 아님",
    );
    await expect(panel.getByTestId(`qa-verdict-${android.evidenceId}`)).toHaveText(
      "관찰 기록됨 · 승인 아님",
    );
    await expect(panel.getByTestId(`qa-verdict-${manual.evidenceId}`)).toHaveText("빌드 미확인");
    await expect(card(android.evidenceId)).toContainText(LONG_PACKAGE);
    await expect(card(manual.evidenceId)).toContainText(
      `제출된 소스 커밋: ${SUBMITTED_SHA.slice(0, 12)}`,
    );
    await expect(panel.getByTestId(`qa-manual-target-${manual.evidenceId}`)).toContainText(
      `커밋 ${TARGET_SHA.slice(0, 12)} · 산출물 없음`,
    );
    await expect(panel.getByTestId(`qa-manual-target-${manual.evidenceId}`)).toContainText(
      "제출 빌드가 확인됐다는 뜻이 아닙니다",
    );
    await expect(panel.getByTestId(`qa-coexist-${preflight.evidenceId}`)).toContainText(
      "차단 발견",
    );
    await expect(panel.getByTestId(`qa-coexist-${preflight.evidenceId}`)).toContainText(
      "범위 불완전",
    );
    await expect(panel.getByTestId("qa-verdict-qa-old-row")).toHaveText("미확인 출처");
    await expect(card("qa-old-row")).toContainText("1 stored artifact(s) not listed");
    await expect(card("qa-old-row")).toContainText("제출된 소스 커밋: 빌드 미확인");
    await expect(card("qa-old-row")).not.toContainText("qa/old.png");
    await expect(card("qa-old-row-without-run")).toHaveCount(0);
    await expect(card(otherRun.evidenceId)).toHaveCount(0);

    await panel.getByTestId("qa-layer-filter-static_preflight").click();
    await expect(card(android.evidenceId)).toHaveCount(0);
    await expect(card(preflight.evidenceId)).toBeVisible();
    await panel.getByTestId("qa-layer-filter-store_decision").click();
    await expect(panel).toContainText("이 계층에 등록된 자료가 없습니다.");
    await reenter();
    await expect(panel.getByTestId("qa-layer-filter-all")).toHaveAttribute("aria-pressed", "true");
    await expect(card(android.evidenceId)).toBeVisible();
    await panel.getByTestId("qa-layer-filter-static_preflight").click();
    await expect(card(android.evidenceId)).toHaveCount(0);
    await panel.getByTestId("qa-layer-filter-all").click();
    await expect(card(android.evidenceId)).toBeVisible();

    withDatabase(server, (db) =>
      db.exec("ALTER TABLE qa_evidence_records RENAME TO qa_evidence_records_away"),
    );
    await reenter();
    const failure = runPanel.getByTestId("qa-manual-evidence-error");
    await expect(failure).toContainText("수동 관찰·심사 자료를 불러오지 못했습니다.");
    await expect(panel).toHaveCount(0);
    withDatabase(server, (db) =>
      db.exec("ALTER TABLE qa_evidence_records_away RENAME TO qa_evidence_records"),
    );
    await failure.getByTestId("qa-manual-evidence-retry-btn").click();
    await expect(panel.getByTestId("qa-layer-filter-all")).toContainText("전체 (4)");
    await expect(failure).toHaveCount(0);

    for (const [width, height] of [
      [1440, 900],
      [1280, 800],
      [1120, 720],
      [1024, 700],
      [900, 640],
      [390, 800],
    ] as const) {
      await page.setViewportSize({ width, height });
      const shownRun =
        width === 390
          ? page.getByRole("dialog", { name: "작업 상세 서랍" }).getByTestId("af-run-panel")
          : runPanel;
      const qaTab = shownRun.getByTestId("af-run-tab-qa");
      await qaTab.scrollIntoViewIfNeeded();
      await expect(qaTab).toBeInViewport({ ratio: 1 });
      if ((await qaTab.getAttribute("aria-selected")) !== "true") await qaTab.click();
      const shownPanel = shownRun.getByTestId("qa-evidence-panel");
      await expect(shownPanel.getByTestId("qa-layer-filter-all")).toContainText("전체 (4)");
      const backgrounds = new Set<string>();
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate((next) => {
          document.documentElement.classList.toggle("dark", next === "dark");
          document.documentElement.style.colorScheme = next;
        }, theme);
        await expectInsidePanel(shownPanel, `${width}px ${theme}`);
        await shownPanel.screenshot({
          path: testInfo.outputPath(`qa-evidence-${width}-${theme}.png`),
          animations: "disabled",
        });
        backgrounds.add(await shownPanel.evaluate((el) => getComputedStyle(el).backgroundColor));
      }
      expect(backgrounds.size, `${width}px panel background per theme`).toBe(2);
    }
  } finally {
    await server.stop();
  }
});
