import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import {
  assertNoStandaloneComposerContextBetweenModelAndMic,
  assertStablePlusInputToolsMenu,
  openPlusContextDialog,
} from "./support/composer-context-check";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

interface SessionUsageWire {
  sessionId: string;
  totals: {
    inputTokens: number;
    outputTokens: number;
    turns: number;
    usageStatus?: string;
    costStatus?: string;
  };
  turns: number;
  usageComplete?: boolean;
  contextUsage?: {
    model: string;
    usageStatus: "unknown" | "observed";
    usedTokens: number | null;
    remainingTokens: number | null;
    contextWindowTokens: number | null;
    usedPercent: number | null;
  };
}

function createFakeUsageProvider(baseDir: string): {
  providerBin: string;
  discoveryBin: string;
} {
  const providerScript = join(baseDir, "c37-fake-provider.mjs");
  const providerSource = [
    'import { createInterface } from "node:readline";',
    "const args = process.argv.slice(2);",
    'if (args.includes("--version") || args.includes("-v")) {',
    '  process.stdout.write("1.0.0-c37-stub\\n");',
    "  process.exit(0);",
    "}",
    'let joined = args.join(" ");',
    'const format = args.indexOf("--input-format");',
    'if (format >= 0 && args[format + 1] === "stream-json") {',
    "  const input = createInterface({ input: process.stdin, crlfDelay: Infinity });",
    "  for await (const line of input) {",
    "    joined += line;",
    "    break;",
    "  }",
    "  process.stdin.pause();",
    "}",
    'if (joined.includes("[USAGE:unknown]")) {',
    "  process.stdout.write(",
    "    JSON.stringify({",
    '      type: "result",',
    '      subtype: "success",',
    "      is_error: false,",
    '      session_id: "c37-claude-unknown",',
    '      result: "unknown usage ok",',
    '    }) + "\\n",',
    "  );",
    '} else if (joined.includes("[USAGE:zero]")) {',
    "  process.stdout.write(",
    "    JSON.stringify({",
    '      type: "result",',
    '      subtype: "success",',
    "      is_error: false,",
    '      session_id: "c37-claude-zero",',
    '      result: "zero usage ok",',
    "      total_cost_usd: 0,",
    "      usage: {",
    "        input_tokens: 0,",
    "        output_tokens: 0,",
    "        cache_read_input_tokens: 0,",
    "        cache_creation_input_tokens: 0,",
    "      },",
    '    }) + "\\n",',
    "  );",
    '} else if (joined.includes("[USAGE:cut]")) {',
    "  process.stdout.write(",
    "    JSON.stringify({",
    '      type: "assistant",',
    "      message: {",
    '        id: "msg-c37-cut",',
    '        model: "claude-opus-4-6",',
    "        usage: { input_tokens: 140000, output_tokens: 10000 },",
    "      },",
    '    }) + "\\n",',
    "  );",
    "  process.exitCode = 1;",
    '} else if (joined.includes("[USAGE:positive]")) {',
    "  const positiveUsage = {",
    "    input_tokens: 140000,",
    "    output_tokens: 10000,",
    "    cache_read_input_tokens: 0,",
    "    cache_creation_input_tokens: 0,",
    "  };",
    "  process.stdout.write(",
    "    JSON.stringify({",
    '      type: "assistant",',
    "      message: {",
    '        id: "msg-c37-positive",',
    '        model: "claude-opus-4-6",',
    "        usage: positiveUsage,",
    "      },",
    '    }) + "\\n",',
    "  );",
    "  process.stdout.write(",
    "    JSON.stringify({",
    '      type: "result",',
    '      subtype: "success",',
    "      is_error: false,",
    '      session_id: "c37-claude-positive",',
    '      result: "positive usage ok",',
    "      total_cost_usd: 0.42,",
    "      usage: positiveUsage,",
    '    }) + "\\n",',
    "  );",
    "} else {",
    '  throw new Error("missing C37 usage marker");',
    "}",
  ].join("\n");
  writeFileSync(providerScript, `${providerSource}\n`, "utf8");

  const providerBin = join(baseDir, "c37-fake-provider");
  const escaped = [process.execPath, providerScript]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(providerBin, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });

  const discoveryBin = join(baseDir, "c37-claude-discovery.sh");
  const discoveryResponse = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [
          {
            value: "claude-sonnet-4-6",
            displayName: "Claude Sonnet 4.6",
            supportedEffortLevels: ["low", "medium", "high"],
          },
          {
            value: "claude-opus-4-6",
            displayName: "Claude Opus 4.6",
            supportedEffortLevels: ["low", "medium", "high"],
          },
        ],
      },
    },
  });
  writeFileSync(
    discoveryBin,
    `#!/bin/sh\nread -r _line || true\nprintf '%s\\n' '${discoveryResponse}'\n`,
    { mode: 0o755 },
  );

  return { providerBin, discoveryBin };
}

