import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const repoRoot = resolve(import.meta.dirname, "../../../..");

function resolveSkillEvalLoopBin(): string {
  const fromEnv = process.env.AF_SKILL_EVAL_LOOP_BIN?.trim();
  if (fromEnv && existsSync(fromEnv)) {
    return fromEnv;
  }
  const serverEnv = process.env.AFDESK_SERVER_BIN?.trim();
  const sibling = serverEnv ? join(dirname(serverEnv), "af-skill-eval-loop") : undefined;
  const candidates = [
    sibling,
    join(repoRoot, "server-rs", "target", "release", "af-skill-eval-loop"),
    join(repoRoot, "server-rs", "target", "debug", "af-skill-eval-loop"),
  ].filter((p): p is string => Boolean(p));
  const found = candidates.find((candidate) => existsSync(candidate));
  if (!found) {
    throw new Error(
      "af-skill-eval-loop binary not found; build with `cargo build --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-skill-eval-loop` or set AF_SKILL_EVAL_LOOP_BIN",
    );
  }
  return found;
}

async function openHealthStudio(page: Page, server: E2eServer) {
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
  const origin = new URL(server.launchUrl).origin;
  await page.goto(`${origin}/health-studio`);
  await expect(page.getByTestId("health-studio-page")).toBeVisible();
}

