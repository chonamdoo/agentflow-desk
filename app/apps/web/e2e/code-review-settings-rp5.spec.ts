import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";

function writeKitJson(repoPath: string, capabilities: string[], pinned: string[]) {
  const kitDir = join(repoPath, ".git", "agent-flow", "kit");
  mkdirSync(kitDir, { recursive: true });
  writeFileSync(
    join(kitDir, "kit.json"),
    JSON.stringify({ version: "2.6.0", capabilities, pinned_providers: pinned }),
    "utf8",
  );
}

function writeFakeProviderClis(binDir: string): { claudePath: string; codexPath: string } {
  mkdirSync(binDir, { recursive: true });
  const claudeDiscoveryResponse = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [
          {
            value: "claude-opus-4-6",
            displayName: "Claude Opus 4.6",
            supportedEffortLevels: ["low", "medium", "high"],
          },
          {
            value: "claude-sonnet-4-6",
            displayName: "Claude Sonnet 4.6",
            supportedEffortLevels: ["low", "medium", "high"],
          },
        ],
      },
    },
  });
  const claudePath = join(binDir, "claude");
  writeFileSync(
    claudePath,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then',
      "  echo '2.1.300 (Claude Code)'",
      "  exit 0",
      "fi",
      'if [ "$1" = "auth" ]; then',
      `  echo '{"loggedIn":true,"authMethod":"oauth","email":"rp5-stub@example.invalid"}'`,
      "  exit 0",
      "fi",
      "read -r _line || true",
      `printf '%s\\n' '${claudeDiscoveryResponse}'`,
      "exit 0",
      "",
    ].join("\n"),
    { mode: 0o755 },
  );

  const codexModels = [
    {
      model: "gpt-5.4",
      displayName: "GPT-5.4",
      isDefault: true,
      defaultReasoningEffort: "high",
      supportedReasoningEfforts: [
        { reasoningEffort: "low" },
        { reasoningEffort: "medium" },
        { reasoningEffort: "high" },
      ],
    },
  ];
  const codexScriptPath = join(binDir, "codex.mjs");
  writeFileSync(
    codexScriptPath,
    [
      'import { createInterface } from "node:readline";',
      "const args = process.argv.slice(2);",
      'if (args[0] === "--version") {',
      '  console.log("codex-cli 0.160.0");',
      "  process.exit(0);",
      "}",
      'if (args[0] === "login" && args[1] === "status") {',
      '  console.log("Logged in using ChatGPT");',
      "  process.exit(0);",
      "}",
      'if (args[0] !== "app-server") {',
      "  process.exit(0);",
      "}",
      `const models = ${JSON.stringify(codexModels)};`,
      "const out = (value) => console.log(JSON.stringify(value));",
      "for await (const rawLine of createInterface({ input: process.stdin })) {",
      "  const line = rawLine.trim();",
      "  if (!line) continue;",
      "  let msg;",
      "  try {",
      "    msg = JSON.parse(line);",
      "  } catch {",
      "    continue;",
      "  }",
      '  if (!msg || typeof msg !== "object" || Array.isArray(msg)) continue;',
      '  const method = typeof msg.method === "string" ? msg.method : "";',
      "  const id = msg.id;",
      '  const hasId = (typeof id === "number" && Number.isFinite(id)) || typeof id === "string";',
      '  if (!hasId || method === "initialized" || method.startsWith("notifications/")) continue;',
      '  if (method === "initialize") {',
      "    out({ id, result: {} });",
      '  } else if (method === "account/read") {',
      '    out({ id, result: { account: { type: "chatgpt", planType: "plus" } } });',
      '  } else if (method === "model/list") {',
      "    out({ id, result: { data: models } });",
      "    break;",
      "  } else if (method) {",
      "    out({ id, result: {} });",
      "  }",
      "}",
      "",
    ].join("\n"),
    "utf8",
  );
  const codexPath = join(binDir, "codex");
  const codexCmd = [process.execPath, codexScriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(codexPath, `#!/bin/sh\nexec ${codexCmd} "$@"\n`, { mode: 0o755 });

  return { claudePath, codexPath };
}

