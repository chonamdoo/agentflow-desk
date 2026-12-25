import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { requestedAfWrites } from "./support/af-calls";
import { type PageTraffic, proxyPageTraffic } from "./support/proxied-server";
import { type E2eServer, startE2eServer } from "./support/server";

interface AfInvokerCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

interface GhStubCallRecord {
  argv: string[];
}

interface ProjectHandle {
  id: string;
  name: string;
  path: string;
  repoSlug: string;
}

let server: E2eServer;
let traffic: PageTraffic;
let ghStateDir = "";
let projectA: ProjectHandle;
let projectB: ProjectHandle;

function makeTempGithubRepo(dir: string, repoSlug: string): string {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "README.md"), `# ${repoSlug}\n`, "utf8");
  execFileSync("git", ["init", "-q", "-b", "main", dir], { stdio: "ignore" });
  execFileSync("git", ["config", "user.email", "e2e@codeden.test"], {
    cwd: dir,
    stdio: "ignore",
  });
  execFileSync("git", ["config", "user.name", "CodeDen E2E"], {
    cwd: dir,
    stdio: "ignore",
  });
  execFileSync("git", ["add", "README.md"], { cwd: dir, stdio: "ignore" });
  execFileSync("git", ["commit", "-q", "-m", "init"], { cwd: dir, stdio: "ignore" });
  execFileSync("git", ["remote", "add", "origin", `https://github.com/${repoSlug}.git`], {
    cwd: dir,
    stdio: "ignore",
  });
  return realpathSync.native(dir);
}

