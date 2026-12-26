import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
let powerStateFile = "";
let gateDir = "";
let holdingFile = "";
let releaseFile = "";

function writeHoldableFakeProviderBin(
  base: string,
  holdMarker: string,
  releaseMarker: string,
): string {
  const scriptPath = join(base, "power-gate-fake-provider.mjs");
  const script = `
import { existsSync, readFileSync, watch, writeFileSync } from "node:fs";

const args = process.argv.slice(2);
const stdinText = (() => {
  try {
    return readFileSync(0, "utf8");
  } catch {
    return "";
  }
})();
const input = args.join(" ") + "\\n" + stdinText;

function emitSuccess(text) {
  if (args.includes("exec")) {
    process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-pg-thread" }) + "\\n");
    process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text } }) + "\\n");
    process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
  } else {
    process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-pg-session", result: text }) + "\\n");
  }
}

if (input.includes("AFTER_RETRACT_SURVIVES")) {
  emitSuccess("FOLLOWUP_COMPLETED");
  process.exit(0);
}

if (!input.includes("HOLD_TURN_MARKER")) {
  emitSuccess("SEED_COMPLETED");
  process.exit(0);
}

writeFileSync(${JSON.stringify(holdMarker)}, "holding\\n", "utf8");
if (existsSync(${JSON.stringify(releaseMarker)})) {
  emitSuccess("HOLD_COMPLETED");
  process.exit(0);
}

const watcher = watch(${JSON.stringify(join(base, "gate"))}, () => {
  if (existsSync(${JSON.stringify(releaseMarker)})) {
    watcher.close();
    emitSuccess("HOLD_COMPLETED");
    process.exit(0);
  }
});
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "power-gate-fake-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

async function waitForFile(path: string, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      readFileSync(path, "utf8");
      return;
    } catch {
      await new Promise((r) => setTimeout(r, 25));
    }
  }
  throw new Error(`Timed out waiting for file: ${path}`);
}

test.describe("power-gate deferred turn retraction in open web transcript", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (base, e2eEnv) => {
        gateDir = join(base, "gate");
        mkdirSync(gateDir, { recursive: true });
        holdingFile = join(gateDir, "holding");
        releaseFile = join(gateDir, "release");
        powerStateFile = join(base, "power-state.json");
        writeFileSync(
          powerStateFile,
          JSON.stringify({ darkWake: false, settled: true, epoch: 1 }),
          "utf8",
        );
        const providerBin = writeHoldableFakeProviderBin(base, holdingFile, releaseFile);
        return {
          ...e2eEnv,
          AFDESK_TEST: "1",
          AFDESK_TEST_POWER_STATE_FILE: powerStateFile,
          AFDESK_TEST_PROVIDER_BIN: providerBin,
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("retracts deferred pending routine pair live without reload while preserving siblings and new turns", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const wsPendingFinalPayloads: Array<{ botId?: string; phase?: string; isFinal?: boolean }> = [];
    page.on("websocket", (ws) => {
      ws.on("framereceived", (frame) => {
        if (typeof frame.payload !== "string") return;
        try {
          const parsed = JSON.parse(frame.payload) as {
            type?: string;
            events?: Array<{
              type?: string;
              payload?: { botId?: string; phase?: string; isFinal?: boolean };
            }>;
          };
          if (parsed.type !== "events" || !Array.isArray(parsed.events)) return;
          for (const ev of parsed.events) {
            if (
              ev.type === "bot.chat.message" &&
              ev.payload?.phase === "pending" &&
              ev.payload?.isFinal === true
            ) {
              wsPendingFinalPayloads.push(ev.payload);
            }
          }
        } catch {
          return;
        }
      });
    });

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
        displayName: "Power Gate E2E Bot",
        role: "Power gate retraction verifier",
        kind: "assistant",
        autonomyLevel: 1,
      },
    });
    expect(botRes.status()).toBeLessThan(300);
    const botPayload = (await botRes.json()) as {
      bot?: { botId?: string };
      botId?: string;
    };
    const botId = (botPayload.bot?.botId ?? botPayload.botId) as string;
    expect(botId).toBeTruthy();

    const routineRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/routines`,
      {
        method: "POST",
        headers: authHeaders,
        data: {
          title: "전원 게이트 회수 테스트",
          scheduleMode: "daily",
          timeOfDay: "23:59",
          timezone: "Asia/Seoul",
          promptMd: "DEFER_ROUTINE_PROMPT",
          paused: true,
        },
      },
    );
    expect(routineRes.status()).toBeLessThan(300);
    const routineId = ((await routineRes.json()) as { routine: { routineId: string } }).routine
      .routineId;

    const seedRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/messages`,
      {
        method: "POST",
        headers: authHeaders,
        data: { content: "OLDER_HISTORY_SEED" },
      },
    );
    expect(seedRes.status()).toBeLessThan(300);

    await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
    await expect(page.getByTestId("bot-workspace")).toBeVisible();
    const botBtn = page
      .getByTestId("sidebar-group-bots")
      .getByRole("button", { name: /Power Gate E2E Bot/ })
      .first();
    if (await botBtn.isVisible().catch(() => false)) {
      await botBtn.click();
    }

    await expect(page.getByText("OLDER_HISTORY_SEED")).toBeVisible();
    await expect(page.locator("[data-message-phase='done']").first()).toBeVisible();

    const holdRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/messages`,
      {
        method: "POST",
        headers: authHeaders,
        data: { content: "HOLD_TURN_MARKER" },
      },
    );
    expect(holdRes.status()).toBeLessThan(300);
    await waitForFile(holdingFile);

    const runRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}/run`,
      {
        method: "POST",
        headers: authHeaders,
        data: { prompt: "DEFER_ROUTINE_PROMPT" },
      },
    );
    expect(runRes.status()).toBeLessThan(300);
    const runId = ((await runRes.json()) as { runId: string }).runId;
    expect(runId).toBeTruthy();

    await expect(page.getByText("DEFER_ROUTINE_PROMPT")).toBeVisible();
    await expect(page.locator("[data-message-phase='pending']").first()).toBeVisible();

    writeFileSync(
      powerStateFile,
      JSON.stringify({ darkWake: true, settled: true, epoch: 1 }),
      "utf8",
    );
    writeFileSync(releaseFile, "go\n", "utf8");

    await expect(page.getByText("HOLD_COMPLETED")).toBeVisible();
    await expect(page.getByText("DEFER_ROUTINE_PROMPT")).toHaveCount(0);
    await expect(page.locator("[data-message-phase='pending']")).toHaveCount(0);
    await expect(page.getByText("실행 실패")).toHaveCount(0);
    await expect(page.getByText("OLDER_HISTORY_SEED")).toBeVisible();
    await expect
      .poll(() => wsPendingFinalPayloads.filter((p) => p.botId === botId).length)
      .toBeGreaterThanOrEqual(1);

    writeFileSync(
      powerStateFile,
      JSON.stringify({ darkWake: false, settled: true, epoch: 1 }),
      "utf8",
    );
    const followRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/messages`,
      {
        method: "POST",
        headers: authHeaders,
        data: { content: "AFTER_RETRACT_SURVIVES" },
      },
    );
    expect(followRes.status()).toBeLessThan(300);
    await expect(page.getByText("AFTER_RETRACT_SURVIVES")).toBeVisible();
    await expect(page.getByText("FOLLOWUP_COMPLETED")).toBeVisible();
    await expect(page.locator("[data-message-phase='pending']")).toHaveCount(0);

    await page.reload();
    await expect(page.getByTestId("bot-workspace")).toBeVisible();
    const botBtnAfterReload = page
      .getByTestId("sidebar-group-bots")
      .getByRole("button", { name: /Power Gate E2E Bot/ })
      .first();
    if (await botBtnAfterReload.isVisible().catch(() => false)) {
      await botBtnAfterReload.click();
    }
    await expect(page.getByText("OLDER_HISTORY_SEED")).toBeVisible();
    await expect(page.getByText("SEED_COMPLETED")).toBeVisible();
    await expect(page.getByText("HOLD_COMPLETED")).toBeVisible();
    await expect(page.getByText("AFTER_RETRACT_SURVIVES")).toBeVisible();
    await expect(page.getByText("FOLLOWUP_COMPLETED")).toBeVisible();
    await expect(page.getByText("DEFER_ROUTINE_PROMPT")).toHaveCount(0);
    await expect(page.getByText("실행 실패")).toHaveCount(0);
    await expect(page.locator("[data-message-phase='pending']")).toHaveCount(0);

    const msgRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/messages`,
      { headers: authHeaders },
    );
    expect(msgRes.status()).toBe(200);
    const msgJson = (await msgRes.json()) as {
      messages: Array<{ content: string; phase?: string }>;
    };
    expect(msgJson.messages.some((m) => m.content.includes("DEFER_ROUTINE_PROMPT"))).toBe(false);
    expect(msgJson.messages.some((m) => m.phase === "pending" || m.phase === "failed")).toBe(false);
    expect(msgJson.messages.some((m) => m.content.includes("HOLD_COMPLETED"))).toBe(true);
    expect(msgJson.messages.some((m) => m.content.includes("FOLLOWUP_COMPLETED"))).toBe(true);

    const runsRes = await page.request.fetch(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/runs`,
      { headers: authHeaders },
    );
    expect(runsRes.status()).toBe(200);
    const runsJson = (await runsRes.json()) as {
      runs: Array<{ runId: string; state: string; errorSummary?: string | null }>;
    };
    const deferredRun = runsJson.runs.find((r) => r.runId === runId);
    expect(deferredRun?.state).toBe("CANCELLED");

    expect(pageErrors).toEqual([]);
  });
});
