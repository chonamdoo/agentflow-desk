import { appendFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const cases = [
  {
    provider: "claude",
    reason: "지금 권한으로는 AI가 혼자 이어서 하지 못해요.",
    next: "다음에 할 일: 컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요.",
  },
  {
    provider: "acme-local",
    reason: "이 프로바이더는 작업을 자동으로 이어서 하지 못해요.",
    next: "다음에 할 일: 컴퓨터에서 직접 이어서 하거나 다른 프로바이더로 새로 시작해 주세요.",
  },
];

test("a task the server cannot attach shows why and what to do next on a narrow screen", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);
    const language = await page.request.fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers,
      data: { appearance: { language: "ko" } },
    });
    expect(language.ok(), await language.text()).toBe(true);
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = (await created.json()) as { project: { id: string; path: string } };

    let hostId = "";
    await expect
      .poll(async () => {
        const state = await page.request.get(`${server.url}/api/af/state`, { headers });
        hostId = ((await state.json()) as { attach?: { host_id?: string } }).attach?.host_id ?? "";
        return hostId;
      })
      .not.toBe("");

    const cards = cases.map(({ provider }) => ({
      key: `card:${provider}`,
      origin: `card:${provider}`,
      title: provider,
      provider,
      host: hostId,
      run: `run-${provider}`,
      card_state: "IDLE",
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
              cards,
              runs: cards.map(({ run, origin, provider, host }) => ({
                run,
                origin,
                provider,
                host,
                card_state: "IDLE",
                desired: "live",
                worktree: project.path,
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

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    for (const { provider, reason, next } of cases) {
      const blocked = page
        .getByTestId(`af-card-card:${provider}`)
        .getByTestId("af-card-attach-blocked");
      await expect(blocked).toContainText(reason, { timeout: 30_000 });
      await expect(blocked.getByTestId("af-card-attach-next")).toHaveText(next);
      expect(await blocked.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
      await blocked.screenshot({ path: test.info().outputPath(`${provider}.png`) });
    }
  } finally {
    await server.stop();
  }
});