function writeSyntheticGhStub(base: string): { ghBin: string; stateDir: string } {
  const binDir = join(base, "gh-bin");
  const stateDir = join(base, "gh-state");
  mkdirSync(binDir, { recursive: true });
  mkdirSync(stateDir, { recursive: true });

  const stubJs = join(binDir, "gh-stub.mjs");
  const stubSource = `import { appendFileSync } from "node:fs";
import { join } from "node:path";

const [, , stateDir, ...argv] = process.argv;
appendFileSync(join(stateDir, "gh-calls.jsonl"), JSON.stringify({ argv }) + "\\n");

function flag(name) {
  const idx = argv.indexOf(name);
  return idx === -1 ? undefined : argv[idx + 1];
}

function makeIssues(repoSlug, count, baseNumber) {
  const list = [];
  for (let i = count - 1; i >= 0; i -= 1) {
    const number = baseNumber + i;
    const dup = count >= 50 && (i === count - 2 || i === 1);
    const title = dup ? "로그인 화면 검토" : "Issue work item #" + number;
    list.push({
      number,
      title,
      state: "OPEN",
      url: "https://github.com/" + repoSlug + "/issues/" + number,
      labels: [{ name: number % 2 === 0 ? "bug" : "enhancement" }],
      author: { login: number % 3 === 0 ? "haneul" : "min" },
      body: "Synthetic issue body for #" + number,
      comments: [],
      createdAt: "2026-12-10T00:00:00Z",
      updatedAt: "2026-12-12T00:00:00Z",
      closedAt: null,
      stateReason: null,
    });
  }
  return list;
}

function makePrs(repoSlug, count, baseNumber) {
  const decisions = ["APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED", ""];
  const list = [];
  for (let i = count - 1; i >= 0; i -= 1) {
    const number = baseNumber + i;
    const dup = count >= 50 && (i === count - 2 || i === 1);
    const title = dup ? "로그인 화면 검토" : "Pull request change #" + number;
    const sha = ("deadbeef" + String(number).padStart(32, "0")).slice(0, 40);
    list.push({
      number,
      title,
      state: "OPEN",
      isDraft: false,
      url: "https://github.com/" + repoSlug + "/pull/" + number,
      headRefName: "feat/pr-" + number,
      baseRefName: "main",
      headRefOid: sha,
      statusCheckRollup: [
        {
          name: "ci",
          status: "COMPLETED",
          conclusion: "SUCCESS",
          detailsUrl: "https://ci.example/" + number,
        },
      ],
      author: { login: number % 2 === 0 ? "jun" : "yoon" },
      reviewDecision: decisions[number % decisions.length] ?? "",
      mergeable: "MERGEABLE",
      createdAt: "2026-12-10T00:00:00Z",
      updatedAt: "2026-12-12T00:00:00Z",
      mergedAt: null,
      closedAt: null,
    });
  }
  return list;
}

const cmd = argv.slice(0, 2).join(" ");
const repo = flag("--repo") ?? "acme/atlas-api";
const isProjectA = repo === "acme/atlas-api";

if (cmd === "api user") {
  process.stdout.write(
    JSON.stringify({
      login: "octocat",
      name: "Synthetic E2E",
      avatar_url: "https://avatars.githubusercontent.com/u/1",
      html_url: "https://github.com/octocat",
    }) + "\\n",
  );
  process.exit(0);
}

if (cmd === "issue list") {
  const items = isProjectA ? makeIssues(repo, 100, 2001) : makeIssues(repo, 12, 3001);
  process.stdout.write(JSON.stringify(items) + "\\n");
  process.exit(0);
}

if (cmd === "issue view") {
  const num = Number.parseInt(argv[2] ?? "0", 10);
  const items = isProjectA ? makeIssues(repo, 100, 2001) : makeIssues(repo, 12, 3001);
  const found = items.find((item) => item.number === num);
  if (!found) {
    process.stderr.write("HTTP 404: Not Found\\n");
    process.exit(1);
  }
  process.stdout.write(
    JSON.stringify({
      ...found,
      comments: [
        {
          databaseId: 9000 + num,
          author: { login: "octocat" },
          body: "Synthetic review note for #" + num,
          createdAt: "2026-12-13T00:00:00Z",
          url: found.url + "#issuecomment-" + (9000 + num),
        },
      ],
    }) + "\\n",
  );
  process.exit(0);
}

if (cmd === "pr list") {
  const items = isProjectA ? makePrs(repo, 100, 4001) : makePrs(repo, 8, 5001);
  process.stdout.write(JSON.stringify(items) + "\\n");
  process.exit(0);
}

if (cmd === "pr view") {
  const num = Number.parseInt(argv[2] ?? "0", 10);
  const items = isProjectA ? makePrs(repo, 100, 4001) : makePrs(repo, 8, 5001);
  const found = items.find((item) => item.number === num);
  if (!found) {
    process.stderr.write("HTTP 404: Not Found\\n");
    process.exit(1);
  }
  process.stdout.write(
    JSON.stringify({
      ...found,
      mergeStateStatus: "CLEAN",
      body: "Synthetic PR description for #" + num,
      additions: 14,
      deletions: 4,
      changedFiles: 1,
      files: [{ path: "src/app.ts", status: "MODIFIED", additions: 14, deletions: 4 }],
      reviews: [
        {
          id: "rev-" + num,
          author: { login: "reviewer" },
          authorAssociation: "MEMBER",
          state: "APPROVED",
          body: "Looks good",
          submittedAt: "2026-12-13T01:00:00Z",
          url: found.url + "#pullrequestreview-" + num,
        },
      ],
      commits: [{ oid: found.headRefOid, messageHeadline: found.title }],
    }) + "\\n",
  );
  process.exit(0);
}

process.stderr.write("synthetic gh stub forbids command: " + argv.join(" ") + "\\n");
process.exit(1);
`;
  writeFileSync(stubJs, stubSource, "utf8");

  const ghBin = join(binDir, "gh");
  const escaped = [process.execPath, stubJs, stateDir]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(ghBin, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return { ghBin, stateDir };
}

function padRun(n: number): string {
  return String(n).padStart(3, "0");
}

function buildAfBoardForProject(
  project: ProjectHandle,
  opts: { count: number; startIndex?: number; includeNoRunCard?: boolean; omitRunIds?: string[] },
) {
  const states = ["WORKING", "NEEDS_YOU", "BLOCKED", "READY_TO_MERGE"] as const;
  const startIndex = opts.startIndex ?? 1;
  const omitSet = new Set(opts.omitRunIds ?? []);
  const cards: Record<string, unknown>[] = [];
  const runs: Record<string, unknown>[] = [];
  const prs: Record<string, unknown>[] = [];

  for (let offset = 0; offset < opts.count; offset += 1) {
    const idx = startIndex + offset;
    const run = padRun(idx);
    const isDup = idx === 47 || idx === 107;
    const isCancelledRow = idx === 5;
    const cardState = isDup
      ? "NEEDS_YOU"
      : isCancelledRow
        ? "CANCELLED"
        : (states[offset % states.length] ?? "WORKING");
    const title = isDup
      ? "로그인 화면 검토"
      : idx === 12
        ? "아주 긴 작업 제목이 모바일 390px 화면에서도 가로 넘침 없이 줄바꿈되고 닫기와 실행 번호 버튼과 겹치지 않아야 합니다"
        : `작업 항목 ${run} 점검`;

    cards.push({
      key: `card:${run}`,
      origin: `card:${run}`,
      title,
      provider: "claude",
      host: "e2e-host-id",
      request_id: `req-${project.id}-${run}`,
      run,
      card_state: cardState,
    });

    if (!omitSet.has(run)) {
      runs.push({
        run,
        desired: isCancelledRow ? "aborted" : "live",
        intent_pending: false,
        origin: `card:${run}`,
        request_id: `req-${project.id}-${run}`,
        attempt: { task: "flow-task", n: 1 },
        waiting_on: "none",
        scope: { frozen: false, leaves: [] },
        cleanup: { pending: [], recovery: [] },
        lock: { held: false },
        card_state: cardState,
        worktree: join(project.path, ".worktrees", run),
      });
    }

    prs.push({
      run,
      sha: `sha${run}0000`,
      url: `https://github.com/${project.repoSlug}/pull/${800 + idx}`,
      merged: false,
    });
  }

  if (opts.includeNoRunCard) {
    cards.push({
      key: "card:norun",
      origin: "card:norun",
      title: "실행 없는 작업 항목",
      provider: "claude",
      host: "e2e-host-id",
      request_id: `req-${project.id}-norun`,
      run: null,
      card_state: "QUEUED",
    });
  }

  return {
    id: project.id,
    path: project.path,
    kit: {
      version: "0.2.0",
      digest: "sha256-e2e",
      capabilities: ["run"],
      differs_from_machine: false,
    },
    board: {
      cards,
      runs,
      prs,
      requests: [],
      scope: { grade: "A", root: project.path },
      control: { hold: null },
    },
  };
}

function seedAfBoard(omitProjectARunIds: string[] = []) {
  const snapshot = {
    schema: "af-board/1",
    host: "e2e-host-id",
    state_root: server.afStateDir,
    projects: [
      buildAfBoardForProject(projectA, {
        count: 120,
        startIndex: 1,
        includeNoRunCard: true,
        omitRunIds: omitProjectARunIds,
      }),
      buildAfBoardForProject(projectB, {
        count: 6,
        startIndex: 201,
        includeNoRunCard: false,
      }),
    ],
  };
  const tmpFile = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmpFile, JSON.stringify(snapshot), "utf8");
  renameSync(tmpFile, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

function readAfCalls(): AfInvokerCallRecord[] {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as AfInvokerCallRecord);
}

function readGhCalls(): GhStubCallRecord[] {
  const callsFile = join(ghStateDir, "gh-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as GhStubCallRecord);
}

async function openWorkPage(
  page: Page,
  projectId: string,
  viewport: { width: number; height: number } = { width: 1280, height: 800 },
  origin = new URL(server.url).origin,
) {
  await page.setViewportSize(viewport);
  await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
    waitUntil: "networkidle",
  });
  await page.goto(`${origin}/projects/${encodeURIComponent(projectId)}?tab=work`, {
    waitUntil: "networkidle",
  });
  await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
}

