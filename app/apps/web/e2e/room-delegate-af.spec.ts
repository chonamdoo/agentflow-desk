import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("group room delegates coding work through /api/bots/rooms/:roomId/delegate-af on real server", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (_base, env) => ({
      ...env,
      AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-00000000f00d",
    }),
  });
  const headers = { authorization: `Bearer ${server.token}` };
  const post = async (path: string, data: object) => {
    const res = await page.request.post(`${server.url}${path}`, { headers, data });
    expect(res.ok(), `${path} ${await res.text()}`).toBe(true);
    return res.json();
  };

  try {
    await post("/api/setup/complete", {});
    const madeProject = await post("/api/projects", {
      path: server.repo,
      name: "room-delegate-repo",
    });
    const projectId = String(madeProject.project?.id ?? madeProject.id);

    execFileSync(server.afBin, ["project", "add", server.repo], {
      cwd: server.home,
      encoding: "utf8",
      env: { ...process.env, AGENT_FLOW_STATE_ROOT: server.afStateDir },
    });
    const boardFile = join(server.afStateDir, "board.json");
    const seededBoard = JSON.parse(readFileSync(boardFile, "utf8")) as {
      projects: Array<{
        id: string;
        path: string;
        board: { runs: Array<Record<string, unknown>> };
      }>;
    };
    const seededProj = seededBoard.projects.find((p) => p.path === server.repo);
    expect(seededProj).toBeTruthy();
    if (seededProj) {
      seededProj.id = projectId;
      writeFileSync(boardFile, JSON.stringify(seededBoard));
    }

    const level2Bot = await post("/api/bots", {
      displayName: "보조 봇",
      role: "ops",
      kind: "assistant",
      autonomyLevel: 2,
    });
    const level3Bot = await post("/api/bots", {
      displayName: "구현 봇",
      role: "ops",
      kind: "assistant",
      autonomyLevel: 3,
    });
    const level2Id = String(level2Bot.bot?.botId ?? level2Bot.botId);
    const level3Id = String(level3Bot.bot?.botId ?? level3Bot.botId);
    const madeRoom = await post("/api/bots/rooms", {
      name: "위임 확인 그룹",
      memberBotIds: [level2Id, level3Id],
      mode: "pipeline",
      autoRun: false,
    });
    const roomId = String(madeRoom.room?.roomId ?? madeRoom.roomId);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots?room=${roomId}`);
    const openBtn = page.getByTestId("room-delegate-af-open");
    await expect(openBtn).toBeVisible();
    await expect(openBtn).toBeEnabled();
    await openBtn.click();

    await expect(page.getByTestId("room-delegate-af-dialog")).toBeVisible();
    const botSelect = page.getByTestId("room-delegate-af-bot");
    await expect(botSelect).toHaveValue(level3Id);
    await expect(botSelect.locator("option")).toHaveCount(1);

    await page.getByTestId("bot-delegate-af-task").fill("그룹 방 위임 확인 작업");
    const submitBtn = page.getByTestId("bot-delegate-af-submit");
    await expect(submitBtn).toBeEnabled();

    const responsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().includes(`/api/bots/rooms/${encodeURIComponent(roomId)}/delegate-af`),
    );
    await submitBtn.click();
    const response = await responsePromise;
    expect(response.status()).toBe(200);
    const payload = (await response.json()) as {
      delegated?: boolean;
      branch?: string;
      afRunId?: string;
    };
    expect(payload.delegated).toBe(true);
    expect(typeof payload.afRunId).toBe("string");
    expect(payload.afRunId?.length).toBeGreaterThan(0);

    const resultEl = page.getByTestId("bot-delegate-af-result");
    await expect(resultEl).toBeVisible();
    await expect(resultEl).toContainText("맡겼어요");
    if (typeof payload.branch === "string" && payload.branch.length > 0) {
      await expect(resultEl).toContainText(payload.branch);
    }
    await expect(page.getByRole("link", { name: "프로젝트 열기" })).toHaveAttribute(
      "href",
      `/projects/${projectId}`,
    );

    const updatedBoard = JSON.parse(readFileSync(boardFile, "utf8")) as {
      projects: Array<{ id: string; board: { runs: Array<Record<string, unknown>> } }>;
    };
    const updatedProj = updatedBoard.projects.find((p) => p.id === projectId);
    expect(updatedProj?.board.runs).toHaveLength(1);
  } finally {
    await server.stop();
  }
});