function redactSecret(input: string, secret: string): string {
  const cleaned = secret ? input.split(secret).join("<REDACTED>") : input;
  return cleaned
    .replace(/([?&](?:token|code|secret|key)=)[^&\s"'<>]+/gi, "$1<REDACTED>")
    .replace(/Bearer\s+[A-Za-z0-9._-]+/g, "Bearer <REDACTED>");
}

async function attachFailureDiagnostics(
  page: Page,
  testInfo: TestInfo,
  secret: string,
  pageErrors: string[],
  consoleErrors: string[],
): Promise<void> {
  const shot = await page.screenshot({ fullPage: false }).catch(() => null);
  if (shot) {
    await testInfo.attach("diagnostic-screenshot", { body: shot, contentType: "image/png" });
  }
  const domState = await page
    .evaluate(async () => {
      let snapInfo: unknown = null;
      try {
        const res = await fetch("/api/snapshot", { credentials: "include" });
        const body = res.ok ? await res.json() : null;
        snapInfo = {
          status: res.status,
          projectIds: Array.isArray(body?.projects)
            ? body.projects.map((p: { id?: string }) => p.id)
            : null,
          sessionCount: Array.isArray(body?.sessions) ? body.sessions.length : null,
          keys: body && typeof body === "object" ? Object.keys(body) : null,
        };
      } catch (e) {
        snapInfo = { error: String(e) };
      }
      return {
        pathname: window.location.pathname,
        hasTextarea: Boolean(document.querySelector("[data-composer-editor]")),
        hasUnauthorized: Boolean(document.querySelector('[data-testid="unauthorized"]')),
        hasContextReading: Boolean(
          document.querySelector('[data-testid="context-window-reading"]'),
        ),
        projectLinks: Array.from(document.querySelectorAll('a[href^="/projects/"]')).map((a) =>
          a.getAttribute("href"),
        ),
        snapInfo,
        textPreview: (document.body?.textContent ?? "").trim().slice(0, 400),
      };
    })
    .catch(() => null);
  const payload = JSON.stringify(
    {
      url: redactSecret(page.url(), secret),
      pageErrors: pageErrors.map((e) => redactSecret(e, secret)),
      consoleErrors: consoleErrors.map((e) => redactSecret(e, secret)),
      domState: domState
        ? { ...domState, textPreview: redactSecret(domState.textPreview, secret) }
        : null,
    },
    null,
    2,
  );
  await testInfo.attach("diagnostic-state", {
    body: Buffer.from(payload, "utf8"),
    contentType: "application/json",
  });
  console.error(`C37_E2E_DIAG ${payload}`);
}

async function authenticateAndVerifyHydration(
  page: Page,
  uiOrigin: string,
  token: string,
  projectId: string,
): Promise<void> {
  await page.goto(`${uiOrigin}/auth/callback?token=${encodeURIComponent(token)}`, {
    waitUntil: "networkidle",
  });
  const settingsStatus = await page.evaluate(async () => {
    const res = await fetch("/api/settings", { credentials: "include" });
    return res.status;
  });
  expect(settingsStatus).toBe(200);

  await page.goto(`${uiOrigin}/`, { waitUntil: "networkidle" });
  const snapshotResp = await page.evaluate(async () => {
    const res = await fetch("/api/snapshot", { credentials: "include" });
    return { status: res.status, body: res.ok ? await res.json() : null };
  });
  expect(snapshotResp.status).toBe(200);
  const parsedSnapshot = Snapshot.safeParse(snapshotResp.body);
  if (!parsedSnapshot.success) {
    throw new Error(
      `Snapshot.parse failed on live /api/snapshot: ${JSON.stringify(parsedSnapshot.error.issues.slice(0, 5))}`,
    );
  }

  await expect(page.locator(`a[href="/projects/${projectId}"]`).first()).toBeVisible({
    timeout: 15_000,
  });
}

async function openSessionDetailsOnce(page: Page): Promise<void> {
  await expect(page.getByTestId("unauthorized")).toHaveCount(0);
  await expect(page.locator("[data-composer-editor]").first()).toBeVisible({ timeout: 15_000 });
  const reading = page.getByTestId("context-window-reading");
  if (await reading.isVisible().catch(() => false)) {
    return;
  }
  const moreBtn = page.locator('button[aria-label="More"], button[aria-label="더보기"]').first();
  await expect(moreBtn).toBeVisible({ timeout: 15_000 });
  await moreBtn.click();
  const detailsItem = page
    .locator('[role="menuitem"]', { hasText: /Session details|세션 세부 정보/i })
    .first();
  await expect(detailsItem).toBeVisible({ timeout: 5_000 });
  await detailsItem.click();
  await expect(reading).toBeVisible({ timeout: 15_000 });
}

async function waitForTurnEnd(
  page: Page,
  serverUrl: string,
  authHeaders: Record<string, string>,
  sessionId: string,
  ending: "completed" | "failed",
): Promise<void> {
  await expect
    .poll(
      async () => {
        const res = await page.request.fetch(
          `${serverUrl}/api/sessions/${encodeURIComponent(sessionId)}/snapshot`,
          { headers: authHeaders },
        );
        if (!res.ok()) {
          return "http_error";
        }
        const snap = (await res.json()) as {
          session?: { status?: string };
          turns?: Array<{ status?: string }>;
        };
        const turns = Array.isArray(snap.turns) ? snap.turns : [];
        const completed = turns.filter((t) => t.status === "completed");
        if (completed.length >= 1 && snap.session?.status === "idle") {
          return "completed";
        }
        if (turns.some((t) => t.status === "failed")) {
          return "failed";
        }
        return snap.session?.status ?? "pending";
      },
      { timeout: 25_000, intervals: [150, 250, 500] },
    )
    .toBe(ending);
}

function formatCompactTokens(tokens: number): string {
  if (tokens >= 1_000_000) {
    return `${(tokens / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  }
  if (tokens >= 1_000) {
    return `${Math.round(tokens / 1_000)}K`;
  }
  return String(tokens);
}

test.describe("real af-desk-server C37/C58 session usage unknown vs observed 0 vs positive E2E", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        const { providerBin, discoveryBin } = createFakeUsageProvider(base);
        return {
          ...env,
          AFDESK_TEST_PROVIDER_BIN: providerBin,
          AFDESK_TEST_DISCOVERY_BIN_CLAUDE: discoveryBin,
          AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
          AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("distinguishes unknown, observed 0, and observed positive usage via real provider turns and GET /api/usage/sessions/:id", async ({
    page,
  }, testInfo) => {
    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error" || msg.type() === "warning") {
        consoleErrors.push(`[${msg.type()}] ${msg.text()}`);
      }
    });

    try {
      const authHeaders = { authorization: `Bearer ${server.token}` };
      const uiOrigin = new URL(server.url).origin;

      const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
        method: "POST",
        headers: authHeaders,
        data: {},
      });
      expect(setupRes.status()).toBeLessThan(300);

      const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: authHeaders,
        data: { name: "C37 Usage Zero-SQL E2E", path: server.repo, defaultBranch: "main" },
      });
      expect(projectRes.status(), await projectRes.text()).toBe(201);
      const { project } = (await projectRes.json()) as { project: { id: string } };

      const createSessionAndRunTurn = async (
        purpose: string,
        model: string,
        promptText: string,
        ending: "completed" | "failed" = "completed",
      ): Promise<{ sessionId: string; usage: SessionUsageWire }> => {
        const res = await page.request.fetch(`${server.url}/api/sessions`, {
          method: "POST",
          headers: authHeaders,
          data: {
            projectId: project.id,
            provider: "claude",
            model,
            purpose,
            role: "agent",
            workKey: `c37:${purpose.replace(/\s+/g, "-")}`,
            autonomy: "supervised",
            cwd: server.repo,
          },
        });
        expect(res.status(), await res.text()).toBe(201);
        const payload = (await res.json()) as { session: { id: string } };
        const sessionId = payload.session.id;

        const msgRes = await page.request.fetch(
          `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/messages`,
          {
            method: "POST",
            headers: authHeaders,
            data: { text: promptText },
          },
        );
        expect(msgRes.status(), await msgRes.text()).toBeLessThan(300);

        await waitForTurnEnd(page, server.url, authHeaders, sessionId, ending);

        const usageRes = await page.request.fetch(
          `${server.url}/api/usage/sessions/${encodeURIComponent(sessionId)}`,
          { headers: authHeaders },
        );
        expect(usageRes.status(), await usageRes.text()).toBe(200);
        const usage = (await usageRes.json()) as SessionUsageWire;
        return { sessionId, usage };
      };

      const unknownRun = await createSessionAndRunTurn(
        "usage-unknown",
        "claude-sonnet-4-6",
        "[USAGE:unknown] verify unknown context state",
      );
      expect(unknownRun.usage.contextUsage?.usageStatus).toBe("unknown");
      expect(unknownRun.usage.contextUsage?.usedTokens).toBeNull();
      expect(unknownRun.usage.contextUsage?.usedPercent).toBeNull();

      const zeroRun = await createSessionAndRunTurn(
        "usage-zero",
        "claude-sonnet-4-6",
        "[USAGE:zero] verify observed zero state",
      );
      expect(zeroRun.usage.contextUsage?.usageStatus).toBe("observed");
      expect(zeroRun.usage.contextUsage?.usedTokens).toBe(0);
      expect(zeroRun.usage.contextUsage?.usedPercent).toBe(0);

      const positiveRun = await createSessionAndRunTurn(
        "usage-positive",
        "claude-opus-4-6",
        "[USAGE:positive] verify observed positive state",
      );
      expect(positiveRun.usage.contextUsage?.usageStatus).toBe("observed");
      expect(positiveRun.usage.contextUsage?.usedTokens).toBeGreaterThan(0);
      expect(positiveRun.usage.contextUsage?.usedPercent).toBeGreaterThan(0);
      expect(positiveRun.usage.totals.inputTokens).toBe(140_000);
      expect(positiveRun.usage.totals.outputTokens).toBe(10_000);

      expect(positiveRun.usage.usageComplete).toBe(true);

      const cutRun = await createSessionAndRunTurn(
        "usage-cut",
        "claude-opus-4-6",
        "[USAGE:cut] verify a turn that ends before its final usage",
        "failed",
      );
      expect(cutRun.usage.usageComplete).toBe(false);

      await page.setViewportSize({ width: 1440, height: 900 });
      await authenticateAndVerifyHydration(page, uiOrigin, server.token, project.id);

      await page.goto(`${uiOrigin}/sessions/${encodeURIComponent(unknownRun.sessionId)}`, {
        waitUntil: "networkidle",
      });
      const unknownComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(unknownComposer, "c37-unknown");
      await assertStablePlusInputToolsMenu(unknownComposer, "c37-unknown");
      const unknownComposerContext = await openPlusContextDialog(page, unknownComposer, {
        label: "c37-unknown",
      });
      expect(unknownComposerContext.source).toBe("plus_extras");
      const unknownComposerReading =
        unknownComposerContext.surface.getByTestId("context-window-reading");
      await expect(unknownComposerReading).toHaveText("— / 200K tokens");
      await expect(unknownComposerReading).toHaveAttribute("data-usage-status", "unknown");
      await unknownComposerContext.close();
      await openSessionDetailsOnce(page);
      const unknownReading = page.getByTestId("context-window-reading");
      await expect(unknownReading).toHaveText("— / 200K tokens");
      await expect(unknownReading).toHaveAttribute("data-usage-status", "unknown");
      await expect(page.getByText(/No usage yet|아직 사용량 없음/)).toBeVisible();
      await expect(page.getByTestId("details-total-tokens")).toHaveCount(0);

      await page.goto(`${uiOrigin}/sessions/${encodeURIComponent(zeroRun.sessionId)}`, {
        waitUntil: "networkidle",
      });
      const zeroComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(zeroComposer, "c37-zero");
      await assertStablePlusInputToolsMenu(zeroComposer, "c37-zero");
      const zeroComposerContext = await openPlusContextDialog(page, zeroComposer, {
        label: "c37-zero",
      });
      expect(zeroComposerContext.source).toBe("plus_extras");
      const zeroComposerReading = zeroComposerContext.surface.getByTestId("context-window-reading");
      await expect(zeroComposerReading).toHaveText("0 / 200K tokens · 0%");
      await expect(zeroComposerReading).toHaveAttribute("data-usage-status", "observed");
      await zeroComposerContext.close();
      await openSessionDetailsOnce(page);
      const zeroReading = page.getByTestId("context-window-reading");
      await expect(zeroReading).toHaveText("0 / 200K tokens · 0%");
      await expect(zeroReading).toHaveAttribute("data-usage-status", "observed");
      await expect(page.getByTestId("details-cost")).toContainText("$0.00");
      await expect(page.getByTestId("details-total-tokens")).toContainText("0 tok");

      await page.goto(`${uiOrigin}/sessions/${encodeURIComponent(positiveRun.sessionId)}`, {
        waitUntil: "networkidle",
      });
      const positiveUsed = positiveRun.usage.contextUsage?.usedTokens ?? 0;
      const positivePct = positiveRun.usage.contextUsage?.usedPercent ?? 0;
      const positiveExpected = `${formatCompactTokens(positiveUsed)} / 200K tokens · ${positivePct}%`;
      const positiveComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(positiveComposer, "c37-positive");
      await assertStablePlusInputToolsMenu(positiveComposer, "c37-positive");
      const positiveComposerContext = await openPlusContextDialog(page, positiveComposer, {
        label: "c37-positive",
      });
      expect(positiveComposerContext.source).toBe("plus_extras");
      const positiveComposerReading =
        positiveComposerContext.surface.getByTestId("context-window-reading");
      await expect(positiveComposerReading).toHaveText(positiveExpected);
      await expect(positiveComposerReading).toHaveAttribute("data-usage-status", "observed");
      await positiveComposerContext.close();
      await openSessionDetailsOnce(page);
      const positiveReading = page.getByTestId("context-window-reading");
      await expect(positiveReading).toHaveText(positiveExpected);
      await expect(positiveReading).toHaveAttribute("data-usage-status", "observed");
      await expect(page.getByTestId("details-cost")).toContainText("$0.42");
      await expect(page.getByTestId("details-total-tokens")).toHaveText(/^150k tok/);

      await page.goto(`${uiOrigin}/sessions/${encodeURIComponent(cutRun.sessionId)}`, {
        waitUntil: "networkidle",
      });
      await openSessionDetailsOnce(page);
      await expect(page.getByTestId("details-total-tokens")).toHaveText(/^(약 |~)150k tok/);

      expect(pageErrors).toEqual([]);
    } catch (err) {
      await attachFailureDiagnostics(page, testInfo, server.token, pageErrors, consoleErrors);
      throw err;
    }
  });
});