async function closeDialogCleanly(page: Page, dialogTestId: string) {
  const dialog = page.getByTestId(dialogTestId);
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
}

async function expectWorkPaneInert(page: Page, expectedInert: boolean) {
  await expect
    .poll(async () =>
      page.evaluate(() => {
        const scroll = document.querySelector('[data-testid="project-work-scroll"]');
        const tabs = document.querySelector('[data-testid="project-work-section-tabs"]');
        const scrollInert = scroll?.closest("[inert]") ?? null;
        const tabsInert = tabs?.closest("[inert]") ?? null;
        const scrollAriaHidden = scroll?.closest('[aria-hidden="true"]') ?? null;
        const tabsAriaHidden = tabs?.closest('[aria-hidden="true"]') ?? null;
        return {
          hasElements: Boolean(scroll && tabs),
          scrollCovered: Boolean(scrollInert && scrollAriaHidden),
          tabsCovered: Boolean(tabsInert && tabsAriaHidden),
          sameInertAncestor: Boolean(scrollInert && scrollInert === tabsInert),
        };
      }),
    )
    .toEqual({
      hasElements: true,
      scrollCovered: expectedInert,
      tabsCovered: expectedInert,
      sameInertAncestor: expectedInert,
    });
}

type DrawerCloseMethod = "topbar" | "panel-x" | "Escape";

