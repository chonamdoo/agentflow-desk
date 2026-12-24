import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

const TEXT = {
  ko: {
    reason: "비대화형 권한 방식이 없어 대화형 세션이 필요합니다.",
    next: "다음에 할 일: 컴퓨터에서 이 작업을 직접 이어 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요.",
  },
  en: {
    reason: "it needs an interactive session.",
    next: "Next: continue this task yourself on the computer",
  },
} as const;

test("a task without permission to run on its own says why and what to do next", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (_, env) => ({ ...env, AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000c1" }),
  });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    const boardFile = join(server.afStateDir, "board.json");
    const writeBoard = (board: unknown) => {
      writeFileSync(boardFile, JSON.stringify(board));
      appendFileSync(join(server.afStateDir, "events.log"), '{"event":"board","command":"seed"}\n');
    };
    writeFileSync(join(server.afStateDir, "swarm-stub-config.json"), '{"realWorktrees":true}');
    writeBoard({
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: "proj-ask",
          path: server.repo,
          kit: { version: "0.2.0", capabilities: [], differs_from_machine: false },
          board: { cards: [], runs: [] },
        },
      ],
    });
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}`, { autonomy: "supervised" });
    const started = await api("POST", "/af/start", {
      project: "proj-ask",
      title: "Ask first",
      task: "do it",
      provider: "claude",
    });
    expect(started.code, started.stderr).toBe(0);
    const board = JSON.parse(readFileSync(boardFile, "utf8"));
    for (const row of [...board.projects[0].board.cards, ...board.projects[0].board.runs]) {
      row.card_state = "IDLE";
    }
    writeBoard(board);

    await page.goto(server.launchUrl);
    for (const lang of ["ko", "en"] as const) {
      await api("PATCH", "/settings", { appearance: { language: lang } });
      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`${server.url}/projects/${project.id}?tab=work`);
        const blocked = page.getByTestId("af-card-attach-blocked");
        await expect(blocked).toHaveAttribute("data-attach-code", "needs_interactive_session");
        await expect(blocked).toContainText(TEXT[lang].reason);
        await expect(blocked.getByTestId("af-card-attach-next")).toContainText(TEXT[lang].next);
        await blocked.scrollIntoViewIfNeeded();
        await page.screenshot(evidence(`attach-next-${lang}-${width}.png`));
      }
    }
  } finally {
    await server.stop();
  }
});
