import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";

const FAKE_GH = `const [area, verb, number] = process.argv.slice(2);
const pr = (n) => ({
  number: n,
  url: "https://github.com/codeden-e2e/factory-demo/pull/" + n,
  state: "OPEN",
  headRefOid: JSON.parse(require("node:fs").readFileSync(__dirname + "/heads.json", "utf8"))[n],
  baseRefName: "main",
  mergeable: "MERGEABLE",
  statusCheckRollup: [{ name: "ci", status: "IN_PROGRESS", conclusion: null }],
});
if (area === "api" && verb === "user") console.log(JSON.stringify({ login: "owner" }));
else if (area === "issue" && verb === "view")
  console.log(
    JSON.stringify({
      number: Number(number),
      title: "Work " + number,
      body: "",
      author: { login: "owner" },
      labels: [{ name: "af-factory" }],
      state: "OPEN",
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:00:00Z",
      url: "https://github.com/codeden-e2e/factory-demo/issues/" + number,
    }),
  );
else if (area === "pr" && verb === "view") console.log(JSON.stringify(pr(Number(number))));
else console.log("[]");
`;

test("limits saved in the settings change what the factory lets through", async ({ page }) => {
  test.setTimeout(150_000);
  let ghDir = "";
  const server = await startFactoryServer([], (base) => {
    ghDir = join(base, "gh");
    mkdirSync(ghDir);
    writeFileSync(join(ghDir, "gh.cjs"), FAKE_GH);
    writeFileSync(
      join(ghDir, "gh"),
      `#!/bin/sh\nexec '${process.execPath}' '${join(ghDir, "gh.cjs")}' "$@"\n`,
      { mode: 0o755 },
    );
    return { AFDESK_TEST_GH_BIN: join(ghDir, "gh") };
  });
  try {
    const project = await openFactoryProject(server, page, true);
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api/projects/${project.id}`;
    const git = (...args: string[]) =>
      execFileSync("git", args, { cwd: server.repo, encoding: "utf8" }).trim();
    const base = git("rev-parse", "--abbrev-ref", "HEAD");
    const branch = (name: string, files: Record<string, number>) => {
      git("checkout", "-q", "-b", name);
      for (const [file, lines] of Object.entries(files)) {
        writeFileSync(
          join(server.repo, file),
          Array.from({ length: lines }, (_, i) => `export const line${i} = ${i};\n`).join(""),
        );
        git("add", file);
      }
      git("-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid", "commit", "-qm", name);
      const sha = git("rev-parse", "HEAD");
      git("checkout", "-q", base);
      return sha;
    };
    const oneFile = branch("feat-one-file", { "thirty.ts": 30 });
    const twoFiles = branch("feat-two-files", { "left.ts": 3, "right.ts": 3 });
    writeFileSync(
      join(ghDir, "heads.json"),
      JSON.stringify({ 71: oneFile, 72: oneFile, 74: twoFiles }),
    );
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
    const vision = await page.request.put(`${api}/vision`, {
      headers,
      data: { vision: "# Vision\n- Keep pull requests small\n" },
    });
    expect(vision.status(), await vision.text()).toBe(200);

    const seed = (number: number, data: Record<string, unknown>, workType = "feature") => {
      const db = new DatabaseSync(join(server.home, "agentflow.db"));
      try {
        db.exec("PRAGMA busy_timeout = 5000");
        const at = new Date().toISOString();
        const item = {
          id: `item-${number}`,
          issue: {
            repo: "codeden-e2e/factory-demo",
            number,
            title: `Work ${number}`,
            author: "owner",
            labels: ["af-factory"],
            created_at: Math.floor(Date.now() / 1000),
          },
          work_type: workType,
          trust: "trusted",
          last_request_id: `req-${number}`,
          data,
        };
        db.prepare(
          "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 1, ?, ?)",
        ).run(
          item.id,
          project.id,
          String(data.stage),
          `issue:${number}`,
          JSON.stringify(item),
          at,
          at,
        );
      } finally {
        db.close();
      }
    };
    const checking = (number: number, head: string) =>
      seed(number, {
        stage: "verifying",
        substage: "gates",
        run: `run-${number}`,
        done_sha: head,
        pr: {
          number,
          url: `https://github.com/codeden-e2e/factory-demo/pull/${number}`,
          head_sha: head,
        },
        gates: null,
        ci_wait_since: null,
      });
    const item = async (number: number) => {
      const tick = await page.request.post(`${api}/factory/tick`, { headers, data: {} });
      expect(tick.ok(), await tick.text()).toBe(true);
      const { items } = await (await page.request.get(`${api}/factory`, { headers })).json();
      const found = items.find((row: { id: string }) => row.id === `item-${number}`);
      const { stage, substage, reason } = found.item.data;
      return [stage, substage ?? reason ?? null];
    };
    const save = async (values: Record<string, string>) => {
      await page.goto(`${server.url}/projects/${project.id}?tab=work`);
      await page.getByTestId("autonomy-mode-button").click();
      const dialog = page.getByRole("dialog");
      await dialog.getByRole("button", { name: /^Software factory/ }).click();
      for (const [label, value] of Object.entries(values)) {
        await dialog.getByLabel(label, { exact: true }).fill(value);
      }
      await dialog.getByRole("button", { name: /^(Switch to|Save settings)/ }).click();
      await expect(dialog).toHaveCount(0);
      await page.reload();
      await page.getByTestId("autonomy-mode-button").click();
      for (const [label, value] of Object.entries(values)) {
        await expect(dialog.getByLabel(label, { exact: true })).toHaveValue(value);
      }
      await page.keyboard.press("Escape");
    };

    await save({
      "Daily budget (USD)": "5",
      "Per-item cap (USD)": "2",
      "Largest change (lines)": "20",
      "PRs open at most": "1",
    });
    const storedAfterSave = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    const storedLimits = storedAfterSave.projects.find(
      (p: { id: string }) => p.id === project.id,
    )?.factoryLimits;
    expect(storedLimits?.dailyBudgetUsd).toBe(5);
    expect(storedLimits?.itemBudgetUsd).toBe(2);
    expect(storedLimits?.dailyBudget?.usd).toBeUndefined();
    expect(storedLimits?.itemBudget?.usd).toBeUndefined();
    await expect(page.getByTestId("factory-panel")).toContainText(
      "up to 20 changed lines and 50 files",
    );
    checking(71, oneFile);
    await expect.poll(() => item(71)).toEqual(["held", "too_large"]);

    await save({ "Largest change (lines)": "40" });
    checking(72, oneFile);
    await expect.poll(() => item(72)).toEqual(["verifying", "ci"]);

    seed(73, {
      stage: "queued",
      request_id: "0190a1b2-c3d4-7e5f-8a9b-000000000073",
      resume_required: false,
    });
    expect(await item(73)).toEqual(["queued", null]);
    expect(await item(73)).toEqual(["queued", null]);

    await save({ "PRs open at most": "2" });
    await expect.poll(async () => (await item(73))[0]).toBe("building");

    await save({ "Largest change (lines)": "40", "Most files changed": "1" });
    checking(74, twoFiles);
    await expect.poll(() => item(74)).toEqual(["held", "too_large"]);

    const savedLimits = async () => {
      const res = await page.request.get(`${server.url}/api/snapshot`, { headers });
      const { projects } = (await res.json()) as {
        projects: { id: string; factoryLimits: Record<string, unknown> }[];
      };
      return projects.find((row) => row.id === project.id)?.factoryLimits ?? {};
    };
    const unshown = { intakeBatchLimit: 7, ciGraceSeconds: 900, mainCiWatchSeconds: 3600 };
    const written = await page.request.put(`${api}/autonomy`, {
      headers,
      data: { mode: "software_factory", limits: { ...(await savedLimits()), ...unshown } },
    });
    expect(written.ok(), await written.text()).toBe(true);
    expect(await savedLimits()).toMatchObject(unshown);
    await save({ "PRs open at most": "3" });
    expect(await savedLimits()).toMatchObject({ ...unshown, maxOpenPrs: 3 });

    seed(
      75,
      {
        stage: "held",
        reason: "ci_red",
        previous: {
          stage: "verifying",
          substage: "ci",
          run: "run-75",
          done_sha: oneFile,
          pr: {
            number: 75,
            url: "https://github.com/codeden-e2e/factory-demo/pull/75",
            head_sha: oneFile,
          },
          gates: null,
          ci_wait_since: null,
        },
      },
      "chore",
    );
    seed(76, { stage: "failed", code: "run_aborted", aborted_by_human: true });
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await expect(page.getByTestId("factory-item-why")).toHaveText("Stopped by a person");
    const lane = (name: string) =>
      page.getByTestId("pipeline-diagram").locator(`[data-lane="${name}"]`);
    await expect(lane("feature").locator('[data-node="Review feature"]')).toContainText("#71");
    await expect(lane("other").locator('[data-node="Checks"]')).toContainText("#75Chore");
    await page.getByTestId("autonomy-mode-button").click();
    await page.getByRole("dialog").getByRole("button", { name: "About Revise rounds" }).click();
    await expect(page.getByRole("tooltip")).toContainText("so this number has no effect now");

    seed(77, {
      stage: "held",
      reason: "needs_human",
      previous: {
        stage: "building",
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000000077",
        run: "run-77",
        run_confirmed_absent: false,
      },
    });
    await page.goto(`${server.url}/projects/${project.id}/factory/item-77`);
    await expect(page.getByTestId("factory-item-stage")).toContainText("Needs you");
    await expect(page.getByTestId("factory-retry")).toHaveCount(0);

    await page.goto(`${server.url}/projects/${project.id}/factory/item-71`);
    await expect(page.getByTestId("factory-item-stage")).toContainText("Needs you");
    const retryResponse = page.waitForResponse(
      (res) =>
        res.url().endsWith("/factory/items/item-71/retry") && res.request().method() === "POST",
    );
    await page.getByTestId("factory-retry").click();
    const retried = await retryResponse;
    expect(retried.status()).toBe(200);
    expect((await retried.json()).stage).toBe("verifying");
    await expect(page.getByTestId("factory-item-stage")).toContainText("Verifying");
    await expect(page.getByTestId("factory-retry")).toHaveCount(0);

    seed(78, {
      stage: "held",
      reason: "needs_human",
      previous: {
        stage: "building",
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000000078",
        run: null,
        run_confirmed_absent: true,
      },
    });
    await page.goto(`${server.url}/projects/${project.id}/factory/item-78`);
    await expect(page.getByTestId("factory-item-stage")).toContainText("Needs you");
    await expect(page.getByTestId("factory-retry")).toBeVisible();
    const rebuildResponse = page.waitForResponse(
      (res) =>
        res.url().endsWith("/factory/items/item-78/retry") && res.request().method() === "POST",
    );
    await page.getByTestId("factory-retry").click();
    const rebuilt = await rebuildResponse;
    expect(rebuilt.status()).toBe(200);
    expect((await rebuilt.json()).stage).toBe("queued");
    await expect(page.getByTestId("factory-retry")).toHaveCount(0);

    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      db.prepare("UPDATE projects SET factory_limits = ?1 WHERE id = ?2").run(
        JSON.stringify({ dailyBudget: { usd: 15 }, itemBudget: { usd: 4 } }),
        project.id,
      );
    } finally {
      db.close();
    }
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await page.getByTestId("autonomy-mode-button").click();
    const clearedDialog = page.getByRole("dialog");
    await expect(clearedDialog.getByLabel("Daily budget (USD)", { exact: true })).toHaveValue("");
    await expect(clearedDialog.getByLabel("Per-item cap (USD)", { exact: true })).toHaveValue("");
    await expect(
      clearedDialog.getByRole("button", { name: /^(Switch to|Save settings)/ }),
    ).toBeDisabled();
    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page.setViewportSize({ width: 1440, height: 900 });
      await clearedDialog
        .getByLabel("Daily budget (USD)", { exact: true })
        .scrollIntoViewIfNeeded();
      await page.evaluate(() => {
        document.documentElement.classList.remove("dark");
        document.documentElement.dataset.theme = "light";
      });
      await page.waitForTimeout(350);
      await page.screenshot({ path: join(evidenceDir, "budget-cleared-light-1440.png") });
      await page.evaluate(() => {
        document.documentElement.classList.add("dark");
        document.documentElement.dataset.theme = "dark";
      });
      await page.waitForTimeout(350);
      await page.screenshot({ path: join(evidenceDir, "budget-cleared-dark-1440.png") });
      await page.evaluate(() => {
        document.documentElement.classList.remove("dark");
        document.documentElement.dataset.theme = "light";
      });
    }
    await page.keyboard.press("Escape");

    const seededRes = await page.request.put(`${api}/autonomy`, {
      headers,
      data: {
        mode: "software_factory",
        limits: { dailyBudgetUsd: 15, dailyBudget: { usd: 15 } },
      },
    });
    expect(seededRes.status(), await seededRes.text()).toBe(200);
    await page.goto(`${server.url}/projects/${project.id}?tab=chat`);
    await page.getByTestId("autonomy-mode-button").click();
    const liveDialog = page.getByRole("dialog");
    await expect(liveDialog.getByLabel("Daily budget (USD)", { exact: true })).toHaveValue("15");
    const liveClearedRes = await page.request.put(`${api}/autonomy`, {
      headers,
      data: {
        mode: "manual",
        limits: { dailyBudget: { usd: 15 } },
      },
    });
    expect(liveClearedRes.status(), await liveClearedRes.text()).toBe(200);
    await expect(liveDialog.getByRole("button", { name: /^Software factory/ })).toBeVisible();
    await liveDialog.getByRole("button", { name: /^Software factory/ }).click();
    await expect(liveDialog.getByLabel("Daily budget (USD)", { exact: true })).toHaveValue("");
    await expect(
      liveDialog.getByRole("button", { name: /^(Switch to|Save settings)/ }),
    ).toBeDisabled();
    await page.keyboard.press("Escape");
  } finally {
    await server.stop();
  }
});