function isolatedReviewProviderEnv(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const fakeBin = join(base, "fake-bin");
  const { claudePath, codexPath } = writeFakeProviderClis(fakeBin);
  const out: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(env)) {
    if (key.toLowerCase() === "path" || key === "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY") {
      continue;
    }
    out[key] = value;
  }
  return {
    ...out,
    PATH: [fakeBin, "/usr/bin", "/bin"].join(":"),
    AFDESK_ISOLATED_BIN_DIR: fakeBin,
    AFDESK_TEST_PROVIDER_BIN: claudePath,
    AFDESK_TEST_DISCOVERY_BIN_CLAUDE: claudePath,
    AFDESK_TEST_DISCOVERY_BIN_CODEX: codexPath,
    AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
  };
}

function makeSecondRepo(parentDir: string, name: string): string {
  const repo = join(parentDir, name);
  const git = (...args: string[]) => execFileSync("git", args, { cwd: repo, stdio: "ignore" });
  execFileSync("git", ["init", "-q", "-b", "main", repo], { stdio: "ignore" });
  git("config", "user.email", "e2e@codeden.test");
  git("config", "user.name", "CodeDen E2E");
  writeFileSync(join(repo, "README.md"), `# ${name}\n`, "utf8");
  git("add", ".");
  const tree = execFileSync("git", ["write-tree"], { cwd: repo, encoding: "utf8" }).trim();
  const commit = execFileSync("git", ["commit-tree", tree, "-m", "init"], {
    cwd: repo,
    encoding: "utf8",
  }).trim();
  git("update-ref", "HEAD", commit);
  return repo;
}

