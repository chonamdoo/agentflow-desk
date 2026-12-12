import { execFileSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  FactoryItem,
  type FactoryScorecard,
  FactorySpotCheckResponse,
  Snapshot,
} from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { httpFactoryApi } from "../src/lib/api/factory-api";
import { ApiRequestError, type Fetcher } from "../src/lib/api/http";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

function createPlaywrightFetcher(page: Page): Fetcher {
  const base = `${env("CODEDEN_E2E_URL")}/api`;
  const token = env("CODEDEN_E2E_TOKEN");
  async function request(method: string, path: string, body?: unknown, contentType?: string) {
    return page.request.fetch(`${base}${path}`, {
      method,
      headers: {
        authorization: `Bearer ${token}`,
        ...(contentType ? { "content-type": contentType } : {}),
      },
      data: body,
    });
  }
  async function call<T>(
    method: string,
    path: string,
    body?: unknown,
    parse?: (v: unknown) => T,
  ): Promise<T> {
    const res = await request(method, path, body);
    if (!res.ok()) {
      const text = await res.text().catch(() => "");
      throw new ApiRequestError(
        res.status(),
        "http_error",
        `${method} ${path} failed (${res.status()}): ${text}`,
      );
    }
    if (res.status() === 204) return undefined as T;
    const json: unknown = await res.json();
    return parse ? parse(json) : (json as T);
  }
  return {
    call,
    get: (path, parse) => call("GET", path, undefined, parse),
    post: (path, body, parse) => call("POST", path, body ?? {}, parse),
    raw: async (method, path, init) => {
      const res = await request(method, path, init?.body, init?.contentType);
      const body = await res.body();
      return new Response(new Uint8Array(body), { status: res.status() });
    },
  };
}

function runGit(cwd: string, args: string[], tsSecs?: number): string {
  const extraEnv =
    tsSecs !== undefined
      ? {
          ...process.env,
          LC_ALL: "C",
          GIT_AUTHOR_DATE: `${tsSecs} +0000`,
          GIT_COMMITTER_DATE: `${tsSecs} +0000`,
        }
      : { ...process.env, LC_ALL: "C" };
  return execFileSync("git", args, { cwd, env: extraEnv, encoding: "utf8" }).trim();
}

function makeIso(epochSecs: number): string {
  return new Date(epochSecs * 1000).toISOString().replace(/\.\d{3}Z$/, "Z");
}

function seedScorecardDb(dbPath: string, fn: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    fn(db);
  } finally {
    db.close();
  }
}

