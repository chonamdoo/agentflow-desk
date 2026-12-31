import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { RoutineSafeDryRunResultSchema } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
let cliCallsLog = "";

function writeFakeLoggingBin(targetPath: string, logPath: string, label: string): void {
  if (process.platform === "win32") {
    writeFileSync(
      `${targetPath}.cmd`,
      `@echo off\r\necho ${label} %*>> "${logPath}"\r\nexit /b 0\r\n`,
      "utf8",
    );
    return;
  }
  writeFileSync(targetPath, `#!/bin/sh\necho "${label} $*" >> "${logPath}"\nexit 0\n`, {
    mode: 0o755,
  });
  chmodSync(targetPath, 0o755);
}

function countBotRuns(dbPath: string): number {
  const db = new DatabaseSync(dbPath, { readOnly: true });
  try {
    const row = db.prepare("SELECT COUNT(*) AS cnt FROM bot_runs").get() as { cnt: number };
    return Number(row.cnt);
  } finally {
    db.close();
  }
}

function countCliCalls(logPath: string): number {
  return readFileSync(logPath, "utf8")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean).length;
}

test.describe("routine safe dry-run against real server", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      pinPath: true,
      env: (base, e2eEnv) => {
        const fakeBin = join(base, "fake-cli-bin");
        mkdirSync(fakeBin, { recursive: true });
        cliCallsLog = join(base, "cli_calls.log");
        writeFileSync(cliCallsLog, "", "utf8");
        const codexBin = join(fakeBin, "codex");
        const providerBin = join(fakeBin, "fake-provider");
        writeFakeLoggingBin(codexBin, cliCallsLog, "codex");
        writeFakeLoggingBin(providerBin, cliCallsLog, "provider");
        const sysPaths =
          process.platform === "win32"
            ? [dirname(process.execPath)]
            : [dirname(process.execPath), "/usr/bin", "/bin"];
        return {
          ...e2eEnv,
          AFDESK_HOME: e2eEnv.CODEDEN_HOME ?? join(base, "home"),
          AFDESK_TEST_PROVIDER_BIN:
            process.platform === "win32" ? `${providerBin}.cmd` : providerBin,
          PATH: [fakeBin, ...sysPaths].join(delimiter),
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("clicks safe dry-run for valid and invalid routines with 0 bot_runs and 0 cli_calls", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto(server.launchUrl);
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: { authorization: `Bearer ${server.token}` },
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    const botRes = await page.request.fetch(`${server.url}/api/bots`, {
      method: "POST",
      headers: authHeaders,
      data: {
        displayName: "E2E Safe DryRun Bot",
        role: "Schedule dry-run verifier",
        kind: "assistant",
        autonomyLevel: 1,
      },
    });
    expect(botRes.status()).toBeLessThan(300);
    const botPayload = (await botRes.json()) as {
      bot?: { botId?: string };
      botId?: string;
    };
    const botId = botPayload.bot?.botId ?? botPayload.botId;
    expect(botId).toBeTruthy();

    const r1Res = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId as string)}/routines`,
      {
        method: "POST",
        headers: authHeaders,
        data: {
          title: "유효한 일간 점검",
          scheduleMode: "daily",
          timeOfDay: "09:00",
          timezone: "Asia/Seoul",
          quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
          promptMd: "일간 요약을 작성해 주세요.",
          paused: true,
        },
      },
    );
    expect(r1Res.status()).toBeLessThan(300);
    const r1Id = ((await r1Res.json()) as { routine: { routineId: string } }).routine.routineId;

    const r2Res = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId as string)}/routines`,
      {
        method: "POST",
        headers: authHeaders,
        data: {
          title: "잘못된 크론 점검",
          scheduleMode: "custom",
          cron: "not-a-cron",
          timezone: "Asia/Seoul",
          promptMd: "잘못된 크론 검증입니다.",
          paused: true,
        },
      },
    );
    expect(r2Res.status()).toBeLessThan(300);
    const r2Id = ((await r2Res.json()) as { routine: { routineId: string } }).routine.routineId;

    const captured: Array<{
      routineId: string;
      method: string;
      reqBody: unknown;
      status: number;
      resBody: unknown;
    }> = [];
    page.on("response", async (res) => {
      const url = new URL(res.url());
      if (url.pathname.includes("/routines/") && url.pathname.endsWith("/run")) {
        const req = res.request();
        captured.push({
          routineId: decodeURIComponent(url.pathname.split("/").slice(-2)[0] ?? ""),
          method: req.method(),
          reqBody: JSON.parse(req.postData() ?? "null"),
          status: res.status(),
          resBody: await res.json(),
        });
      }
    });

    await page.goto(`${server.url}/bots/${encodeURIComponent(botId as string)}`);
    await expect(page.getByTestId("bot-workspace")).toBeVisible();

    const botBtn = page
      .getByTestId("sidebar-group-bots")
      .getByRole("button", { name: /E2E Safe DryRun Bot/ })
      .first();
    if (await botBtn.isVisible().catch(() => false)) {
      await botBtn.click();
    }

    if ((await page.getByTestId("bot-inspector").count()) === 0) {
      await page.getByTestId("ambient-actions").click();
      await page.getByTestId("toggle-inspector-btn").click();
    }
    const inspector = page.getByTestId("bot-inspector");
    await expect(inspector).toBeVisible();
    await inspector.getByRole("tab", { name: "설정" }).click();
    const disclosure = inspector.getByTestId("inspector-disclosure-routines");
    const isOpen = await disclosure.evaluate((el) => (el as HTMLDetailsElement).open);
    if (!isOpen) {
      await disclosure.locator("summary").click();
    }

    const dbPath = join(server.home, "agentflow.db");
    const botRunsBefore = countBotRuns(dbPath);
    const cliCallsBefore = countCliCalls(cliCallsLog);

    await inspector.getByTestId(`routine-test-run-${r1Id}`).click();
    const r1Card = inspector.getByTestId(`routine-dry-run-result-${r1Id}`);
    await expect(r1Card).toBeVisible();
    await expect(r1Card).toContainText("안전 테스트 완료");
    await expect(r1Card).toContainText("외부 쓰기 0건");
    await expect(r1Card).toContainText("멈춤 유지");
    await expect(r1Card).toContainText("스케줄 일시정지 상태");

    await inspector.getByTestId(`routine-test-run-${r2Id}`).click();
    const r2Card = inspector.getByTestId(`routine-dry-run-result-${r2Id}`);
    await expect(r2Card).toBeVisible();
    await expect(r2Card).toContainText("안전 테스트 실패");
    await expect(r2Card).toContainText("잘못된 Cron 표현식");

    const botRunsAfter = countBotRuns(dbPath);
    const cliCallsAfter = countCliCalls(cliCallsLog);

    expect(botRunsAfter - botRunsBefore).toBe(0);
    expect(cliCallsAfter - cliCallsBefore).toBe(0);
    expect(captured).toHaveLength(2);

    for (const call of captured) {
      expect(call.method).toBe("POST");
      expect(call.reqBody).toEqual({ dryRun: true });
      expect(call.status).toBe(200);
      RoutineSafeDryRunResultSchema.parse(call.resBody);
    }

    const validParsed = RoutineSafeDryRunResultSchema.parse(captured[0]?.resBody);
    expect(validParsed.state).toBe("NEEDS_YOU");
    expect(validParsed.externalWritesAttempted).toBe(0);
    expect(validParsed.dryRun.botRunCreated).toBe(false);
    expect(validParsed.dryRun.providerInvoked).toBe(false);

    const invalidParsed = RoutineSafeDryRunResultSchema.parse(captured[1]?.resBody);
    expect(invalidParsed.ok).toBe(false);
    expect(invalidParsed.state).toBe("FAILED");
    expect(invalidParsed.dryRun.errors).toContain("invalid_cron");

    expect(pageErrors).toEqual([]);
  });
});
