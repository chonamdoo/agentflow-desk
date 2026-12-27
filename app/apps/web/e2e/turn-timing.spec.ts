import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import {
  api,
  createSession,
  measureMatrix,
  openProject,
  startWorkAssistServer,
  stopWorkAssistServer,
  waitForReply,
} from "./support/work-assist";

test("a running turn shows its time limits and drops them when it ends", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const server = await startWorkAssistServer();
  try {
    const projectId = await openProject(page, server);
    writeFileSync(server.holdFile, "");
    const held = await createSession(page, server, projectId, "slow turn");
    const timing = page.getByTestId("turn-timing");
    await measureMatrix(
      page,
      server,
      "turn-timing",
      async () => {
        await page.goto(`${server.url}/sessions/${held}`);
        await expect(timing).toContainText("제한 시간");
        return timing;
      },
      evidenceDir,
    );
    const served = await api(page, server, "GET", `/sessions/${held}/snapshot`);
    expect(served.turnTiming.startedAtSource).toBe("agent.turn.started");
    expect(served.turnTiming.isRunDoneTruth).toBe(false);
    rmSync(server.holdFile);
    await waitForReply(page, server, held);
    await expect(timing).toHaveCount(0);
  } finally {
    await stopWorkAssistServer(server);
  }
});

test("a server with the feature switched off is asked for turn timing only once", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startWorkAssistServer({ AFDESK_B_OFF: "1" });
  try {
    const projectId = await openProject(page, server);
    writeFileSync(server.holdFile, "");
    const held = await createSession(page, server, projectId, "slow turn");
    const reads: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes("snapshot?turns=1&countEarlier=false")) reads.push(req.url());
    });
    const served = await api(page, server, "GET", `/sessions/${held}/snapshot`);
    expect(served).not.toHaveProperty("turnTiming");
    await page.goto(`${server.url}/sessions/${held}`);
    await expect.poll(() => reads.length).toBe(1);
    await page.waitForTimeout(8_000);
    expect(reads).toHaveLength(1);
    await expect(page.getByTestId("turn-timing")).toHaveCount(0);
  } finally {
    await stopWorkAssistServer(server);
  }
});
