import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const NOTICE = "routine-failed:run-first";
const REASON = "서버가 다시 켜져서 실행이 끊겼어요.";

test("a routine's failure notice runs that routine and opens its bot", async ({
  page,
  request,
}, info) => {
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        `process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: "REPLY", usage: { input_tokens: 10, output_tokens: 2 } }) + "\\n");\n`,
      );
      const bin = join(base, "af-bin", "provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const withDb = <T>(use: (db: DatabaseSync) => T): T => {
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      return use(db);
    } finally {
      db.close();
    }
  };
  const api = async (method: string, path: string, data: object) => {
    const response = await request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path}: ${text}`).toBe(true);
    return text ? JSON.parse(text) : null;
  };
  try {
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await api("POST", "/bots", {
      botId: "checker",
      slug: "checker",
      displayName: "점검 봇",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
    const farHour = String((new Date().getUTCHours() + 12) % 24).padStart(2, "0");
    const schedule = {
      scheduleMode: "daily",
      timeOfDay: `${farHour}:00`,
      timezone: "UTC",
      promptMd: "x",
    };
    await api("POST", "/bots/checker/routines", { ...schedule, title: "Evening", paused: true });
    await api("POST", "/bots/checker/routines", { ...schedule, title: "Morning", paused: false });
    const listed = await request.get(`${server.url}/api/bots/checker/routines`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    const { routines } = (await listed.json()) as {
      routines: Array<{ routineId: string; title: string; state: string }>;
    };
    const morning = routines.find((r) => r.title === "Morning");
    if (!morning) throw new Error("no Morning routine");
    expect(morning.state).toBe("enabled");

    withDb((db) => {
      const at = new Date().toISOString();
      db.prepare(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, attempts, created_at, updated_at, resolution) VALUES (?, 'run_failed', 'open', 'high', 'failure', ?, ?, 3, ?, ?, ?)",
      ).run(
        NOTICE,
        "반복 작업이 3번 연달아 실패했어요: Morning",
        `봇: 점검 봇\n마지막 오류: ${REASON}\n한 번 성공하기 전에는 다시 알리지 않아요.`,
        at,
        at,
        JSON.stringify({ routine: { botId: "checker", routineId: morning.routineId } }),
      );
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/inbox`);
    const notice = page.locator(`[id="inbox-item-${NOTICE}"]`);
    await expect(notice).toContainText(REASON);
    await expect(notice.getByRole("button", { name: /Retry|다시 시도/ })).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("routine-notice.png") });

    await notice.getByRole("button", { name: /^(지금 실행|Run now)$/ }).click();
    const runs = () =>
      withDb((db) =>
        (
          db.prepare("SELECT state FROM bot_runs WHERE routine_id = ?").all(morning.routineId) as {
            state: string;
          }[]
        ).map((run) => run.state),
      );
    await expect.poll(runs, { timeout: 30_000 }).toEqual(["DONE"]);
    expect(
      withDb((db) => db.prepare("SELECT attempts FROM inbox_items WHERE id = ?").get(NOTICE)),
    ).toEqual({ attempts: 3 });

    await notice.getByRole("link", { name: /^(봇 열기|Open bot)$/ }).click();
    await expect(page).toHaveURL(/\/bots\/checker$/);
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    await page.getByTestId("inspector-disclosure-routines").locator("summary").click();
    const active = page.getByTestId(`routine-card-${morning.routineId}`);
    await expect(active).toContainText("활성");
    await expect(active).not.toContainText("enabled");
    const name = await active.getByText("Morning", { exact: true }).boundingBox();
    const action = await page.getByTestId(`routine-test-run-${morning.routineId}`).boundingBox();
    if (!name || !action) throw new Error("routine card not laid out");
    expect(name.width).toBeGreaterThan(20);
    expect(name.x + name.width <= action.x || name.y + name.height <= action.y).toBe(true);
    await page.screenshot({ path: info.outputPath("routine-card.png") });
    await page.getByRole("tab", { name: "기록" }).click();
    const history = page.getByTestId("inspector-panel-history");
    await expect(history).toContainText("Morning");
    await expect(history).toContainText("멈춤");
    await expect(history).not.toContainText(/enabled|paused/);
    await page.screenshot({ path: info.outputPath("routine-history.png") });
  } finally {
    await server.stop();
  }
});
