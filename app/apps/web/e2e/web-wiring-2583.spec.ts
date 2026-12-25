import { execFileSync } from "node:child_process";
import { chmodSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { expect, type Locator, type Page, type TestInfo, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
let projectId: string;
const OFFLINE = "Couldn't reach the server";
const LONG = "very-long-name-".repeat(12);

const loopback = () => `http://127.0.0.1:${new URL(server.url).port}`;

async function call<T>(method: string, path: string, body?: unknown, token = server.token) {
  const origin = token === server.token ? server.url : loopback();
  const res = await fetch(`${origin}/api${path}`, {
    method,
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      "content-type": "application/json",
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} ${res.status} ${text}`).toBe(true);
  return JSON.parse(text) as T;
}

function countPosts(page: Page, suffix: string) {
  const seen: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "GET" && new URL(req.url()).pathname.endsWith(suffix)) {
      seen.push(req.url());
    }
  });
  return seen;
}

async function capture(page: Page, root: Locator, info: TestInfo, name: string) {
  for (const theme of ["dark", "light"] as const) {
    await call("PATCH", "/settings", { appearance: { theme } });
    await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*\bdark\b)/);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await root.scrollIntoViewIfNeeded();
      expect(await root.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
      await page.screenshot({
        path: info.outputPath(`${name}-${theme}-${width}.png`),
        animations: "disabled",
      });
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 });
}

test.beforeAll(async () => {
  server = await startE2eServer();
  await call("POST", "/setup/complete", {});
  await call("PATCH", "/settings", { appearance: { language: "en" } });
  const created = await call<{ project: { id: string } }>("POST", "/projects", {
    name: "Wiring",
    path: server.repo,
  });
  projectId = created.project.id;
});

test.afterAll(async () => {
  await server?.stop();
});

test.beforeEach(async ({ page }) => {
  await page.goto(server.launchUrl);
});

test("changes the provider account order and keeps it after a reload", async ({ page }, info) => {
  const ids: string[] = [];
  for (const label of ["First", LONG.slice(0, 60)]) {
    const { account } = await call<{ account: { id: string } }>("POST", "/provider-accounts", {
      providerKind: "claude",
      label,
      displayAlias: label.slice(0, 14),
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
    });
    ids.push(account.id);
  }
  const order = async () => {
    const { accounts } = await call<{ accounts: { account: { id: string; priority: number } }[] }>(
      "GET",
      "/provider-accounts",
    );
    return accounts
      .map((entry) => entry.account)
      .filter((account) => ids.includes(account.id))
      .sort((a, b) => a.priority - b.priority)
      .map((account) => account.id);
  };
  const before = await order();
  const posts = countPosts(page, "/provider-accounts/reorder");
  await page.goto(`${server.url}/settings/providers`);
  const section = page.getByTestId("provider-accounts-section");
  const rows = () =>
    section
      .locator("li[data-testid^=provider-account-row-]")
      .evaluateAll((nodes) =>
        nodes.map((node) => node.getAttribute("data-testid")?.replace("provider-account-row-", "")),
      );
  await expect.poll(rows).toEqual(before);
  const down = section
    .getByTestId(`provider-account-row-${before[0]}`)
    .getByRole("button", { name: /^Move .* down$/ });

  await page.context().setOffline(true);
  await down.click();
  await expect(page.locator("[data-sonner-toast]")).toBeVisible();
  expect(await order()).toEqual(before);
  await page.context().setOffline(false);

  await down.click();
  await expect.poll(order).toEqual([...before].reverse());
  expect(posts).toHaveLength(2);
  await page.reload();
  await expect.poll(rows).toEqual([...before].reverse());
  const last = section.getByTestId(`provider-account-row-${before[0]}`);
  await capture(page, last, info, "accounts");
});

test.describe("remote MCP list", () => {
  const entry = {
    id: "remote-doc",
    name: "remote-doc",
    titleKo: "Remote doc reader",
    summaryKo: "Reads documents",
    defaultActionClasses: ["read_remote_verified"],
    requiredSecrets: [],
    configFields: [],
    expectedToolsPreview: ["read_doc"],
    tags: ["docs"],
    publisher: "Trusted Partner",
    trustTier: "verified_partner",
    category: "docs_knowledge",
    transport: "stdio",
    hostCompat: "both",
    riskTier: "read_only",
    pinnedPackage: {
      registry: "npm",
      name: "@example/remote-doc",
      exactVersion: "1.2.3",
    },
    commandTemplate: { command: "npx", args: ["-y", "@example/remote-doc@1.2.3"] },
  };
  let registry: Server;
  let fetches = 0;
  test.beforeAll(async () => {
    registry = createServer((_req, res) => {
      fetches += 1;
      res.setHeader("content-type", "application/json");
      res.end(
        JSON.stringify({
          schemaVersion: 1,
          generatedAt: "2026-12-08T00:00:00Z",
          entries: [entry, { ...entry, id: "remote-broken", summaryKo: undefined }],
        }),
      );
    });
    await new Promise<void>((done) => registry.listen(0, "127.0.0.1", done));
  });
  test.afterAll(() => {
    registry.close();
  });

  test("refuses an unlisted host and loads the list once every host is allowed", async ({
    page,
  }, info) => {
    const url = `http://127.0.0.1:${(registry.address() as AddressInfo).port}/catalog.json`;
    await call("PATCH", "/settings", { mcp: { remoteRegistryHosts: ["registry.example.com"] } });
    await page.goto(`${server.url}/agents?tab=mcp`);
    await page.getByRole("button", { name: "Load a remote list" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel("List address").fill(url);
    await dialog.getByRole("button", { name: "Load", exact: true }).click();
    await expect(dialog.getByRole("alert")).toContainText("remoteRegistryHosts");
    expect(fetches).toBe(0);
    await capture(page, dialog, info, "mcp-refused");

    await page.context().setOffline(true);
    await dialog.getByRole("button", { name: "Load", exact: true }).click();
    await expect(dialog.getByRole("alert")).toContainText(OFFLINE);
    await page.context().setOffline(false);

    await call("PATCH", "/settings", { mcp: { remoteRegistryHosts: [] } });
    await dialog.getByRole("button", { name: "Load", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(page.getByText("Remote doc reader").first()).toBeVisible();
    await expect(page.getByTestId("mcp-catalog-hidden")).toContainText("1");
    expect(fetches).toBe(1);
    await page.reload();
    await expect(page.getByText(/Showing a remote list from/)).toBeVisible();
  });
});

test("creates one incident draft and finds it after a reload", async ({ page }, info) => {
  const posts = countPosts(page, "/af/incidents/report");
  await page.goto(`${server.url}/incidents`);
  await page.getByRole("button", { name: "New draft" }).click();
  const dialog = page.getByRole("dialog");
  const save = dialog.getByRole("button", { name: "Save draft" });
  await expect(save).toBeDisabled();
  await dialog.getByLabel("Title").fill(LONG);
  await dialog.getByLabel("What happened").fill("The queue stopped after a restart");
  await page.context().setOffline(true);
  await save.click();
  await expect(dialog.getByRole("alert")).toContainText(OFFLINE);
  await page.context().setOffline(false);
  await capture(page, dialog, info, "incident");
  await save.click();
  await expect(dialog).toBeHidden();
  expect(posts).toHaveLength(2);
  const { drafts } = await call<{ drafts: { draft_id: string; title: string }[] }>(
    "GET",
    "/af/incidents",
  );
  const mine = drafts.filter((draft) => draft.title === LONG.trim());
  expect(mine).toHaveLength(1);
  await page.reload();
  await expect(page.getByTestId(`incident-item-${mine[0]?.draft_id}`)).toBeVisible();
});

test("backs up server data and restores only through the confirmed offline command", async ({
  page,
}, info) => {
  const checks = countPosts(page, "/bots/backups/restore");
  await page.goto(`${server.url}/settings/general`);
  const section = page.getByTestId("settings-bot-backups");
  const open = page.getByRole("link", { name: "Backup", exact: true });
  await expect(open).toBeVisible();
  await page.context().setOffline(true);
  await open.click();
  await expect(section.getByRole("alert")).toContainText(OFFLINE);
  await expect(section.getByText("No backups yet.")).toHaveCount(0);
  await page.context().setOffline(false);
  await expect(section.getByText("No backups yet.")).toBeVisible();
  await section.getByRole("button", { name: "Back up now" }).click();
  await expect(section.getByRole("listitem")).toHaveCount(1);
  const { backups } = await call<{ backups: { fileName: string }[] }>("GET", "/bots/backups");
  expect(backups).toHaveLength(1);
  const fileName = backups[0]?.fileName ?? "";
  await capture(page, section, info, "backups");

  await section.getByRole("button", { name: `Restore ${fileName}` }).click();
  const dialog = page.getByRole("alertdialog");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  expect(checks).toHaveLength(0);

  await section.getByRole("button", { name: `Restore ${fileName}` }).click();
  await dialog.getByRole("button", { name: "Check and show the command" }).click();
  await expect(dialog.getByTestId("backup-restore-command")).toHaveText(
    `af-desk-host host restore --backup ${fileName}`,
  );
  await expect(dialog.getByText("Nothing has been restored yet")).toBeVisible();
  expect(checks).toHaveLength(1);
  await capture(page, dialog, info, "restore");
  await dialog.getByRole("button", { name: "Close" }).click();
});

test("runs an approved on-call plan on a QA node and cleans it up", async ({ page }, info) => {
  const pair = await call<{ code: string }>("POST", "/network/mobile-pair", {
    scope: "qa:node",
    nodeId: "node-e2e",
    projectIds: [projectId],
    platforms: ["android"],
    allowLoopback: true,
  });
  const { sessionToken } = await call<{ sessionToken: string }>(
    "POST",
    "/auth/pair/exchange",
    { code: pair.code, deviceName: "node-e2e", scope: "qa:node" },
    "",
  );
  await call(
    "POST",
    "/qa-node/register",
    { simulators: [{ platform: "android", udidOrAvd: "emu-1" }] },
    sessionToken,
  );
  const plan = async (surface: string, approve: boolean) => {
    const created = await call<{ plan: { planId: string } }>("POST", "/oncall/repro-plan", {
      title: `Wiring ${surface} ${approve}`,
      incidentSummary: "HTTP 502 on /bots",
      surface,
      targetRef: "main",
      dedupeKey: `wiring-${surface}-${approve}`,
    });
    const id = created.plan.planId;
    if (approve) await call("POST", `/oncall/repro-runs/${id}/decision`, { decision: "approve" });
    return id;
  };
  const web = await plan("web", true);
  const waiting = await plan("ios", false);
  const android = await plan("android", true);
  const stored = async () => {
    const { runs } = await call<{
      runs: {
        planId: string;
        activeLease?: { attemptState: string; targetNodeId: string };
        cleanupReceipt?: object;
      }[];
    }>("GET", "/oncall/repro-runs");
    return runs.find((run) => run.planId === android);
  };
  const leases = countPosts(page, "/lease");
  const cleanups = countPosts(page, "/cleanup");

  await page.goto(`${server.url}/health-studio`);
  await page.getByTestId("health-studio-tab-repro").click();
  await page.getByTestId(`oncall-repro-item-${web}`).click();
  await expect(page.getByTestId("oncall-run-unsupported")).toBeVisible();
  await page.getByTestId(`oncall-repro-item-${waiting}`).click();
  await expect(page.getByTestId("oncall-repro-approval-box")).toBeVisible();
  await expect(page.getByTestId("oncall-run")).toHaveCount(0);

  await page.getByTestId(`oncall-repro-item-${android}`).click();
  const run = page.getByTestId("oncall-run");
  await page.context().setOffline(true);
  await run.getByRole("button", { name: "Run", exact: true }).click();
  await expect(run.getByRole("alert")).toBeVisible();
  expect((await stored())?.activeLease).toBeFalsy();
  await page.context().setOffline(false);
  await run.getByRole("button", { name: "Run", exact: true }).click();
  await expect(run.getByText("Waiting for the node")).toBeVisible();
  expect((await stored())?.activeLease).toMatchObject({
    attemptState: "queued",
    targetNodeId: "node-e2e",
  });
  expect(leases).toHaveLength(2);
  await capture(page, run, info, "oncall");

  await run.getByRole("button", { name: "Clean up" }).click();
  await page.getByRole("button", { name: "Keep it" }).click();
  expect(cleanups).toHaveLength(0);
  await run.getByRole("button", { name: "Clean up" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Clean up" }).click();
  await expect(run.getByText("Cleaned up")).toBeVisible();
  expect(cleanups).toHaveLength(1);
  expect((await stored())?.cleanupReceipt).toBeTruthy();

  const later = await plan("android", false);
  await call("POST", `/oncall/repro-runs/${later}/decision`, { decision: "approve" });
  await call("DELETE", "/network/devices");
  const { nodes } = await call<{ nodes: { nodeId: string; state: string }[] }>("GET", "/qa/nodes");
  expect(nodes).toMatchObject([{ nodeId: "node-e2e", state: "revoked" }]);
  await page.reload();
  await page.getByTestId("health-studio-tab-repro").click();
  await page.getByTestId(`oncall-repro-item-${later}`).click();
  await expect(page.getByTestId("oncall-run-no-node")).toBeVisible();
  await expect(run.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  await capture(page, run, info, "oncall-no-node");
});

test("gathers self-improvement drafts, records a review and hides one", async ({ page }, info) => {
  const report = join(server.afStateDir, "retro.json");
  const zeros = (...keys: string[]) => Object.fromEntries(keys.map((key) => [key, 0]));
  const failures = [
    "verify_failed",
    "verify_error",
    "verify_unavailable",
    "verify_incomplete",
    "verify_invalid",
    "verify_flaky",
    "review_request_changes",
    "rework_renders",
    "usd_missing",
    "effort_drift_calls",
    "duplicate_skill_reads",
    "budget_over_renders",
  ];
  const run = (id: string) => ({
    ...zeros(...failures),
    run: id,
    composition: "default",
    model_observed: "model-a",
    status: "done",
    verify_total: 1,
    calls: 2,
    known_usd: 0,
    skill_reads: 1,
  });
  writeFileSync(
    report,
    JSON.stringify({
      format: "af-retro/1",
      read_only: true,
      run: null,
      runs_analyzed: 2,
      outcomes: {
        ...zeros("aborted", "active", "blocked_events", "task_failures", "provider_errors"),
        done: 2,
      },
      verify: {
        ...zeros("failed", "error", "unavailable", "incomplete", "invalid", "flaky"),
        ...zeros("contract_broken", "test_first"),
        total: 2,
        green: 2,
        failing_gates: {},
      },
      cost: {
        ...zeros("usd", "known_usd", "usd_missing", "effort_drift_calls"),
        ...zeros("effort_unknown_calls", "model_drift_calls"),
        calls: 4,
      },
      review: {
        ...zeros("request_changes", "unavailable", "rework_renders", "ungrounded_findings"),
        ...zeros("partial_or_failed_coverage", "limit_reached", "max_request_changes_per_run"),
        total: 2,
        approve: 2,
      },
      skills: {
        ...zeros("budget_over_renders", "truncated_renders", "total_render_bytes"),
        ...zeros("total_skill_bytes", "skipped_skill_events", "partial_reads", "duplicate_reads"),
        renders: 2,
        skill_reads: 1,
        full_reads: 1,
        top_read_files: [],
      },
      runs: [run("run-1"), run("run-2")],
      recommendations: [
        {
          code: "skill_budget_trim",
          severity: "low",
          category: "skills",
          targetSurface: "skills",
          evidence: `Repeated reads ${LONG}`,
          action: "Keep the skill prompt short",
        },
      ],
    }),
  );
  const original = readFileSync(server.afBin, "utf8").replace("#!/bin/sh\n", "");
  writeFileSync(
    server.afBin,
    `#!/bin/sh\nif [ "$1" = "retro" ]; then cat '${report}'; exit 0; fi\n${original}`,
  );
  chmodSync(server.afBin, 0o755);
  type State = {
    proposals: { id: string; status: string; payload: { lastReview?: { decision: string } } }[];
  };
  const stored = () => call<State>("GET", `/projects/${projectId}/self-improvement`);
  const reviews = countPosts(page, "/review");
  const head = () =>
    execFileSync("git", ["status", "--porcelain"], { cwd: server.repo, encoding: "utf8" });
  const clean = head();

  await page.goto(`${server.url}/projects/${projectId}?tab=work`);
  const section = page.getByTestId("self-improvement");
  const open = page.getByRole("button", { name: "Settings", exact: true });
  await expect(open).toBeVisible();
  await page.context().setOffline(true);
  await open.click();
  await expect(section.getByRole("alert")).toContainText(OFFLINE);
  await page.context().setOffline(false);
  await expect(section.getByRole("button", { name: "Gather again" })).toHaveCount(0);
  await section.getByRole("switch", { name: "Gather drafts" }).click();
  await expect(section.getByText(/No drafts yet/)).toBeVisible();
  await section.getByRole("button", { name: "Gather again" }).click();
  await section.getByRole("button", { name: "Review" }).click();
  const save = section.getByRole("button", { name: "Save review" });
  await expect(save).toBeDisabled();
  const pick = async (label: string, option: string) => {
    await section.getByRole("combobox", { name: label }).click();
    await page.getByRole("option", { name: option }).click();
  };
  await pick("Decision", "Good draft");
  await expect(save).toBeDisabled();
  await pick("Which kind of part does this change?", "A: permanent core");
  await save.click();
  await expect(section.getByRole("alert")).toBeVisible();
  expect((await stored()).proposals[0]?.payload.lastReview).toBeFalsy();
  await capture(page, section, info, "improve-refused");

  await pick("Which kind of part does this change?", "B: removable helper");
  await save.click();
  await expect(section.getByText("Reviewed", { exact: true })).toBeVisible();
  expect(reviews).toHaveLength(2);
  expect((await stored()).proposals[0]?.payload.lastReview?.decision).toBe("approve_draft");
  await page.reload();
  await expect(section.getByText("Good draft")).toBeVisible();
  await section.getByRole("button", { name: "Hide" }).click();
  await expect(section.getByText("Hidden", { exact: true })).toBeVisible();
  expect((await stored()).proposals[0]?.status).toBe("dismissed");
  expect(head()).toBe(clean);
});

test("image settings list the server's engines and claim no agent tool", async ({ page }, info) => {
  const { engines } = await call<{ engines: { label: string }[] }>("GET", "/images/engines");
  await page.goto(`${server.url}/settings/images`);
  const cards = page.getByTestId("image-engines");
  for (const engine of engines) await expect(cards.getByText(engine.label).first()).toBeVisible();
  await expect(page.getByText(/Agents don't have an image tool/)).toBeVisible();
  await expect(page.getByText("generate_image")).toHaveCount(0);
  await page.getByRole("combobox", { name: "Global image engine" }).click();
  await page.getByRole("option", { name: "None (turn off)" }).click();
  await expect
    .poll(async () => {
      const settings = await call<{ imageGeneration?: { engine?: string } }>("GET", "/settings");
      return settings.imageGeneration?.engine;
    })
    .toBe("none");
  await page.getByRole("button", { name: "Generate a test image" }).click();
  await expect(page.getByTestId("image-test").getByRole("alert")).toBeVisible();
  await capture(page, cards, info, "images");
});