test.describe("HealthStudio real server E2E", () => {
  let server: E2eServer;
  let skillEvalBin: string;

  test.beforeAll(async () => {
    skillEvalBin = resolveSkillEvalLoopBin();
    server = await startE2eServer({
      useAfStub: true,
      env: (_base, env) => ({
        ...env,
        AF_SKILL_EVAL_LOOP_BIN: skillEvalBin,
      }),
    });

    const createBotRes = await fetch(`${server.url}/api/bots`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({
        name: "Ops Audit Bot",
        slug: "ops-audit-bot",
      }),
    });
    expect(createBotRes.status).toBe(201);

    const inputsDir = join(server.home, "skill-eval-loop", "inputs");
    const baseDir = join(inputsDir, "base");
    const candDir = join(inputsDir, "cand1");
    mkdirSync(baseDir, { recursive: true });
    mkdirSync(candDir, { recursive: true });

    const benchPath = join(inputsDir, "bench.json");
    writeFileSync(
      benchPath,
      `${JSON.stringify(
        {
          schemaVersion: "skill-eval-benchmark/1",
          skillId: "ops-audit",
          cases: [
            {
              id: "ops-audit.must_include_tokens",
              kind: "content_assertion",
              required_headings: ["Workflow"],
              required_substrings: ["TOKEN_BASELINE", "TOKEN_IMPROVED"],
              signal: "output_quality_gap",
              taxonomy_class: "skill_clarity_gap",
              message: "Skill must include TOKEN_BASELINE and TOKEN_IMPROVED",
            },
          ],
        },
        null,
        2,
      )}\n`,
    );
    execFileSync(skillEvalBin, ["seal-benchmark", "--benchmark", benchPath], {
      stdio: "pipe",
    });

    writeFileSync(
      join(baseDir, "SKILL.md"),
      [
        "---",
        "name: ops-audit",
        'description: "Verify local operational audit workflows without paid model calls."',
        "license: MIT",
        "metadata:",
        '  version: "1.0.0"',
        '  author: "test"',
        "---",
        "",
        "# Ops Audit",
        "",
        "## Workflow",
        "",
        "Run local deterministic checks with TOKEN_BASELINE and verify every step has sufficient detail to satisfy length requirements.",
        "",
      ].join("\n"),
    );

    writeFileSync(
      join(candDir, "SKILL.md"),
      [
        "---",
        "name: ops-audit",
        'description: "Verify local operational audit workflows without paid model calls."',
        "license: MIT",
        "metadata:",
        '  version: "1.0.1"',
        '  author: "test"',
        "---",
        "",
        "# Ops Audit",
        "",
        "## Workflow",
        "",
        "Run local deterministic checks with TOKEN_BASELINE and TOKEN_IMPROVED and verify every step has sufficient detail to satisfy length requirements.",
        "",
      ].join("\n"),
    );
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("keeps the last tab when two selections happen before the next render", async ({ page }) => {
    await openHealthStudio(page, server);
    const base = page.url();
    await page.getByTestId("health-studio-tab-repro").evaluate((repro) => {
      const health = document.querySelector<HTMLButtonElement>(
        '[data-testid="health-studio-tab-health"]',
      );
      if (!(repro instanceof HTMLElement) || !health) throw new Error("Missing health tabs");
      repro.click();
      health.click();
    });
    await page.getByTestId("health-studio-tab-hill-climb").click();
    await expect(page).toHaveURL(`${base}?tab=hill-climb`);
    await page.goBack();
    await expect(page).toHaveURL(base);
    await expect(page.getByTestId("health-studio-bot-panel")).toBeVisible();
  });

  test("keeps the selected operations tab on reload and history navigation", async ({ page }) => {
    await openHealthStudio(page, server);
    const base = page.url();
    await page.getByTestId("health-studio-tab-repro").click();
    await expect(page).toHaveURL(`${base}?tab=repro`, { timeout: 3000 });
    await page.reload();
    await expect(page.getByTestId("oncall-repro-form")).toBeVisible();
    await page.getByTestId("health-studio-tab-hill-climb").click();
    await expect(page).toHaveURL(`${base}?tab=hill-climb`);
    await page.goBack();
    await expect(page.getByTestId("oncall-repro-form")).toBeVisible();
    await page.goForward();
    await expect(page.getByTestId("hill-climb-start-form")).toBeVisible();
    await page.getByTestId("health-studio-tab-health").click();
    await expect(page).toHaveURL(base);
    await expect(page.getByTestId("health-studio-bot-panel")).toBeVisible();
  });

  test("loads real bot health summary, creates/approves oncall repro plan, and runs real hill-climb CLI with reload persistence", async ({
    page,
  }) => {
    await openHealthStudio(page, server);

    await expect(page.getByTestId("health-studio-bot-panel")).toBeVisible();
    await expect(page.getByTestId("health-stat-total-bots")).toContainText("1");
    await expect(page.getByTestId("health-bot-list").getByText("Ops Audit Bot")).toBeVisible();

    const windowRespPromise = page.waitForResponse(
      (res) =>
        res.url().includes("/api/bots/health-summary?days=30") && res.request().method() === "GET",
    );
    await page.getByTestId("health-window-30d").click();
    const windowResp = await windowRespPromise;
    expect(windowResp.status()).toBe(200);

    await page.getByTestId("health-studio-tab-repro").click();
    await expect(page.getByTestId("oncall-repro-empty")).toBeVisible();

    await page.getByTestId("oncall-repro-title-input").fill("봇 대화 503 장애 재현");
    await page.getByTestId("oncall-repro-route-input").fill("/bots");
    await page
      .getByTestId("oncall-repro-summary-input")
      .fill("main 반영 후 /bots 요청에서 503 오류가 발생합니다.");

    const createPlanPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/oncall/repro-plan") && res.request().method() === "POST",
    );
    await page.getByTestId("oncall-repro-submit-btn").click();
    const createPlanRes = await createPlanPromise;
    expect(createPlanRes.status()).toBe(201);

    await expect(page.getByTestId("oncall-repro-detail")).toBeVisible();
    await page.getByTestId("oncall-repro-decision-reason").fill("격리 샌드박스 확인 승인");
    const decidePromise = page.waitForResponse(
      (res) =>
        res.url().includes("/api/oncall/repro-runs/") &&
        res.url().endsWith("/decision") &&
        res.request().method() === "POST",
    );
    await page.getByTestId("oncall-repro-approve-btn").click();
    const decideRes = await decidePromise;
    expect(decideRes.status()).toBe(200);
    await expect(page.getByTestId("oncall-repro-decision-summary")).toContainText("계획 승인됨");

    await page.getByTestId("health-studio-tab-hill-climb").click();
    await expect(page.getByTestId("hill-climb-empty")).toBeVisible();

    await page.getByTestId("hill-climb-skill-id-input").fill("ops-audit");
    await page.getByTestId("hill-climb-skill-path-input").fill("../etc/passwd");
    await page
      .getByTestId("hill-climb-benchmark-path-input")
      .fill("skill-eval-loop/inputs/bench.json");

    const escapePromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/bots/hill-climb-runs") && res.request().method() === "POST",
    );
    await page.getByTestId("hill-climb-submit-btn").click();
    const escapeRes = await escapePromise;
    expect(escapeRes.status()).toBe(403);
    await expect(page.getByTestId("hill-climb-start-error")).toContainText(
      "허용된 작업 폴더 바깥 경로에는 접근할 수 없습니다.",
    );
    await expect(page.getByTestId("hill-climb-start-error")).not.toContainText("path_escape");

    await page
      .getByTestId("hill-climb-skill-path-input")
      .fill("skill-eval-loop/inputs/base/SKILL.md");
    await page.getByTestId("hill-climb-advanced-options").locator("summary").click();
    await page
      .getByTestId("hill-climb-candidates-input")
      .fill("skill-eval-loop/inputs/cand1/SKILL.md");

    const runPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/bots/hill-climb-runs") && res.request().method() === "POST",
    );
    await page.getByTestId("hill-climb-submit-btn").click();
    const runRes = await runPromise;
    expect(runRes.status()).toBe(201);

    await expect(page.getByTestId("hill-climb-last-run-notice")).toBeVisible();
    await expect(page.getByTestId("hill-climb-run-list")).toBeVisible();
    await expect(page.getByTestId("hill-climb-stat-total")).toContainText("1");
    await expect(page.getByTestId("hill-climb-run-list")).toContainText("ops-audit");
    await expect(page.getByTestId("hill-climb-run-list")).toContainText("유료 호출 0회");
    await expect(page.getByTestId("hill-climb-run-list")).toContainText(
      "핀 교체: 소유자 승인 필요",
    );
    await expect(page.getByTestId("hill-climb-run-list")).toContainText("개선 통과");

    const origin = new URL(server.launchUrl).origin;
    await page.goto(`${origin}/health-studio?tab=hill-climb`);
    await expect(page.getByTestId("hill-climb-run-list")).toContainText("ops-audit");
    await expect(page.getByTestId("hill-climb-stat-total")).toContainText("1");
  });

  test("preserves direct hill-climb tab form input without remounting during snapshot hydration", async ({
    page,
  }) => {
    let holdSnapshot = false;
    let releaseSnapshot: () => void = () => {};
    let snapshotGate = new Promise<void>((resolveGate) => {
      releaseSnapshot = resolveGate;
    });
    let markSnapshotArrived: () => void = () => {};
    const snapshotArrived = new Promise<void>((resolveArrived) => {
      markSnapshotArrived = resolveArrived;
    });

    const upstream = new URL(server.url);
    let proxyOrigin = "";
    const proxy = http.createServer(async (req, res) => {
      const reqUrl = req.url ?? "/";
      if (holdSnapshot && reqUrl.startsWith("/api/snapshot")) {
        markSnapshotArrived();
        await snapshotGate;
      }
      const headers: http.IncomingHttpHeaders = { ...req.headers, host: upstream.host };
      if (typeof headers.origin === "string") {
        headers.origin = upstream.origin;
      }
      if (typeof headers.referer === "string" && proxyOrigin) {
        headers.referer = headers.referer.replace(proxyOrigin, upstream.origin);
      }
      const upstreamReq = http.request(
        {
          hostname: upstream.hostname,
          port: upstream.port,
          path: reqUrl,
          method: req.method,
          headers,
        },
        (upstreamRes) => {
          res.writeHead(upstreamRes.statusCode ?? 502, upstreamRes.headers);
          upstreamRes.pipe(res);
        },
      );
      upstreamReq.on("error", () => {
        if (!res.headersSent) res.writeHead(502);
        res.end();
      });
      req.pipe(upstreamReq);
    });

    await new Promise<void>((resolveListen) => proxy.listen(0, "127.0.0.1", resolveListen));
    proxyOrigin = `http://127.0.0.1:${(proxy.address() as AddressInfo).port}`;

    try {
      await page.goto(`${proxyOrigin}/?token=${server.token}`);
      await page.evaluate(async () => {
        await fetch("/api/setup/complete", {
          method: "POST",
          credentials: "include",
          headers: { "content-type": "application/json" },
          body: "{}",
        });
      });

      holdSnapshot = true;
      snapshotGate = new Promise<void>((resolveGate) => {
        releaseSnapshot = resolveGate;
      });

      await page.goto(`${proxyOrigin}/health-studio?tab=hill-climb`);
      const skillInput = page.getByTestId("hill-climb-skill-id-input");
      await expect(skillInput).toBeVisible();
      await snapshotArrived;
      await skillInput.fill("ops-audit-draft");
      await expect(skillInput).toHaveValue("ops-audit-draft");

      const reproResponsePromise = page.waitForResponse(
        (res) =>
          res.url().includes("/api/oncall/repro-runs") &&
          res.request().method() === "GET" &&
          res.status() === 200,
      );
      holdSnapshot = false;
      releaseSnapshot();
      await reproResponsePromise;

      await expect(skillInput).toHaveValue("ops-audit-draft");
    } finally {
      releaseSnapshot();
      proxy.closeAllConnections();
      await new Promise<void>((resolveClose) => proxy.close(() => resolveClose()));
    }
  });
});