test.describe("RP5 Web Code Review Settings (#960)", () => {
  test("hides code-review section and makes zero review API calls when af.parallel_review is disabled", async ({
    page,
  }) => {
    const server = await startE2eServer({
      pinPath: true,
      env: isolatedReviewProviderEnv,
    });
    const reviewRequests: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes("/api/af/review/")) {
        reviewRequests.push(req.url());
      }
    });
    try {
      const headers = {
        Authorization: `Bearer ${server.token}`,
        "Content-Type": "application/json",
      };
      await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
      const snapRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
      const snap = (await snapRes.json()) as {
        capabilities?: { items?: Record<string, { state?: string; reason?: string }> };
      };
      expect(snap.capabilities?.items?.["af.parallel_review"]).toEqual({
        state: "unavailable",
        reason: "disabled",
      });

      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      await page.goto(`${server.url}/settings/code-review`, { waitUntil: "networkidle" });
      await expect(page.getByTestId("settings-shell")).toBeVisible();
      await expect(page.getByTestId("code-review-settings")).toHaveCount(0);
      await expect(page.locator('[data-section="code-review"]')).toHaveCount(0);
      expect(reviewRequests).toEqual([]);
    } finally {
      await server.stop();
    }
  });

  test("persists afdesk/9 policy across restart, verifies second device read, logs af invocation, and blocks old kit false save", async ({
    browser,
  }) => {
    const server = await startE2eServer({
      pinPath: true,
      env: isolatedReviewProviderEnv,
    });
    const outDir = process.env.RP5_E2E_OUT_DIR;
    let proxy: LoopbackProxy | undefined;
    try {
      const headers = {
        Authorization: `Bearer ${server.token}`,
        "Content-Type": "application/json",
      };
      await fetch(`${server.url}/api/setup/complete`, {
        method: "POST",
        headers,
        body: "{}",
      });

      writeKitJson(server.repo, ["afdesk/1", "afdesk/6", "afdesk/9"], ["claude", "codex"]);
      const oldKitRepo = makeSecondRepo(server.home, "legacy-kit-repo");
      writeKitJson(oldKitRepo, ["afdesk/1", "afdesk/6"], ["claude", "codex"]);

      const addNewRes = await fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers,
        body: JSON.stringify({ path: server.repo, name: "AF9 Repo" }),
      });
      expect(addNewRes.status).toBe(201);
      const newProjBody = (await addNewRes.json()) as { project?: { id: string }; id?: string };
      const newProject = { id: newProjBody.project?.id ?? newProjBody.id ?? "" };
      expect(newProject.id).not.toBe("");

      const addOldRes = await fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers,
        body: JSON.stringify({ path: oldKitRepo, name: "Legacy AF6 Repo" }),
      });
      expect(addOldRes.status).toBe(201);
      const oldProjBody = (await addOldRes.json()) as { project?: { id: string }; id?: string };
      const oldProject = { id: oldProjBody.project?.id ?? oldProjBody.id ?? "" };
      expect(oldProject.id).not.toBe("");

      const oldPutRes = await fetch(`${server.url}/api/af/review/config`, {
        method: "PUT",
        headers,
        body: JSON.stringify({
          projectId: oldProject.id,
          policy: {
            parallel: true,
            max_rounds: 2,
            slots: [
              { id: "slot-1", primary: { provider: "claude", account_id: "default" }, backups: [] },
            ],
          },
        }),
      });
      expect(oldPutRes.status).toBe(409);
      const oldPutBody = (await oldPutRes.json()) as { error?: { code?: string } };
      expect(oldPutBody.error?.code).toBe("kit_too_old");

      const parallelReviewProxy = await startLoopbackProxy({
        target: () => server.url,
        onRequest: async (ctx) => {
          if (ctx.method !== "GET" || ctx.pathname !== "/api/snapshot") return undefined;
          const resp = await ctx.forward();
          if (resp.status !== 200) return undefined;
          const json = resp.json<Record<string, unknown>>();
          const caps = (json.capabilities as { items?: Record<string, unknown> } | undefined) ?? {};
          caps.items = { ...(caps.items ?? {}), "af.parallel_review": { state: "available" } };
          json.capabilities = caps;
          return { status: resp.status, headers: resp.headers, json };
        },
      });
      proxy = parallelReviewProxy;
      const origin = parallelReviewProxy.url;

      const ctxDeviceA = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const pageA = await ctxDeviceA.newPage();

      await pageA.goto(parallelReviewProxy.rewriteUrl(server.launchUrl), {
        waitUntil: "networkidle",
      });
      await pageA.goto(`${origin}/settings/code-review`, { waitUntil: "networkidle" });
      await expect(pageA.getByTestId("code-review-settings")).toBeVisible();
      await pageA.getByTestId("code-review-project-select").selectOption(newProject.id);
      await expect(pageA.getByTestId("code-review-max-rounds-select")).toBeVisible();

      const slotCards = pageA.locator("[data-slot-id]");
      const removeBtns = pageA.getByTestId("code-review-slot-remove-btn");
      const initialSlotCount = await slotCards.count();
      expect(initialSlotCount).toBeGreaterThanOrEqual(1);
      await pageA.getByTestId("code-review-slot-add-btn").click();
      await expect(slotCards).toHaveCount(initialSlotCount + 1);
      await expect(removeBtns.first()).toBeEnabled();
      const slotIdsBefore = await slotCards.evaluateAll((els) =>
        els.map((el) => el.getAttribute("data-slot-id") ?? ""),
      );
      await removeBtns.first().click();
      await expect(slotCards).toHaveCount(initialSlotCount);
      const keptSlotIds = slotIdsBefore.slice(1);
      expect(
        await slotCards.evaluateAll((els) =>
          els.map((el) => el.getAttribute("data-slot-id") ?? ""),
        ),
      ).toEqual(keptSlotIds);
      if (initialSlotCount === 1) await expect(removeBtns.first()).toBeDisabled();
      if (outDir) {
        await pageA.getByTestId("code-review-slots-section").screenshot({
          path: join(outDir, "code-review-slot-removed-1280x800.png"),
        });
      }

      await pageA.getByTestId("code-review-parallel-switch").click();
      await pageA.getByTestId("code-review-max-rounds-select").selectOption("2");
      await pageA.getByTestId("code-review-save-btn").click();
      await expect(pageA.getByTestId("code-review-save-success")).toBeVisible();

      const stalePutRes = await fetch(`${server.url}/api/af/review/config`, {
        method: "PUT",
        headers,
        body: JSON.stringify({
          projectId: newProject.id,
          revision: "rev-1",
          policy: {
            revision: "rev-1",
            parallel: false,
            max_rounds: 3,
            slots: [
              { id: "slot-1", primary: { provider: "claude", account_id: "default" }, backups: [] },
            ],
          },
        }),
      });
      expect(stalePutRes.status).toBe(409);
      const stalePutBody = (await stalePutRes.json()) as { error?: { code?: string } };
      expect(stalePutBody.error?.code).toBe("review_revision_conflict");

      if (outDir) {
        await pageA.screenshot({ path: join(outDir, "code-review-light-1280x800.png") });
        await pageA.setViewportSize({ width: 360, height: 740 });
        const narrowOv = await pageA.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        expect(narrowOv).toBeLessThanOrEqual(0);
        await pageA.screenshot({ path: join(outDir, "code-review-light-360x740.png") });
      }

      await pageA.getByTestId("code-review-project-select").selectOption(oldProject.id);
      await expect(pageA.getByTestId("code-review-kit-locked-banner")).toBeVisible();
      await expect(pageA.getByTestId("code-review-save-btn")).toBeDisabled();
      await ctxDeviceA.close();

      const invocationsRaw = readFileSync(
        join(server.afStateDir, "af-review-invocations.jsonl"),
        "utf8",
      );
      const invocations = invocationsRaw
        .trim()
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line) as { sub: string; stdin?: string });
      expect(invocations).toHaveLength(2);
      expect(invocations[0]?.sub).toBe("set");
      const loggedPolicy = JSON.parse(invocations[0]?.stdin ?? "{}") as {
        parallel: boolean;
        max_rounds: number;
        slots: { id: string }[];
      };
      expect(loggedPolicy.slots.map((slot) => slot.id)).toEqual(keptSlotIds);
      expect(loggedPolicy.parallel).toBe(true);
      expect(loggedPolicy.max_rounds).toBe(2);
      expect(invocations[1]?.sub).toBe("set");
      const staleLoggedPolicy = JSON.parse(invocations[1]?.stdin ?? "{}") as {
        revision?: string;
      };
      expect(staleLoggedPolicy.revision).toBe("rev-1");

      await server.restart();

      const ctxDeviceB = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const pageB = await ctxDeviceB.newPage();

      await pageB.goto(parallelReviewProxy.rewriteUrl(server.launchUrl), {
        waitUntil: "networkidle",
      });
      await pageB.goto(`${origin}/settings/general`, { waitUntil: "networkidle" });
      const darkBtn = pageB.getByRole("button", { name: /^(다크|Dark)$/i });
      await darkBtn.click();
      await expect(pageB.locator("html")).toHaveClass(/\bdark\b/);

      await pageB.goto(`${origin}/settings/code-review`, { waitUntil: "networkidle" });
      await pageB.getByTestId("code-review-project-select").selectOption(newProject.id);
      await expect(pageB.getByTestId("code-review-max-rounds-select")).toHaveValue("2");
      await expect(pageB.getByTestId("code-review-parallel-switch")).toHaveAttribute(
        "aria-checked",
        "true",
      );
      await expect(pageB.getByTestId("code-review-subscription-summary")).toContainText("rev-2");

      if (outDir) {
        await pageB.screenshot({ path: join(outDir, "code-review-dark-1280x800.png") });
        await pageB.setViewportSize({ width: 360, height: 740 });
        const narrowDarkOv = await pageB.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        expect(narrowDarkOv).toBeLessThanOrEqual(0);
        await pageB.screenshot({ path: join(outDir, "code-review-dark-360x740.png") });
      }
      await ctxDeviceB.close();
    } finally {
      await proxy?.close();
      await server.stop();
    }
  });
});
