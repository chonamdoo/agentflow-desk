import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const FIXTURE_DIR = resolve(import.meta.dirname, "../../../../design/fixtures/inline-reports/v1");

function loadFixture<T>(fileName: string): T {
  return JSON.parse(readFileSync(join(FIXTURE_DIR, fileName), "utf8")) as T;
}

function findSqliteDb(home: string): string {
  const candidates = readdirSync(home).filter(
    (name) => name.endsWith(".db") || name.endsWith(".sqlite") || name.endsWith(".sqlite3"),
  );
  if (candidates.length === 0) {
    throw new Error(`No SQLite DB found in ${home}: ${readdirSync(home).join(", ")}`);
  }
  const preferred = candidates.find((name) => name.includes("desk") || name.includes("codeden"));
  return join(home, preferred ?? candidates[0] ?? "");
}

function sqlString(value: string): string {
  return `'${value.replaceAll("'", "''")}'`;
}

function seedFixtureMessages(dbPath: string, sessionId: string) {
  const metaRaw = execFileSync(
    "sqlite3",
    [
      dbPath,
      `SELECT thread_id || '|' || turn_id || '|' || COALESCE(MAX(position), 0) FROM items WHERE session_id = ${sqlString(sessionId)};`,
    ],
    { encoding: "utf8" },
  ).trim();
  const [threadId, turnId, maxPosRaw] = metaRaw.split("|");
  if (!threadId || !turnId) {
    throw new Error(`Session ${sessionId} missing base item metadata: ${metaRaw}`);
  }
  const startPos = Number(maxPosRaw || "0") + 1;

  const f01 = loadFixture<{ wire: Record<string, unknown> }>("01-complete-report.json").wire;
  const f02 = loadFixture<{ wire: Record<string, unknown> }>("02-zero-values.json").wire;
  const f03 = loadFixture<{ wire: Record<string, unknown> }>("03-progress-boundaries.json").wire;
  const f04 = loadFixture<{ wire: Record<string, unknown> }>("04-table-limits.json").wire;
  const f07 = loadFixture<{ persistedMessage: Record<string, unknown> }>(
    "07-replay.json",
  ).persistedMessage;
  const f08 = loadFixture<{ items: Array<Record<string, unknown>> }>(
    "08-legacy-mixed-history.json",
  ).items;
  const f09 = loadFixture<{ cases: Array<{ wire: Record<string, unknown> }> }>(
    "09-unknown-version.json",
  ).cases.map((c) => c.wire);

  const items = [f01, f02, f03, f04, f07, ...f08, ...f09];
  const now = "2026-12-26T10:30:00.000Z";
  const statements = items.map((item, idx) => {
    const id = String(item.id);
    const kind = String(item.kind ?? "assistant_message");
    const status = String(item.status ?? "completed");
    const data = JSON.stringify(item);
    return `INSERT OR REPLACE INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (${sqlString(sessionId)}, ${sqlString(id)}, ${sqlString(threadId)}, ${sqlString(turnId)}, ${startPos + idx}, ${sqlString(kind)}, ${sqlString(status)}, ${sqlString(data)}, ${sqlString(now)}, ${sqlString(now)});`;
  });
  execFileSync("sqlite3", [dbPath, `BEGIN;\n${statements.join("\n")}\nCOMMIT;`], {
    encoding: "utf8",
  });
}

