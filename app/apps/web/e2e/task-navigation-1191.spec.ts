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
) {
  await page.setViewportSize(viewport);
  const origin = new URL(server.url).origin;
  await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
    waitUntil: "networkidle",
  });
  await page.goto(`${origin}/projects/${encodeURIComponent(projectId)}?tab=work`, {
    waitUntil: "networkidle",
  });
  await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
}

async function expectNoHorizontalOverflow(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} horizontal overflow`).toBeLessThanOrEqual(0);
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

  test("G2: 047 vs 107 disambiguation, IME Enter ignored, multi-hit Enter -> ArrowDown -> Enter opens 107, and empty reset", async ({
    page,
  }) => {
    seedAfBoard();
    await openWorkPage(page, projectA.id);

    const searchInput = page.getByTestId("af-task-search-input");
    const stateFilter = page.getByTestId("af-task-state-filter");
    const drawer = page.getByTestId("project-work-drawer");

    await searchInput.fill("로그인 화면 검토");
    await stateFilter.selectOption("NEEDS_YOU");
    await expect(page.getByTestId("af-task-count")).toHaveText("2 / 121");

    await searchInput.focus();
    await searchInput.evaluate((el) => {
      el.dispatchEvent(new CompositionEvent("compositionstart", { data: "검토" }));
      el.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true }),
      );
      el.dispatchEvent(new CompositionEvent("compositionend", { data: "검토" }));
    });
    await expect(drawer).toHaveCount(0);

    await searchInput.press("Enter");
    await expect(drawer).toHaveCount(0);
    await expect(page.getByTestId("af-task-search-status")).toHaveText(
      "실행 번호를 확인하고 선택하세요.",
    );
    await expect(page.getByTestId("af-card-title-card:047")).toBeFocused();

    await page.keyboard.press("ArrowDown");
    await expect(page.getByTestId("af-card-title-card:107")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(drawer).toBeVisible();
    await expect(drawer).toHaveAttribute("data-selected-run", "107");
    await expect(page.getByTestId("af-run-panel")).toContainText("Run 107");

    await page.keyboard.press("Escape");
    await expect(drawer).toHaveCount(0);
    await expect(page.getByTestId("af-card-title-card:107")).toBeFocused();

    await searchInput.fill("#907");
    await expect(page.getByTestId("af-task-count")).toHaveText("1 / 121");
    await expect(page.getByTestId("af-card-card:107")).toBeVisible();
    await expect(page.getByTestId("af-card-card:047")).toHaveCount(0);

    await searchInput.fill("047");
    await expect(page.getByTestId("af-task-count")).toHaveText("1 / 121");
    await expect(page.getByTestId("af-card-card:047")).toBeVisible();
    await expect(page.getByTestId("af-card-card:107")).toHaveCount(0);

    await searchInput.fill("no-matching-task-9999");
    await expect(page.getByTestId("af-cards-search-empty")).toBeVisible();
    await page.getByTestId("af-task-search-reset").click();
    await expect(searchInput).toHaveValue("");
    await expect(stateFilter).toHaveValue("");
    await expect(page.getByTestId("af-task-count")).toHaveText("121");
  });

  test("G1 & G4: Issues vs PRs split counts, label/assignee filters, PR title/author search, #2001/#4001 search, 50-per-page pagination, and honest synced-scope notice", async ({
    page,
  }) => {
    seedAfBoard();
    await openWorkPage(page, projectA.id);

    await expect(page.getByTestId("project-work-section-tabs")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByTestId("work-section-count-tasks")).toHaveText("121");
    await expect(page.getByTestId("github-tab-issues-count")).toHaveText("100");
    await expect(page.getByTestId("github-tab-prs-count")).toHaveText("100");
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);

    await page.getByTestId("github-tab-issues").click();
    const githubRoot = page.getByTestId("project-github");
    await expect(githubRoot).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "false",
    );
    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "false");

    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
    await expect(page.getByTestId("github-pr-row")).toHaveCount(0);
    await expect(page.getByTestId("github-page-range")).toHaveText("1–50 / 100");
    await expect(page.getByTestId("github-page-prev")).toBeDisabled();
    await expect(page.getByTestId("github-page-next")).toBeEnabled();

    const scopeNotice = page.getByTestId("github-scope-notice");
    await expect(scopeNotice).toHaveAttribute("data-truncated", "possible");
    await expect(scopeNotice).toContainText("동기화된 이슈 100건");
    await expect(scopeNotice).toContainText("동기화당 최대 100건 · 저장소 전체 건수 미확인");

    await page.getByTestId("github-page-next").click();
    await expect(page.getByTestId("github-page-range")).toHaveText("51–100 / 100");
    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
    await expect(page.getByTestId("github-page-next")).toBeDisabled();
    await page.getByTestId("github-page-prev").click();
    await expect(page.getByTestId("github-page-range")).toHaveText("1–50 / 100");

    const labelFilter = page.getByTestId("github-issue-label-filter");
    await labelFilter.selectOption("bug");
    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
    await expect(scopeNotice).toContainText("동기화된 이슈 100건 중 50건 일치");
    await expect(page.getByTestId("github-issue-row").first()).toHaveAttribute(
      "data-item-id",
      "2100",
    );

    await page.getByTestId("issue-assignee-btn-2100").click();
    const assigneeMenu = page.getByTestId("issue-assignee-menu-2100");
    await expect(assigneeMenu).toBeVisible();
    await assigneeMenu.getByRole("button", { name: "haneul" }).click();
    await expect(page.getByTestId("github-assignee-chip")).toBeVisible();
    await expect(page.getByTestId("github-assignee-chip")).toContainText("haneul");
    await expect(page.getByTestId("github-issue-row")).toHaveCount(17);
    await expect(scopeNotice).toContainText("동기화된 이슈 100건 중 17건 일치");
    const filteredIssueTexts = await page.getByTestId("github-issue-row").allTextContents();
    expect(
      filteredIssueTexts.every((text) => text.includes("haneul") && text.includes("bug")),
    ).toBe(true);

    await page.getByTestId("github-assignee-chip").click();
    await expect(page.getByTestId("github-assignee-chip")).toHaveCount(0);
    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
    await expect(scopeNotice).toContainText("동기화된 이슈 100건 중 50건 일치");

    await labelFilter.selectOption("");
    await expect(page.getByTestId("github-page-range")).toHaveText("1–50 / 100");
    await expect(scopeNotice).toContainText("동기화된 이슈 100건");

    const ghSearch = page.getByTestId("github-search-input");
    await ghSearch.fill("#2001");
    await expect(page.getByTestId("github-issue-row")).toHaveCount(1);
    await expect(page.getByTestId("github-pr-row")).toHaveCount(0);
    await expect(page.getByTestId("github-issue-row").first()).toContainText("#2001");

    await page.getByTestId("issue-detail-open-2001").click();
    await expect(page.getByTestId("issue-detail-dialog")).toBeVisible();
    await expect(page.getByTestId("issue-details")).toHaveAttribute("data-issue-number", "2001");
    await expect(
      page.getByTestId("issue-details").getByText("열림", { exact: true }),
    ).toBeVisible();
    await closeDialogCleanly(page, "issue-detail-dialog");
    await page.getByTestId("github-search-clear").click();
    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);

    await page.getByTestId("github-tab-prs").click();
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "false");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);
    await expect(page.getByTestId("github-issue-row")).toHaveCount(0);
    await expect(scopeNotice).toHaveAttribute("data-truncated", "possible");
    await expect(scopeNotice).toContainText("동기화된 PR 100건");

    await ghSearch.fill("#4001");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(1);
    await expect(page.getByTestId("github-pr-row").first()).toContainText("#4001");
    await page.getByTestId("github-pr-row").first().click();
    await expect(page.getByTestId("pr-detail-dialog")).toBeVisible();
    await expect(page.getByTestId("pr-details")).toContainText("#4001");
    await closeDialogCleanly(page, "pr-detail-dialog");

    await ghSearch.fill("Pull request change #4055");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(1);
    await expect(page.getByTestId("github-pr-row").first()).toContainText("#4055");
    await expect(page.getByTestId("github-pr-row").first()).toContainText(
      "Pull request change #4055",
    );

    await ghSearch.fill("yoon");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);
    await expect(scopeNotice).toContainText("동기화된 PR 100건 중 50건 일치");
    const yoonPrTexts = await page.getByTestId("github-pr-row").allTextContents();
    expect(yoonPrTexts.every((text) => text.includes("yoon"))).toBe(true);

    await ghSearch.fill("jun");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);
    await expect(scopeNotice).toContainText("동기화된 PR 100건 중 50건 일치");
    const junPrTexts = await page.getByTestId("github-pr-row").allTextContents();
    expect(junPrTexts.every((text) => text.includes("jun"))).toBe(true);

    await page.getByTestId("github-search-clear").click();
    await expect(page.getByTestId("github-page-range")).toHaveText("1–50 / 100");

    await ghSearch.fill("로그인 화면 검토");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(2);
    await ghSearch.focus();
    await ghSearch.press("Enter");
    await expect(page.getByTestId("pr-detail-dialog")).toHaveCount(0);
    await expect(page.getByTestId("github-keyboard-hint")).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("pr-detail-dialog")).toBeVisible();
    await closeDialogCleanly(page, "pr-detail-dialog");

    await ghSearch.fill("nonexistent-pr-99999");
    await expect(page.getByTestId("github-empty-state")).toBeVisible();
    await page.getByTestId("github-reset-filters").click();
    await expect(ghSearch).toHaveValue("");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);

    await page.getByTestId("work-section-tab-tasks").click();
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);

    const authHeaders = { authorization: `Bearer ${server.token}` };
    try {
      const enRes = await page.request.fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { appearance: { language: "en" } },
      });
      expect(enRes.status()).toBeLessThan(300);

      await page.reload({ waitUntil: "networkidle" });
      await page.getByTestId("github-tab-issues").click();
      await expect(page.getByTestId("project-github")).toBeVisible({ timeout: 15_000 });
      await expect(scopeNotice).toHaveAttribute("data-truncated", "possible");
      await expect(scopeNotice).toContainText("100 synced issues");
      await expect(scopeNotice).toContainText("up to 100/sync · repo total unknown");

      await page.getByTestId("github-issue-label-filter").selectOption("bug");
      await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
      await expect(scopeNotice).toContainText("50 matches in 100 synced issues");
      await page.getByTestId("github-issue-label-filter").selectOption("");

      await page.getByTestId("github-tab-prs").click();
      await expect(scopeNotice).toContainText("100 synced PRs");
      await expect(scopeNotice).toContainText("up to 100/sync · repo total unknown");
    } finally {
      const koRes = await page.request.fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { appearance: { language: "ko" } },
      });
      expect(koRes.status()).toBeLessThan(300);
    }
  });

  test("G1: direct ?tab=github entry lands on GitHub list without tasks and opens issue/PR details with zero writes", async ({
    page,
  }) => {
    seedAfBoard();
    await page.setViewportSize({ width: 1280, height: 800 });
    const origin = new URL(server.url).origin;
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    const apiWrites: string[] = [];
    page.on("request", (req) => {
      const url = req.url();
      if (!url.includes("/api/")) return;
      const method = req.method();
      if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        apiWrites.push(`${method} ${url}`);
      }
    });
    const afBeforeCount = readAfCalls().length;
    const ghBeforeCount = readGhCalls().length;

    await page.goto(`${origin}/projects/${encodeURIComponent(projectA.id)}?tab=github`, {
      waitUntil: "networkidle",
    });

    await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("project-work-section-tabs")).toBeVisible();
    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "false",
    );
    await expect(page.getByTestId("project-github")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("project-work-drawer-toggle")).toHaveCount(0);

    const initialScrollTop = await page
      .getByTestId("project-work-scroll")
      .evaluate((el) => el.scrollTop);
    expect(initialScrollTop).toBe(0);

    const ghSearch = page.getByTestId("github-search-input");
    await ghSearch.fill("#2001");
    await expect(page.getByTestId("github-issue-row")).toHaveCount(1);
    await page.getByTestId("issue-detail-open-2001").click();
    await expect(page.getByTestId("issue-detail-dialog")).toBeVisible();
    await expect(page.getByTestId("issue-details")).toHaveAttribute("data-issue-number", "2001");
    await closeDialogCleanly(page, "issue-detail-dialog");

    await page.getByTestId("github-tab-prs").click();
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await ghSearch.fill("#4001");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(1);
    await page.getByTestId("github-pr-row").first().click();
    await expect(page.getByTestId("pr-detail-dialog")).toBeVisible();
    await expect(page.getByTestId("pr-details")).toContainText("#4001");
    await closeDialogCleanly(page, "pr-detail-dialog");

    expect(apiWrites).toEqual([]);
    const newAfWrites = readAfCalls()
      .slice(afBeforeCount)
      .filter((call) => call.kind === "write");
    expect(newAfWrites).toEqual([]);
    const newGhWrites = readGhCalls()
      .slice(ghBeforeCount)
      .filter((call) => {
        const pair = call.argv.slice(0, 2).join(" ");
        return !["api user", "issue list", "issue view", "pr list", "pr view"].includes(pair);
      });
    expect(newGhWrites).toEqual([]);
  });

  test("G1: switching from ?tab=work&archived=true to Issues or PRs clears archived state, preserves toggle/reload/direct links/scroll, and sends zero writes", async ({
    page,
  }) => {
    seedAfBoard();
    await page.setViewportSize({ width: 1280, height: 800 });
    const origin = new URL(server.url).origin;
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    const apiWrites: string[] = [];
    page.on("request", (req) => {
      const url = req.url();
      if (!url.includes("/api/")) return;
      const method = req.method();
      if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        apiWrites.push(`${method} ${url}`);
      }
    });
    const afBeforeCount = readAfCalls().length;
    const ghBeforeCount = readGhCalls().length;

    const activeSessionTab = page.getByRole("tab", { name: /^활성 · / });
    const archivedSessionTab = page.getByRole("tab", { name: /^보관됨 · / });

    await page.goto(
      `${origin}/projects/${encodeURIComponent(projectA.id)}?tab=work&archived=true`,
      { waitUntil: "networkidle" },
    );
    await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(archivedSessionTab).toHaveAttribute("aria-selected", "true");
    expect(new URL(page.url()).searchParams.get("archived")).toBe("true");

    await page.getByTestId("github-tab-issues").click();
    await expect(page.getByTestId("project-github")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "false",
    );
    await expect(page.getByTestId("github-issue-row")).toHaveCount(50);
    await expect
      .poll(() => {
        const params = new URL(page.url()).searchParams;
        return { tab: params.get("tab"), archived: params.get("archived") };
      })
      .toEqual({ tab: "work", archived: null });

    await page.getByTestId("github-tab-prs").click();
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);
    await expect(page.getByTestId("github-issue-row")).toHaveCount(0);
    expect(new URL(page.url()).searchParams.get("archived")).toBeNull();

    await page.getByTestId("work-section-tab-tasks").click();
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);
    await expect(activeSessionTab).toHaveAttribute("aria-selected", "true");
    await expect(archivedSessionTab).toHaveAttribute("aria-selected", "false");
    expect(new URL(page.url()).searchParams.get("archived")).toBeNull();

    const workScroll = page.getByTestId("project-work-scroll");
    await workScroll.evaluate((el) => {
      el.scrollTop = 320;
      el.dispatchEvent(new Event("scroll"));
    });
    await page.getByTestId("github-tab-issues").click();
    await expect(page.getByTestId("project-github")).toBeVisible();
    await page.getByTestId("work-section-tab-tasks").click();
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect
      .poll(async () => workScroll.evaluate((el) => el.scrollTop))
      .toBeGreaterThanOrEqual(300);

    await archivedSessionTab.click();
    await expect(archivedSessionTab).toHaveAttribute("aria-selected", "true");
    await expect.poll(() => new URL(page.url()).searchParams.get("archived")).toBe("true");

    await page.getByTestId("github-tab-prs").click();
    await expect(page.getByTestId("project-github")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("github-pr-row")).toHaveCount(50);
    await expect
      .poll(() => {
        const params = new URL(page.url()).searchParams;
        return { tab: params.get("tab"), archived: params.get("archived") };
      })
      .toEqual({ tab: "work", archived: null });

    await page.getByTestId("sidebar-inbox").click();
    await expect(page).toHaveURL(new RegExp(`^${origin}/inbox$`));

    await page.goBack();
    await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("project-github")).toBeVisible();
    await expect(page.getByTestId("github-tab-prs")).toHaveAttribute("aria-selected", "true");
    expect(new URL(page.url()).searchParams.get("archived")).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("project-work-view")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(activeSessionTab).toHaveAttribute("aria-selected", "true");
    expect(new URL(page.url()).searchParams.get("archived")).toBeNull();

    await page.goto(
      `${origin}/projects/${encodeURIComponent(projectA.id)}?tab=work&archived=true`,
      { waitUntil: "networkidle" },
    );
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(archivedSessionTab).toHaveAttribute("aria-selected", "true");
    expect(new URL(page.url()).searchParams.get("archived")).toBe("true");

    await activeSessionTab.click();
    await expect(activeSessionTab).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect.poll(() => new URL(page.url()).searchParams.get("archived")).toBeNull();

    await page.goto(`${origin}/projects/${encodeURIComponent(projectA.id)}?tab=github`, {
      waitUntil: "networkidle",
    });
    await expect(page.getByTestId("project-github")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);

    expect(apiWrites).toEqual([]);
    const newAfWrites = readAfCalls()
      .slice(afBeforeCount)
      .filter((call) => call.kind === "write");
    expect(newAfWrites).toEqual([]);
    const newGhWrites = readGhCalls()
      .slice(ghBeforeCount)
      .filter((call) => {
        const pair = call.argv.slice(0, 2).join(" ");
        return !["api user", "issue list", "issue view", "pr list", "pr view"].includes(pair);
      });
    expect(newGhWrites).toEqual([]);
  });

  test("G3: per-project and per-tab search, filter, page, and scroll restore across tab and project switches", async ({
    page,
  }) => {
    seedAfBoard();
    await openWorkPage(page, projectA.id);

    const taskSearch = page.getByTestId("af-task-search-input");
    const taskState = page.getByTestId("af-task-state-filter");
    const workScroll = page.getByTestId("project-work-scroll");

    await taskSearch.fill("작업 항목");
    await taskState.selectOption("WORKING");

    const sectionTabs = page.getByTestId("project-work-section-tabs");
    const tabsBoxBeforeScroll = await sectionTabs.boundingBox();
    await workScroll.evaluate((el) => {
      el.scrollTop = 320;
      el.dispatchEvent(new Event("scroll"));
    });
    const tabsBoxAfterScroll = await sectionTabs.boundingBox();
    expect(tabsBoxBeforeScroll).not.toBeNull();
    expect(tabsBoxAfterScroll).not.toBeNull();
    expect(
      Math.abs((tabsBoxAfterScroll?.y ?? -1) - (tabsBoxBeforeScroll?.y ?? -99)),
    ).toBeLessThanOrEqual(1);

    await page.getByTestId("github-tab-issues").click();
    await expect(page.getByTestId("project-github")).toBeVisible();
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    const ghSearch = page.getByTestId("github-search-input");
    await ghSearch.fill("Issue work item");
    const rows = page.getByTestId("github-issue-row");
    const secondPage = page.getByTestId("github-page-2");
    const rowIds = () => rows.evaluateAll((items) => items.map((item) => item.dataset.itemId));
    await expect(page.getByTestId("github-page-range")).toHaveText("1–50 / 98");
    await expect(rows).toHaveCount(50);
    await expect(secondPage).toBeVisible();
    await secondPage.click();
    const expectSecondPage = async () => {
      await expect(page.getByTestId("github-page-range")).toHaveText("51–98 / 98");
      await expect(secondPage).toHaveAttribute("aria-current", "page");
      await expect(rows).toHaveCount(48);
    };
    await expectSecondPage();
    const secondPageIds = await rowIds();
    expect(secondPageIds).not.toContain(undefined);
    expect(new Set(secondPageIds).size).toBe(48);

    await page.getByTestId("github-tab-prs").click();
    await page.getByTestId("github-pr-review-filter").selectOption("approved");
    await ghSearch.fill("Pull request");

    await page.getByTestId("github-tab-issues").click();
    await expect(ghSearch).toHaveValue("Issue work item");
    await expectSecondPage();
    await expect.poll(rowIds).toEqual(secondPageIds);

    await page
      .getByTestId("sidebar-projects")
      .getByRole("link", { name: projectB.name })
      .first()
      .click();
    await page.getByTestId("project-tab-work").click();
    await expect(page.getByTestId("work-section-tab-tasks")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);
    await expect(page.getByTestId("af-task-search-input")).toHaveValue("");
    await expect(page.getByTestId("github-tab-issues-count")).toHaveText("12");
    await page.getByTestId("af-task-search-input").fill("203");
    await page.getByTestId("github-tab-issues").click();
    await expect(page.getByTestId("project-github")).toBeVisible();
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-scope-notice")).toHaveAttribute(
      "data-truncated",
      "false",
    );
    await page.getByTestId("github-search-input").fill("#3005");

    await page
      .getByTestId("sidebar-projects")
      .getByRole("link", { name: projectA.name })
      .first()
      .click();
    await page.getByTestId("project-tab-work").click();

    await expect(page.getByTestId("github-tab-issues")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("project-github")).toBeVisible();
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-search-input")).toHaveValue("Issue work item");
    await expectSecondPage();
    await expect.poll(rowIds).toEqual(secondPageIds);

    await page.getByTestId("work-section-tab-tasks").click();
    await expect(page.getByTestId("af-card-list")).toBeVisible();
    await expect(page.getByTestId("project-github")).toHaveCount(0);
    await expect(page.getByTestId("af-task-search-input")).toHaveValue("작업 항목");
    await expect(page.getByTestId("af-task-state-filter")).toHaveValue("WORKING");

    await expect
      .poll(async () => page.getByTestId("project-work-scroll").evaluate((el) => el.scrollTop))
      .toBeGreaterThan(0);

    await page.getByTestId("github-tab-prs").click();
    await expect(page.getByTestId("project-github")).toBeVisible();
    await expect(page.getByTestId("af-card-list")).toHaveCount(0);
    await expect(page.getByTestId("github-pr-review-filter")).toHaveValue("approved");
    await expect(page.getByTestId("github-search-input")).toHaveValue("Pull request");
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
    await openWorkPage(page, projectA.id);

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

    const withoutRun = await request.get(`${server.url}/api/snapshot`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    const body = await withoutRun.body();
    await page.route("**/api/snapshot", (route) =>
      route.fulfill({ status: 200, contentType: "application/json", body }),
    );
    seedAfBoard();
    await waitForProjection(true);
    await expect(page.getByTestId("af-run-detail-missing")).toBeVisible();
    await expect(page.getByTestId("af-run-panel")).toHaveCount(0);
    expect(apiWrites).toEqual([]);
    const beforeRetry = snapshotGets.length;

    const retryResp = page.waitForResponse(
      (res) => res.request().method() === "GET" && res.url().includes("/api/snapshot"),
    );
    await page.unroute("**/api/snapshot");
    await page.getByTestId("af-run-detail-retry").click();
    expect((await retryResp).status()).toBe(200);
    expect(snapshotGets.length).toBeGreaterThan(beforeRetry);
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

    const newAfWrites = readAfCalls()
      .slice(afBeforeCount)
      .filter((call) => call.kind === "write");
    expect(newAfWrites).toEqual([]);

    const newGhWrites = readGhCalls()
      .slice(ghBeforeCount)
      .filter((call) => {
        const pair = call.argv.slice(0, 2).join(" ");
        return pair === "pr merge" || pair === "issue create";
      });
    expect(newGhWrites).toEqual([]);
  });

  test("U1: 1280x800 and 390x844 dark/light layout, 12px chevron spacing, touch targets, and zero horizontal overflow", async ({
    page,
  }) => {
    seedAfBoard();
    await openWorkPage(page, projectA.id, { width: 1280, height: 800 });

    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.setAttribute("data-theme", mode);
      }, theme);
      await expectNoHorizontalOverflow(page, `desktop 1280x800 ${theme}`);

      await page.getByTestId("work-section-tab-tasks").click();
      await expect(page.getByTestId("af-card-list")).toBeVisible();
      await expect(page.getByTestId("project-github")).toHaveCount(0);
      const runBtnPadRight = await page
        .getByTestId("af-card-select-run-047")
        .evaluate((el) => Number.parseFloat(getComputedStyle(el).paddingRight));
      expect(Math.abs(runBtnPadRight - 12)).toBeLessThanOrEqual(1);

      const stateFilter = page.getByTestId("af-task-state-filter");
      await expect(stateFilter).toHaveCSS("background-image", /image\/svg\+xml/);
      await expect(stateFilter).toHaveCSS("background-position-x", "calc(100% - 12px)");
      await expect(stateFilter).toHaveCSS("background-size", "16px 16px");
      await expect(stateFilter).toHaveCSS("padding-inline-end", "38px");

      await page.getByTestId("github-tab-issues").click();
      await expect(page.getByTestId("project-github")).toBeVisible();
      await expect(page.getByTestId("af-card-list")).toHaveCount(0);
      const issueArrowPadRight = await page
        .locator('[data-testid^="issue-detail-open-"]')
        .first()
        .evaluate((el) => Number.parseFloat(getComputedStyle(el).paddingRight));
      expect(Math.abs(issueArrowPadRight - 12)).toBeLessThanOrEqual(1);

      await page.getByTestId("github-tab-prs").click();
      await expect(page.getByTestId("project-github")).toBeVisible();
      await expect(page.getByTestId("af-card-list")).toHaveCount(0);
      const prRowPadRight = await page
        .getByTestId("github-pr-row")
        .first()
        .evaluate((el) => Number.parseFloat(getComputedStyle(el).paddingRight));
      expect(Math.abs(prRowPadRight - 12)).toBeLessThanOrEqual(1);
      await page.getByTestId("work-section-tab-tasks").click();
      await expect(page.getByTestId("af-card-list")).toBeVisible();
    }

    await page.setViewportSize({ width: 390, height: 844 });
    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.setAttribute("data-theme", mode);
      }, theme);
      await expectNoHorizontalOverflow(page, `mobile 390x844 list ${theme}`);

      await page.getByTestId("github-tab-issues").click();
      await expect(page.getByTestId("project-github")).toBeVisible();
      await expect(page.getByTestId("af-card-list")).toHaveCount(0);
      await expectNoHorizontalOverflow(page, `mobile 390x844 issues ${theme}`);

      await page.getByTestId("github-tab-prs").click();
      await expect(page.getByTestId("project-github")).toBeVisible();
      await expectNoHorizontalOverflow(page, `mobile 390x844 prs ${theme}`);

      await page.getByTestId("work-section-tab-tasks").click();
      await expect(page.getByTestId("af-card-list")).toBeVisible();
      await expect(page.getByTestId("project-github")).toHaveCount(0);

      const drawerToggleBox = await page.getByTestId("project-work-drawer-toggle").boundingBox();
      expect(drawerToggleBox?.height ?? 0).toBeGreaterThanOrEqual(43.5);

      await page.getByTestId("af-card-title-card:047").click();
      const drawer = page.getByTestId("project-work-drawer");
      await expect(drawer).toBeVisible();
      await expect(drawer).toHaveAttribute("role", "dialog");
      await expect(drawer).toHaveAttribute("aria-modal", "true");
      await expectWorkPaneInert(page, true);
      const drawerBox = await drawer.boundingBox();
      expect(drawerBox?.y ?? 999).toBeLessThanOrEqual(1);
      expect(drawerBox?.height ?? 0).toBeGreaterThanOrEqual(843);
      const drawerOpacity = await drawer.evaluate((el) => getComputedStyle(el).opacity);
      expect(drawerOpacity).toBe("1");
      await expectNoHorizontalOverflow(page, `mobile 390x844 drawer ${theme}`);

      const topbarCloseBox = await page
        .getByTestId("project-work-drawer-topbar-close")
        .boundingBox();
      expect(topbarCloseBox?.height ?? 0).toBeGreaterThanOrEqual(43.5);
      const closeBox = await page.getByTestId("af-run-panel-close").boundingBox();
      expect(closeBox?.width ?? 0).toBeGreaterThanOrEqual(43.5);
      expect(closeBox?.height ?? 0).toBeGreaterThanOrEqual(43.5);

      await closeWorkDrawer(page, "Escape", true);
      await expect(drawer).toHaveCount(0);
      await expectWorkPaneInert(page, false);

      await verifyTaskDetailReopenAcrossCloseMethods(page, "af-card-title-card:047", {
        narrow: true,
        expectedRunId: "047",
        expectedTitle: "로그인 화면 검토",
      });
      await verifyTaskDetailReopenAcrossCloseMethods(page, "af-card-select-run-047", {
        narrow: true,
        expectedRunId: "047",
        expectedTitle: "로그인 화면 검토",
      });
    }
  });
});
