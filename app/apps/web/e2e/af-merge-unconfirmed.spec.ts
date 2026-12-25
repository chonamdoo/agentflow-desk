import { appendFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("a merge af could not confirm is not shown as merged or failed", async ({ page }) => {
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

    const stub = join(server.afStateDir, "af-stub");
    renameSync(server.afBin, stub);
    writeFileSync(
      server.afBin,
      `#!/bin/sh\nif [ "$1" = merge ]; then exit "$(cat '${server.afStateDir}/merge-exit')"; fi\nexec '${stub}' "$@"\n`,
      { mode: 0o755 },
    );
    writeFileSync(join(server.afStateDir, "merge-exit"), "4");
    const base = {
      desired: "done",
      intent_pending: false,
      attempt: { task: "t1", n: 1 },
      waiting_on: "none",
      scope: { frozen: false, leaves: [] },
      cleanup: { pending: [], recovery: [] },
      lock: { held: false },
    };
    const providers = ["claude", "codex", "agy", "acme-local"];
    const cards = providers.map((provider) => ({
      origin: `card:${provider}`,
      request_id: `req-${provider}`,
      run: `run-${provider}`,
      card_state: "PR_OPEN",
      provider,
    }));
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
              prs: cards.map(({ run }) => ({
                run,
                sha: "0123456789abcdef0123456789abcdef01234567",
                url: "https://github.com/org/repo/pull/834",
                merged: false,
              })),
              cards: cards.map((card) => ({ ...card, key: card.origin, title: card.provider })),
              runs: cards.map((card) => ({
                ...base,
                ...card,
                worktree: join(project.path, "wt", card.run),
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

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    const unconfirmed = page.getByText("병합됐는지 확인하지 못했어요");
    for (const [index, provider] of providers.entries()) {
      const merge = page.getByTestId(`af-card-card:${provider}`).getByTestId("af-action-merge");
      await merge.click();
      await expect(unconfirmed).toHaveCount(index + 1);
      await expect(merge).toBeEnabled();
    }
    await expect(page.getByText("조작 실패")).toHaveCount(0);
    await expect(page.getByText("머지를 요청했습니다.")).toHaveCount(0);

    writeFileSync(join(server.afStateDir, "merge-exit"), "2");
    await page.getByTestId("af-card-card:acme-local").getByTestId("af-action-merge").click();
    await expect(page.getByText("조작 실패")).toBeVisible();
  } finally {
    await server.stop();
  }
});
