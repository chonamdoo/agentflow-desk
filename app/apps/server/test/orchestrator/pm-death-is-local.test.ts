import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { CreateProjectResponse } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { type Harness, startHarness, waitUntil } from "../support/harness";

const harnesses: Harness[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
});

describe("M3 C21 pm-death-is-local", () => {
  it("stopping or killing one project's PM leaves other projects' PMs and sessions untouched", async () => {
    const h = await startHarness();
    harnesses.push(h);

    const repoB = join(h.home, "repo-b");
    mkdirSync(repoB);
    execFileSync("git", ["-C", repoB, "init", "-q", "-b", "main"], { stdio: "pipe" });
    execFileSync("git", ["-C", repoB, "config", "user.email", "test@example.com"], {
      stdio: "pipe",
    });
    execFileSync("git", ["-C", repoB, "config", "user.name", "Test"], { stdio: "pipe" });
    writeFileSync(join(repoB, "README.md"), "# repo b\n");
    execFileSync("git", ["-C", repoB, "add", "."], { stdio: "pipe" });
    execFileSync("git", ["-C", repoB, "commit", "-q", "-m", "init"], { stdio: "pipe" });

    const createdB = CreateProjectResponse.parse(
      (await h.api("POST", "/projects", { source: { type: "local", path: repoB } })).body,
    );
    const projectB = createdB.project.id;

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    const pmA = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    const pmB = await h.server.services.orchestration.roles.ensure("pm", projectB);
    await waitUntil(async () =>
      (await h.detail(pmA.id)).session.status === "idle" &&
      (await h.detail(pmB.id)).session.status === "idle"
        ? true
        : undefined,
    );

    const agentA = await h.startFakeSession("project A work");
    const stopRes = await h.api("POST", `/sessions/${pmA.id}/stop`, {});
    expect(stopRes.status).toBe(200);
    expect((await h.detail(pmA.id)).session.status).toBe("stopped");

    expect((await h.detail(pmB.id)).session.status).toBe("idle");
    expect((await h.detail(agentA)).session.status).toBe("idle");

    const pingB = await h.api("POST", `/orchestration/projects/${projectB}/pm/messages`, {
      input: { text: "Verify B still runs" },
    });
    expect(pingB.status).toBe(200);
    await waitUntil(async () =>
      (await h.detail(pmB.id)).session.status === "idle" ? true : undefined,
    );

    const msgDeadA = await h.server.services.tools.call(
      "message_pm",
      { projectId: h.projectId, text: "Ping dead PM" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(msgDeadA.isError).toBe(false);
    expect(msgDeadA.text).toContain("그 프로젝트의 PM이 없다");
    expect((await h.detail(pmB.id)).session.id).toBe(pmB.id);
  }, 30_000);
});
