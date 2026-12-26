import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";

const repo = "codeden-e2e/factory-demo";
const pull = `https://github.com/${repo}/pull/71`;

test("work the factory holds back shows in the inbox with its reason and opens the work item", async ({
  page,
}) => {
  let gh = "";
  const server = await startFactoryServer([], (base) => {
    gh = join(base, "gh");
    mkdirSync(gh);
    return { AFDESK_TEST_GH_BIN: join(gh, "gh") };
  });
  try {
    const git = (...args: string[]) =>
      execFileSync("git", args, { cwd: server.repo, encoding: "utf8" }).trim();
    const base = git("rev-parse", "--abbrev-ref", "HEAD");
    git("checkout", "-q", "-b", "feat-workflow");
    mkdirSync(join(server.repo, ".github", "workflows"), { recursive: true });
    writeFileSync(join(server.repo, ".github", "workflows", "ci.yml"), "name: ci\n");
    git("add", ".github");
    git("-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid", "commit", "-qm", "ci");
    const head = git("rev-parse", "HEAD");
    git("checkout", "-q", base);
    const pr = JSON.stringify({
      number: 71,
      url: pull,
      state: "OPEN",
      headRefOid: head,
      baseRefName: "main",
      mergeable: "MERGEABLE",
      statusCheckRollup: [{ name: "ci", status: "IN_PROGRESS", conclusion: null }],
    });
    writeFileSync(
      join(gh, "gh"),
      `#!/bin/sh
case "$1 $2" in
  "api user") echo '{"login":"owner"}' ;;
  "pr view") echo '${pr}' ;;
  *) echo '[]' ;;
esac
`,
      { mode: 0o755 },
    );

    const headers = { authorization: `Bearer ${server.token}` };
    const project = await openFactoryProject(server, page, true);
    const api = `${server.url}/api/projects/${encodeURIComponent(project.id)}`;
    const send = async (method: "POST" | "PUT", path: string, data: object) => {
      const response = await page.request.fetch(`${api}${path}`, { method, headers, data });
      expect(response.ok(), await response.text()).toBe(true);
    };
    const boardFile = join(server.afStateDir, "board.json");
    writeFileSync(
      boardFile,
      JSON.stringify({
        ...JSON.parse(readFileSync(boardFile, "utf8")),
        runs: [],
        requests: [],
        prs: [],
      }),
    );
    await send("PUT", "/vision", { vision: "# Vision\n- Ship\n" });
    await send("PUT", "/autonomy", {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 5, maxConcurrentBuilds: 1 },
    });
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      const at = new Date().toISOString();
      const item = {
        id: "item-71",
        issue: {
          repo,
          number: 71,
          title: "Change the build",
          author: "owner",
          labels: ["af-factory"],
          created_at: Math.floor(Date.now() / 1000),
        },
        work_type: "feature",
        trust: "trusted",
        last_request_id: "req-71",
        data: {
          stage: "verifying",
          substage: "gates",
          run: "run-71",
          done_sha: head,
          pr: { number: 71, url: pull, head_sha: head },
          gates: null,
          ci_wait_since: null,
        },
      };
      db.prepare(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) VALUES (?, ?, 'verifying', 'issue:71', ?, 1, ?, ?)",
      ).run(item.id, project.id, JSON.stringify(item), at, at);
    } finally {
      db.close();
    }

    const inboxItem = async () => {
      const response = await page.request.get(`${server.url}/api/snapshot`, { headers });
      const { inbox } = (await response.json()) as {
        inbox: { id: string; kind: string; status: string; title: string; itemId: string }[];
      };
      return inbox.find((item) => item.kind === "conflict" && item.status === "open");
    };
    await expect
      .poll(async () => {
        await send("POST", "/factory/tick", {});
        return (await inboxItem())?.id;
      })
      .toBe(`factory:${project.id}:item-71`);
    const held = await inboxItem();
    for (const [lang, width, label, openPr, open] of [
      ["ko", 1440, "공장 · 확인 필요", "PR 열기", "작업 항목 열기"],
      ["en", 390, "Factory · needs you", "Open PR", "Open the work item"],
    ] as const) {
      await page.request.patch(`${server.url}/api/settings`, {
        headers,
        data: { appearance: { language: lang } },
      });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`${server.url}/inbox`);
      const card = page.getByTestId("factory-escalation");
      await expect(card).toContainText(label);
      await expect(card).toContainText(held?.title ?? "missing");
      await expect(card).toContainText(".github/workflows/ci.yml");
      await expect(card.getByRole("link", { name: openPr })).toHaveAttribute("href", pull);
      if (process.env.AF_EVIDENCE_DIR) {
        await page.screenshot({
          path: join(process.env.AF_EVIDENCE_DIR, `factory-held-${lang}-${width}.png`),
        });
      }
      await card.getByRole("link", { name: open }).click();
      await expect(page).toHaveURL(
        `${server.url}/projects/${project.id}/factory/${held?.itemId ?? "missing"}`,
      );
      await expect(page.locator("main").getByText("Change the build").first()).toBeVisible();
    }
  } finally {
    await server.stop();
  }
});

test("a second browser viewing the factory updates within 5 seconds when another browser updates the loop", async ({
  page,
  browser,
}) => {
  const server = await startFactoryServer();
  try {
    const project = await openFactoryProject(server, page);
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api/projects/${encodeURIComponent(project.id)}`;
    const workUrl = `${server.url}/projects/${project.id}?tab=work`;
    const putOk = async (path: string, data: object) => {
      const response = await page.request.put(`${api}${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
    };
    await putOk("/vision", { vision: "# Vision\n- Keep daily spend bounded\n" });
    await putOk("/autonomy", {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 25 },
    });
    const otherContext = await browser.newContext();
    try {
      const otherPage = await otherContext.newPage();
      await page.goto(workUrl);
      await expect(page.getByTestId("factory-panel")).toContainText("$0.00 / $25");

      await otherPage.goto(server.launchUrl);
      await otherPage.goto(workUrl);
      const otherPanel = otherPage.getByTestId("factory-panel");
      await expect(otherPanel).toContainText("$0.00 / $25");

      const costPath = join(server.afStateDir, "cost.json");
      writeFileSync(`${costPath}.tmp`, JSON.stringify({ usd: 12.5 }));
      renameSync(`${costPath}.tmp`, costPath);
      const tick = await page.request.post(`${api}/factory/tick`, { headers, data: {} });
      expect(tick.ok(), await tick.text()).toBe(true);

      await expect(otherPanel).toContainText("$13 / $25", { timeout: 5_000 });
    } finally {
      await otherContext.close();
    }
  } finally {
    await server.stop();
  }
});
