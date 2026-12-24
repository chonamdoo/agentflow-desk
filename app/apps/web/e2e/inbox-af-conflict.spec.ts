import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const SHARED = ["README.md", "src/login.ts"];

test("the inbox card lists the files two works both changed", async ({ page }, info) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const language = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    expect(language.ok(), await language.text()).toBe(true);
    const added = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(added.ok(), await added.text()).toBe(true);
    const { project } = (await added.json()) as { project: { id: string; path: string } };

    const works = [
      { name: "login-form", provider: "claude" },
      { name: "session-timeout", provider: "acme-local" },
    ].map((work) => {
      const worktree = join(dirname(server.repo), work.name);
      execFileSync("git", ["worktree", "add", "-q", "-b", work.name, worktree], {
        cwd: server.repo,
        stdio: "ignore",
      });
      mkdirSync(join(worktree, "src"), { recursive: true });
      for (const file of [...SHARED, `src/${work.name}.ts`]) {
        writeFileSync(join(worktree, file), `${work.name}\n`);
      }
      const card = {
        key: `card:${work.name}`,
        origin: `card:${work.name}`,
        title: work.name,
        provider: work.provider,
        request_id: `req-${work.name}`,
        run: `run-${work.name}`,
        card_state: "WORKING",
      };
      return { card, worktree };
    });
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        state_root: server.afStateDir,
        projects: [
          {
            id: project.id,
            path: project.path,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: {
              prs: [],
              cards: works.map(({ card }) => card),
              runs: works.map(({ card, worktree }) => ({
                ...card,
                worktree,
                desired: "live",
                intent_pending: false,
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
              })),
              requests: [],
              scope: { grade: "A", root: project.path },
              control: { hold: null },
            },
          },
        ],
      }),
    );
    appendFileSync(join(server.afStateDir, "events.log"), '{"event":"fixture_seeded"}\n');

    const id = `af:${project.id}:card:login-form:conflict`;
    let item: { id: string; resolution?: { af?: unknown } } | undefined;
    await expect
      .poll(
        async () => {
          const listed = await page.request.get(`${server.url}/api/inbox`, { headers });
          item = ((await listed.json()) as Array<{ id: string }>).find((row) => row.id === id);
          return item?.id;
        },
        { timeout: 45_000 },
      )
      .toBe(id);
    expect(item?.resolution?.af).toEqual({
      project: project.id,
      cardKey: "card:login-form",
      run: "run-login-form",
      overlappingRuns: ["run-session-timeout"],
      overlappingPaths: SHARED,
    });
    await info.attach("conflict-item.json", {
      body: JSON.stringify(item, null, 2),
      contentType: "application/json",
    });
    writeFileSync(info.outputPath("conflict-item.json"), JSON.stringify(item, null, 2));

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/inbox`);
    const card = page.getByTestId(`af-inbox-entry-${id}`);
    await expect(card).toBeVisible();
    await expect(card.getByTestId("af-inbox-conflict-files").locator(".chip")).toHaveText(SHARED);
    await expect(card.locator("dt:text-is('종류') + dd")).toHaveText("파일 충돌");
    await card.getByRole("heading").click();
    const inspector = page.getByTestId("inbox-inspector");
    await expect(inspector.locator("dt:text-is('발생 조건') + dd")).toHaveText(
      "동시에 하던 작업들이 같은 파일을 고쳤어요",
    );
    await expect(inspector.locator("dt:text-is('해결 방법') + dd")).toHaveText(
      "먼저 합칠 작업을 고르거나 멈추세요",
    );
    await card.screenshot({ path: info.outputPath("conflict-card.png"), animations: "disabled" });
    await page.screenshot({ path: info.outputPath("conflict-inbox.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});