function makeApi(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async <T>(method: string, path: string, data?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
}

let server: E2eServer;

test.describe("Nara inline visual reports (report.v1) on real server", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (_base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
      }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("renders fixtures 01..04, 07..09 cleanly above prose with zero overflow at 320/390/1440 in light and dark modes", async ({
    page,
  }, testInfo) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const api = makeApi(page, server);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Inline reports visual e2e",
      input: { text: "REPORT_SEED_TURN" },
    });
    expect(session.status).toBe("started");

    await page.goto(`${server.url}/sessions/${session.sessionId}`);
    await expect(page.getByText("ok", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

    const dbPath = findSqliteDb(server.home);
    seedFixtureMessages(dbPath, session.sessionId);

    const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
    mkdirSync(evidenceDir, { recursive: true });

    const viewports = [
      { width: 320, height: 740, label: "320" },
      { width: 390, height: 844, label: "390" },
      { width: 1440, height: 900, label: "1440" },
    ] as const;

    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((nextTheme) => {
        window.localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
        );
      }, theme);
      await api("PATCH", "/settings", { theme }).catch(() => undefined);

      for (const vp of viewports) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto(`${server.url}/sessions/${session.sessionId}`);
        await page.evaluate((nextTheme) => {
          document.documentElement.classList.toggle("dark", nextTheme === "dark");
          document.documentElement.setAttribute("data-theme", nextTheme);
          document.documentElement.style.colorScheme = nextTheme;
        }, theme);

        const groups = page.getByTestId("nara-inline-report-group");
        await expect(groups.first()).toBeVisible({ timeout: 20_000 });
        await expect(page.getByTestId("nara-report-kpi").first()).toBeVisible();
        await expect(page.getByTestId("nara-report-comparison").first()).toBeVisible();
        await expect(page.getByTestId("nara-report-progress").first()).toBeVisible();
        await expect(page.getByTestId("nara-report-table").first()).toBeVisible();
        await expect(page.getByTestId("nara-report-fallback-table").first()).toBeVisible();

        const overflow = await page.evaluate(() => ({
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
        }));
        expect(
          overflow.scrollWidth,
          `${theme} ${vp.label}px horizontal overflow (${overflow.scrollWidth} > ${overflow.innerWidth})`,
        ).toBeLessThanOrEqual(overflow.innerWidth);

        const kpiCols = await page
          .getByTestId("nara-report-kpi")
          .first()
          .locator(".grid")
          .first()
          .evaluate(
            (el) => getComputedStyle(el).gridTemplateColumns.split(" ").filter(Boolean).length,
          );
        expect(kpiCols).toBe(2);

        const scrollAndVerify = async (locator: ReturnType<Page["locator"]>, shotName: string) => {
          await page.waitForTimeout(250);
          await expect(async () => {
            await locator.evaluate((el) => {
              el.scrollIntoView({ block: "center", behavior: "instant" });
            });
            await page.waitForTimeout(200);
            await expect(locator).toBeInViewport({ timeout: 500 });
          }).toPass({ timeout: 10_000 });
          await page.screenshot({
            path: join(evidenceDir, shotName),
            fullPage: false,
          });
        };

        const firstKpi = page.getByTestId("nara-report-kpi").first();
        await scrollAndVerify(firstKpi, `report-01-kpi-${theme}-${vp.label}.png`);

        const firstComparison = page.getByTestId("nara-report-comparison").first();
        await scrollAndVerify(firstComparison, `report-01-comparison-${theme}-${vp.label}.png`);

        const fixture03Progress = page.locator(
          '[data-testid="nara-report-progress"][data-report-block-id="item-rep-003:0"]',
        );
        await expect(fixture03Progress).toBeVisible();
        await scrollAndVerify(fixture03Progress, `report-03-progress-${theme}-${vp.label}.png`);

        if (vp.label === "1440" || vp.label === "390") {
          const tableCard = page.locator(
            '[data-testid="nara-report-table"][data-report-block-id="item-rep-004:0"]',
          );
          await expect(tableCard).toBeVisible();
          const firstRowHeight = await tableCard
            .locator("tbody tr")
            .first()
            .evaluate((el) => el.getBoundingClientRect().height);
          expect(firstRowHeight).toBeLessThan(200);
          await scrollAndVerify(tableCard, `report-04-table-${theme}-${vp.label}.png`);
        }
      }
    }

    expect(pageErrors).toEqual([]);
  });
});