async function closeWorkDrawer(page: Page, method: DrawerCloseMethod, narrow: boolean) {
  if (method === "topbar") {
    const btnTestId = narrow ? "project-work-drawer-topbar-close" : "project-work-drawer-toggle";
    await page.getByTestId(btnTestId).click();
    return;
  }
  if (method === "panel-x") {
    await page.getByTestId("af-run-panel-close").click();
    return;
  }
  await page.keyboard.press("Escape");
}

async function verifyTaskDetailReopenAcrossCloseMethods(
  page: Page,
  triggerTestId: string,
  opts: { narrow: boolean; expectedRunId: string; expectedTitle: string },
) {
  const trigger = page.getByTestId(triggerTestId);
  const drawer = page.getByTestId("project-work-drawer");
  const closeMethods: DrawerCloseMethod[] = ["topbar", "panel-x", "Escape"];

  await expect(trigger).toBeVisible();
  await trigger.click();
  await expect(drawer).toBeVisible();
  await expect(drawer).toHaveAttribute("data-selected-run", opts.expectedRunId);
  await expect(page.getByTestId("af-run-panel")).toContainText(`Run ${opts.expectedRunId}`);
  await expect(page.getByTestId("af-run-panel-title")).toHaveText(opts.expectedTitle);

  for (const method of closeMethods) {
    if (opts.narrow) {
      await expectWorkPaneInert(page, true);
    }
    await closeWorkDrawer(page, method, opts.narrow);
    await expect(drawer).toHaveCount(0);
    if (opts.narrow) {
      await expectWorkPaneInert(page, false);
    }
    await expect(trigger).toBeFocused();

    await trigger.click();
    await expect(drawer).toBeVisible();
    await expect(drawer).toHaveAttribute("data-selected-run", opts.expectedRunId);
    await expect(page.getByTestId("af-run-panel")).toContainText(`Run ${opts.expectedRunId}`);
  }

  await closeWorkDrawer(page, "Escape", opts.narrow);
  await expect(drawer).toHaveCount(0);
  if (opts.narrow) {
    await expectWorkPaneInert(page, false);
  }
  await expect(trigger).toBeFocused();
}