test.describe("HealthStudio Class B off gate E2E", () => {
  let serverBOff: E2eServer;

  test.beforeAll(async () => {
    serverBOff = await startE2eServer({
      useAfStub: true,
      env: (_base, env) => ({
        ...env,
        AFDESK_B_OFF: "1",
      }),
    });
  });

  test.afterAll(async () => {
    await serverBOff?.stop();
  });

  test("renders plain Korean capability error when AFDESK_B_OFF=1 disables oncall repro", async ({
    page,
  }) => {
    const reproRequests: string[] = [];
    page.on("request", (request) => {
      if (new URL(request.url()).pathname.startsWith("/api/oncall/repro")) {
        reproRequests.push(request.url());
      }
    });
    await openHealthStudio(page, serverBOff);
    await page.getByTestId("health-studio-tab-repro").click();
    await expect(page.getByTestId("health-studio-repro-error")).toBeVisible();
    await expect(page.getByTestId("health-studio-repro-error")).toContainText("비활성화");
    await expect(page.getByTestId("health-studio-repro-error")).not.toContainText(
      "capability_unavailable",
    );
    expect(reproRequests).toEqual([]);

    const refreshRespPromise = page.waitForResponse(
      (res) =>
        res.url().includes("/api/bots/health-summary") &&
        res.request().method() === "GET" &&
        res.status() === 200,
    );
    const refreshBtn = page.getByTestId("health-studio-refresh-btn");
    await expect(refreshBtn).toBeEnabled();
    await refreshBtn.click();
    await refreshRespPromise;
    expect(reproRequests).toEqual([]);
  });
});