test("spot-check decisions survive a reload and reach the scorecard without filing", async ({
  page,
}) => {
  const url = env("CODEDEN_E2E_URL");
  const headers = { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` };
  const setup = await page.request.post(`${url}/api/setup/complete`, { headers, data: {} });
  expect(setup.ok()).toBe(true);
  const repo = realpathSync.native(mkdtempSync(join(tmpdir(), "af-spot-check-")));
  try {
    execFileSync("git", ["init", "-q", "-b", "main", repo]);
    const created = await page.request.post(`${url}/api/projects`, {
      headers,
      data: { name: "Spot checks", path: repo },
    });
    expect(created.status()).toBe(201);
    const { project } = (await created.json()) as { project: { id: string } };
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    const api = httpFactoryApi(createPlaywrightFetcher(page));
    const sampledAt = new Date().toISOString();
    for (const [index, provider] of ["claude", "codex", "agy", "fake"].entries()) {
      const id = `spot-${project.id}-${provider}`;
      const item = FactoryItem.parse({
        id,
        projectId: project.id,
        workKey: `issue:${index + 1}`,
        title: `Spot check ${provider}`,
        summary: "",
        source: "issue",
        area: null,
        acceptanceCriteria: [],
        score: null,
        stage: "merged",
        issue: null,
        pr: null,
        builderSessionId: null,
        builderProvider: provider,
        reviewerSessionId: null,
        reviewerProvider: null,
        reviewerNote: null,
        review: null,
        checks: [],
        attempts: 0,
        reason: null,
        note: null,
        mergeSha: null,
        revertOf: null,
        triageRequestedAt: null,
        createdAt: sampledAt,
        updatedAt: sampledAt,
        mergedAt: sampledAt,
        finishedAt: sampledAt,
        spotCheck: { state: "pending", reason: "sampled", sampledAt },
      });
      seedScorecardDb(join(env("CODEDEN_E2E_HOME"), "agentflow.db"), (db) => {
        db.prepare(
          `INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at, rev)
           VALUES (?, ?, 'merged', ?, ?, ?, ?, 1)`,
        ).run(id, project.id, item.workKey, JSON.stringify(item), sampledAt, sampledAt);
      });
      await page.setViewportSize(
        index === 1 ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      );
      await page.goto(`${url}/projects/${project.id}/factory/${id}`);
      const section = page.getByTestId("spot-check");
      const submit = page.waitForResponse(
        (res) => res.request().method() === "POST" && res.url().endsWith(`/${id}/spot-check`),
      );
      const problem = provider !== "fake";
      if (problem) {
        await section.getByRole("button", { name: "Found a problem" }).click();
        const dialog = page.getByRole("dialog", { name: "Found a problem" });
        await dialog.getByLabel("What you found").fill("Retry failed");
        const file = dialog.getByRole("switch");
        await expect(file).toBeChecked();
        await file.click();
        await expect(file).not.toBeChecked();
        await dialog.getByRole("button", { name: "Record problem" }).click();
      } else {
        await section.getByRole("button", { name: "Looks good" }).click();
      }
      const res = await submit;
      expect(res.status()).toBe(200);
      const recorded = FactorySpotCheckResponse.parse(await res.json());
      expect(recorded.issueError).toBeNull();
      expect(recorded.item.spotCheck).toMatchObject({
        state: problem ? "problem" : "looks_good",
        note: problem ? "Retry failed" : null,
        reason: "sampled",
        sampledAt,
        issue: null,
      });
      const result = problem ? "A person found a problem" : "Looks good to a person";
      await expect(section).toContainText(result);
      await page.reload();
      await expect(section).toContainText(result);
      await expect(section.getByRole("button", { name: "File issue" })).toHaveCount(problem ? 1 : 0);
      expect((await api.item(project.id, id)).item.spotCheck).toEqual(recorded.item.spotCheck);
      const score = await api.scorecard(project.id, 30);
      expect(score.builders.find((row) => row.builder?.provider === provider)).toMatchObject({
        spotChecked: 1,
        spotProblems: problem ? 1 : 0,
      });
    }
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});

test("real af-desk-server scorecard passes FactoryScorecard.parse with downtime reverts and fail-closed unknown sha", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  const failedResponses: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));
  page.on("response", (res) => {
    if (res.status() >= 400) {
      failedResponses.push(`${res.status()} ${res.url()}`);
    }
  });

  const setupRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {},
  });
  expect(setupRes.status()).toBeLessThan(300);
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));

  const tmpRoot = realpathSync.native(mkdtempSync(join(tmpdir(), "af-scorecard-e2e-")));
  const repoA = join(tmpRoot, "repo-downtime");
  const repoB = join(tmpRoot, "repo-unknown");

  try {
    const nowSecs = Math.floor(Date.now() / 1000);
    const tBase = nowSecs - 6 * 86_400;
    const tDowntimeMerge = nowSecs - 5 * 86_400;
    const tDowntimeRevert = nowSecs - 4 * 86_400;
    const tCleanMerge = nowSecs - 100;

    execFileSync("git", ["init", "-q", "-b", "main", repoA]);
    runGit(repoA, ["config", "user.name", "Scorecard Fixture"]);
    runGit(repoA, ["config", "user.email", "fixture@example.invalid"]);
    writeFileSync(join(repoA, "app.txt"), "base\n");
    runGit(repoA, ["add", "app.txt"], tBase);
    runGit(repoA, ["commit", "-m", "chore: base"], tBase);

    writeFileSync(join(repoA, "app.txt"), "downtime feature\n");
    runGit(repoA, ["add", "app.txt"], tDowntimeMerge);
    runGit(repoA, ["commit", "-m", "feat: downtime merge"], tDowntimeMerge);
    const downtimeSha = runGit(repoA, ["rev-parse", "HEAD"]);

    runGit(repoA, ["revert", "--no-edit", downtimeSha], tDowntimeRevert);

    writeFileSync(join(repoA, "clean.txt"), "clean feature\n");
    runGit(repoA, ["add", "clean.txt"], tCleanMerge);
    runGit(repoA, ["commit", "-m", "feat: clean merge"], tCleanMerge);
    const cleanSha = runGit(repoA, ["rev-parse", "HEAD"]);

    execFileSync("git", ["init", "-q", "-b", "main", repoB]);
    runGit(repoB, ["config", "user.name", "Unknown Fixture"]);
    runGit(repoB, ["config", "user.email", "fixture@example.invalid"]);
    writeFileSync(join(repoB, "b.txt"), "base\n");
    runGit(repoB, ["add", "b.txt"], tBase);
    runGit(repoB, ["commit", "-m", "chore: base b"], tBase);

    const createProj = async (name: string, path: string): Promise<string> => {
      const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/projects`, {
        method: "POST",
        headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
        data: { name, path, defaultBranch: "main" },
      });
      expect(res.status(), await res.text()).toBe(201);
      const body = (await res.json()) as { project: { id: string } };
      return body.project.id;
    };

    const projectA = await createProj("Scorecard Downtime E2E", repoA);
    const projectB = await createProj("Scorecard Unknown Sha E2E", repoB);

    const dbPath = join(env("CODEDEN_E2E_HOME"), "agentflow.db");
    seedScorecardDb(dbPath, (db) => {
      const insertItem = db.prepare(
        `INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at, rev)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      const insertEvent = db.prepare(
        `INSERT INTO factory_item_events (project_id, item_id, seq, event, at)
         VALUES (?, ?, ?, ?, ?)`,
      );
      const insertSession = db.prepare(
        `INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at, af_run)
         VALUES (?, ?, 'agent', '{"kind":"user"}', 'build', ?, ?, ?, 'full', 'completed', ?, ?, ?, ?)`,
      );
      const insertLedger = db.prepare(
        `INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, reported_cost_usd, ts, updated_at)
         VALUES (?, ?, 'th-e2e', ?, ?, ?, 'builder', 'factory', ?, ?, ?)`,
      );

      insertItem.run(
        "e2e-sc-a1",
        projectA,
        "merged",
        "issue:101",
        JSON.stringify({
          id: "e2e-sc-a1",
          work_key: "issue:101",
          stage: "merged",
          mergeSha: cleanSha,
          builderProvider: "claude",
          builderModel: "claude-sonnet-4-5",
          reviewerProvider: "codex",
          reviewerModel: "gpt-5",
          spotCheck: { state: "looks_good", note: "clean" },
        }),
        makeIso(nowSecs - 300),
        makeIso(tCleanMerge),
        1,
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a1",
        1,
        JSON.stringify({
          type: "IssueSeen",
          trusted: true,
          work_type: "feature",
          request_id: "req-a1",
        }),
        makeIso(nowSecs - 300),
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a1",
        2,
        JSON.stringify({ type: "StartAccepted", run: "run-e2e-a1" }),
        makeIso(nowSecs - 250),
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a1",
        3,
        JSON.stringify({
          type: "MergedObserved",
          sha: cleanSha,
          watch_main_ci: false,
          at: tCleanMerge,
        }),
        makeIso(tCleanMerge),
      );
      insertSession.run(
        "sess-e2e-a1",
        projectA,
        "issue:101",
        JSON.stringify({ kind: "worktree", projectId: projectA }),
        "claude",
        repoA,
        makeIso(nowSecs - 250),
        makeIso(tCleanMerge),
        "run-e2e-a1",
      );
      insertLedger.run(
        "sess-e2e-a1",
        "turn-1",
        projectA,
        "claude",
        "claude-sonnet-4-5",
        1.5,
        makeIso(nowSecs - 200),
        makeIso(nowSecs - 200),
      );

      insertItem.run(
        "e2e-sc-a2",
        projectA,
        "merged",
        "issue:102",
        JSON.stringify({
          id: "e2e-sc-a2",
          work_key: "issue:102",
          stage: "merged",
          mergeSha: downtimeSha,
          builderProvider: "claude",
          builderModel: "claude-sonnet-4-5",
          reviewerProvider: "codex",
          reviewerModel: "gpt-5",
          spotCheck: { state: "problem", note: "reverted during downtime" },
        }),
        makeIso(tDowntimeMerge - 400),
        makeIso(nowSecs),
        1,
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a2",
        1,
        JSON.stringify({
          type: "IssueSeen",
          trusted: true,
          work_type: "bug",
          request_id: "req-a2",
        }),
        makeIso(tDowntimeMerge - 400),
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a2",
        2,
        JSON.stringify({ type: "StartAccepted", run: "run-e2e-a2" }),
        makeIso(tDowntimeMerge - 300),
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a2",
        3,
        JSON.stringify({
          type: "MergedObserved",
          sha: downtimeSha,
          watch_main_ci: false,
          at: nowSecs,
        }),
        makeIso(nowSecs),
      );
      insertSession.run(
        "sess-e2e-a2",
        projectA,
        "issue:102",
        JSON.stringify({ kind: "worktree", projectId: projectA }),
        "claude",
        repoA,
        makeIso(nowSecs - 60),
        makeIso(nowSecs),
        "run-e2e-a2",
      );
      insertLedger.run(
        "sess-e2e-a2",
        "turn-1",
        projectA,
        "claude",
        "claude-sonnet-4-5",
        2.5,
        makeIso(nowSecs - 30),
        makeIso(nowSecs - 30),
      );

      insertItem.run(
        "e2e-sc-a3",
        projectA,
        "failed",
        "issue:103",
        JSON.stringify({
          id: "e2e-sc-a3",
          work_key: "issue:103",
          stage: "failed",
          builderProvider: "codex",
          reviewerProvider: "claude",
          attempts: 1,
        }),
        makeIso(nowSecs - 180),
        makeIso(nowSecs - 120),
        1,
      );
      insertEvent.run(
        projectA,
        "e2e-sc-a3",
        1,
        JSON.stringify({ type: "StartAccepted", run: "run-e2e-a3" }),
        makeIso(nowSecs - 170),
      );
      insertSession.run(
        "sess-e2e-a3",
        projectA,
        "issue:103",
        JSON.stringify({ kind: "worktree", projectId: projectA }),
        "codex",
        repoA,
        makeIso(nowSecs - 170),
        makeIso(nowSecs - 120),
        "run-e2e-a3",
      );
      insertLedger.run(
        "sess-e2e-a3",
        "turn-1",
        projectA,
        "codex",
        "gpt-5",
        0.75,
        makeIso(nowSecs - 150),
        makeIso(nowSecs - 150),
      );

      const missingSha = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
      insertItem.run(
        "e2e-sc-b1",
        projectB,
        "merged",
        "issue:201",
        JSON.stringify({
          id: "e2e-sc-b1",
          work_key: "issue:201",
          stage: "merged",
          mergeSha: missingSha,
          builderProvider: "claude",
          reviewerProvider: "codex",
        }),
        makeIso(nowSecs - 200),
        makeIso(nowSecs - 50),
        1,
      );
      insertEvent.run(
        projectB,
        "e2e-sc-b1",
        1,
        JSON.stringify({
          type: "MergedObserved",
          sha: missingSha,
          watch_main_ci: false,
          at: nowSecs - 50,
        }),
        makeIso(nowSecs - 50),
      );
    });

    const factoryApi = httpFactoryApi(createPlaywrightFetcher(page));
    const parsed30: FactoryScorecard = await factoryApi.scorecard(projectA, 30);
    const parsed7: FactoryScorecard = await factoryApi.scorecard(projectA, 7);

    for (const sc of [parsed30, parsed7]) {
      expect(sc.projectId).toBe(projectA);
      expect(sc.finished).toBe(3);
      expect(sc.builders.length).toBe(2);
      expect(sc.reviewers.length).toBe(2);
      expect(sc.pairs.length).toBe(2);

      const primaryBuilder = sc.builders.find((r) => r.builder?.provider === "claude");
      const primaryReviewer = sc.reviewers.find((r) => r.reviewer?.provider === "codex");
      const primaryPair = sc.pairs.find(
        (r) => r.builder?.provider === "claude" && r.reviewer?.provider === "codex",
      );
      for (const row of [primaryBuilder, primaryReviewer, primaryPair]) {
        expect(row).toBeDefined();
        if (!row) continue;
        expect(row.finished).toBe(2);
        expect(row.merged).toBe(2);
        expect(row.failed).toBe(0);
        expect(row.firstPass).toBe(1);
        expect(row.reverted).toBe(1);
        expect(row.reviseRounds).toBe(0);
        expect(row.medianMergeMs).not.toBeNull();
        expect(row.medianMergeMs ?? 0).toBeGreaterThan(0);
        expect(row.costUsd).toBe(4);
        expect(row.costPerMergeUsd).toBe(2);
        expect(row.spotChecked).toBe(2);
        expect(row.spotProblems).toBe(1);
      }

      const failedPair = sc.pairs.find(
        (r) => r.builder?.provider === "codex" && r.reviewer?.provider === "claude",
      );
      expect(failedPair).toBeDefined();
      if (!failedPair) continue;
      expect(failedPair.finished).toBe(1);
      expect(failedPair.failed).toBe(1);
      expect(failedPair.merged).toBe(0);
      expect(failedPair.reviseRounds).toBe(1);
      expect(failedPair.costUsd).toBe(0.75);
      expect(failedPair.costPerMergeUsd).toBeNull();
    }

    const rawResA = await page.request.fetch(
      `${env("CODEDEN_E2E_URL")}/api/projects/${projectA}/factory/scorecard?days=30`,
      { headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` } },
    );
    expect(rawResA.status()).toBe(200);
    const rawJsonA = (await rawResA.json()) as {
      firstPass: number;
      merged: number;
      reverted: number;
      scorecard: { firstPass: number };
      revertScan: { available: boolean };
      metrics: { revert_rate_14d: number | null };
    };
    expect(rawJsonA.merged).toBe(2);
    expect(rawJsonA.reverted).toBe(1);
    expect(rawJsonA.firstPass).toBe(1);
    expect(rawJsonA.scorecard.firstPass).toBe(1);
    expect(rawJsonA.revertScan.available).toBe(true);
    expect(rawJsonA.metrics.revert_rate_14d).toBe(0.5);

    const parsedB = await factoryApi.scorecard(projectB, 30);
    expect(parsedB.projectId).toBe(projectB);
    expect(parsedB.finished).toBe(1);
    expect(parsedB.builders[0]?.reverted).toBe(0);

    const rawResB = await page.request.fetch(
      `${env("CODEDEN_E2E_URL")}/api/projects/${projectB}/factory/scorecard?days=30`,
      { headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` } },
    );
    expect(rawResB.status()).toBe(200);
    const rawJsonB = (await rawResB.json()) as {
      revertScan: { available: boolean; reason: string };
      metrics: { revert_rate_14d: number | null };
    };
    expect(rawJsonB.revertScan.available).toBe(false);
    expect(rawJsonB.revertScan.reason).toBe("merge_timestamp_unknown");
    expect(rawJsonB.metrics.revert_rate_14d).toBeNull();

    const consoleErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${projectA}?tab=work`);
    const snapParsed = await page.evaluate(async () => {
      const r = await fetch("/api/snapshot", { credentials: "include" });
      return r.json();
    });
    const parsedCheck = Snapshot.safeParse(snapParsed);
    expect(
      parsedCheck.success,
      JSON.stringify(parsedCheck.success ? null : parsedCheck.error.issues),
    ).toBe(true);
    await expect(
      page.getByTestId("project-work-view"),
      `failedResponses=${JSON.stringify(failedResponses)} console=${JSON.stringify(consoleErrors)}`,
    ).toBeVisible();
    expect(pageErrors).toEqual([]);
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
});