test.describe("Task detail reopen & large Issues/PRs navigation (#1191)", () => {
  test.beforeAll(async ({ browser }) => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      useAfStub: true,
      env: (base, baseEnv) => {
        const gh = writeSyntheticGhStub(base);
        ghStateDir = gh.stateDir;
        return {
          ...baseEnv,
          AFDESK_TEST_GH_BIN: gh.ghBin,
        };
      },
    });
    traffic = await proxyPageTraffic(() => server.url);

    const repoA = makeTempGithubRepo(join(server.home, "repos", "atlas-api"), "acme/atlas-api");
    const repoB = makeTempGithubRepo(join(server.home, "repos", "atlas-web"), "acme/atlas-web");

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupPage = await browser.newPage();
    try {
      const setupRes = await setupPage.request.fetch(`${server.url}/api/setup/complete`, {
        method: "POST",
        headers: authHeaders,
        data: {},
      });
      expect(setupRes.status()).toBeLessThan(300);

      const localeRes = await setupPage.request.fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { appearance: { language: "ko" } },
      });
      expect(localeRes.status()).toBeLessThan(300);

      const createA = await setupPage.request.fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: authHeaders,
        data: { source: { type: "local", path: repoA }, name: "Atlas API" },
      });
      expect(createA.status(), await createA.text()).toBe(201);
      const parsedA = (await createA.json()) as { project: { id: string; kind: string } };
      expect(parsedA.project.kind).toBe("github");
      projectA = {
        id: parsedA.project.id,
        name: "Atlas API",
        path: repoA,
        repoSlug: "acme/atlas-api",
      };

      const createB = await setupPage.request.fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: authHeaders,
        data: { source: { type: "local", path: repoB }, name: "Atlas Web" },
      });
      expect(createB.status(), await createB.text()).toBe(201);
      const parsedB = (await createB.json()) as { project: { id: string; kind: string } };
      expect(parsedB.project.kind).toBe("github");
      projectB = {
        id: parsedB.project.id,
        name: "Atlas Web",
        path: repoB,
        repoSlug: "acme/atlas-web",
      };

      seedAfBoard();

      const syncA = await setupPage.request.fetch(
        `${server.url}/api/projects/${encodeURIComponent(projectA.id)}/github/sync`,
        { method: "POST", headers: authHeaders },
      );
      expect(syncA.status(), await syncA.text()).toBe(200);

      const syncB = await setupPage.request.fetch(
        `${server.url}/api/projects/${encodeURIComponent(projectB.id)}/github/sync`,
        { method: "POST", headers: authHeaders },
      );
      expect(syncB.status(), await syncB.text()).toBe(200);
    } finally {
      await setupPage.close();
    }
  });

  test.afterAll(async () => {
    await traffic?.proxy.close();
    await server?.stop();
  });

  test("W1 & W2: title/run triggers open detail, no-run card and row action never substitute, and topbar/X/Esc clear selection for 1-click reopen with focus restoration", async ({
    page,
  }) => {
    seedAfBoard();
    await openWorkPage(page, projectA.id);

    const drawer = page.getByTestId("project-work-drawer");
    await expect(page.getByTestId("project-work-section-tabs")).toBeVisible();
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);

    await verifyTaskDetailReopenAcrossCloseMethods(page, "af-card-title-card:047", {
      narrow: false,
      expectedRunId: "047",
      expectedTitle: "로그인 화면 검토",
    });
    await verifyTaskDetailReopenAcrossCloseMethods(page, "af-card-select-run-047", {
      narrow: false,
      expectedRunId: "047",
      expectedTitle: "로그인 화면 검토",
    });

    const noRunCard = page.getByTestId("af-card-card:norun");
    const noRunTitle = page.getByTestId("af-card-title-card:norun");
    await expect(noRunTitle).toBeVisible();
    expect(await noRunTitle.evaluate((el) => el.tagName)).toBe("SPAN");
    await expect(noRunCard.locator('[data-testid^="af-card-select-run-"]')).toHaveCount(0);
    await noRunTitle.click();
    await expect(drawer).toHaveCount(0);

    const cancelledCard = page.getByTestId("af-card-card:005");
    await cancelledCard.getByTestId("af-action-restart").click();
    await expect(page.getByTestId("af-start-dialog")).toBeVisible();
    await expect(drawer).toHaveCount(0);
    await closeDialogCleanly(page, "af-start-dialog");
    await expect(drawer).toHaveCount(0);
  });

  test("R1: missing run detail retry and detail refresh issue read-only GETs with zero writes", async ({
    page,
    request,
  }) => {
    const waitForProjection = async (hasRun: boolean) => {
      await expect
        .poll(
          async () => {
            const response = await request.get(`${server.url}/api/snapshot`, {
              headers: { authorization: `Bearer ${server.token}` },
            });
            expect(response.status()).toBe(200);
            const snapshot = Snapshot.parse(await response.json());
            const project = snapshot.af?.projects.find((entry) => entry.id === projectA.id);
            return {
              card: project?.cards.some((card) => card.key === "card:047"),
              run: project?.runs.some((run) => run.run === "047"),
            };
          },
          { timeout: 15_000 },
        )
        .toEqual({ card: true, run: hasRun });
    };
    seedAfBoard(["047"]);
    await waitForProjection(false);
    await openWorkPage(page, projectA.id, undefined, traffic.proxy.origin);

    await page.getByTestId("af-task-search-input").fill("047");
    await page.getByTestId("af-card-title-card:047").click();

    const drawer = page.getByTestId("project-work-drawer");
    await expect(drawer).toBeVisible();
    await expect(page.getByTestId("af-run-detail-missing")).toBeVisible();
    await expect(page.getByTestId("af-run-detail-missing")).toContainText(
      "상세를 불러오지 못했습니다",
    );
    await expect(page.getByTestId("af-run-detail-missing")).toContainText(
      "상세 정보만 다시 조회합니다. 작업은 다시 실행하지 않습니다.",
    );
    await expect(page.getByTestId("af-run-panel")).toHaveCount(0);

    const apiWrites: string[] = [];
    const snapshotGets: string[] = [];
    page.on("request", (req) => {
      const url = req.url();
      if (!url.includes("/api/")) return;
      const method = req.method();
      if (method === "GET" && url.includes("/api/snapshot")) {
        snapshotGets.push(url);
      }
      if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        apiWrites.push(`${method} ${url}`);
      }
    });

    const afBeforeCount = readAfCalls().length;
    const ghBeforeCount = readGhCalls().length;

    const snapshotHold = Promise.withResolvers<void>();
    let heldSnapshots = 0;
    traffic.onPageRequest("/api/snapshot", async () => {
      heldSnapshots += 1;
      await snapshotHold.promise;
      return undefined;
    });
    seedAfBoard();
    await waitForProjection(true);
    await expect.poll(() => heldSnapshots).toBeGreaterThan(0);
    await expect(page.getByTestId("af-run-detail-missing")).toBeVisible();
    await expect(page.getByTestId("af-run-panel")).toHaveCount(0);
    expect(apiWrites).toEqual([]);
    await expect(page.getByTestId("af-run-detail-retry")).toBeEnabled();

    const retryResp = page.waitForResponse(
      (res) => res.request().method() === "GET" && res.url().includes("/api/snapshot"),
    );
    await page.getByTestId("af-run-detail-retry").click();
    await expect(page.getByTestId("af-run-detail-retry")).toBeDisabled();
    snapshotHold.resolve();
    expect((await retryResp).status()).toBe(200);
    expect(apiWrites).toEqual([]);
    await expect(page.getByTestId("af-run-panel")).toBeVisible();
    await expect(page.getByTestId("af-run-panel")).toContainText("Run 047");

    const beforeRefresh = snapshotGets.length;
    const refreshResp = page.waitForResponse(
      (res) => res.request().method() === "GET" && res.url().includes("/api/snapshot"),
    );
    await page.getByTestId("af-run-detail-refresh").click();
    expect((await refreshResp).status()).toBe(200);
    expect(snapshotGets.length).toBeGreaterThan(beforeRefresh);
    await expect(page.getByTestId("af-run-panel")).toContainText("Run 047");

    expect(snapshotGets.length).toBeGreaterThanOrEqual(2);
    expect(apiWrites).toEqual([]);

    const newAfWrites = requestedAfWrites(readAfCalls().slice(afBeforeCount));
    expect(newAfWrites).toEqual([]);

    const newGhWrites = readGhCalls()
      .slice(ghBeforeCount)
      .filter((call) => {
        const pair = call.argv.slice(0, 2).join(" ");
        return pair === "pr merge" || pair === "issue create";
      });
    expect(newGhWrites).toEqual([]);
  });
});
