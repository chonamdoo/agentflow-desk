import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

function planningProvider(base: string, env: NodeJS.ProcessEnv) {
  const directory = join(base, "providers");
  mkdirSync(directory);
  const path = join(directory, "claude");
  const repo = JSON.stringify(join(base, "demo-repo"));
  writeFileSync(
    path,
    [
      `#!${process.execPath}`,
      "(async () => {",
      'const {readFileSync} = await import("node:fs");',
      'const {execFileSync} = await import("node:child_process");',
      "const args = process.argv.slice(2);",
      "for (const [index, arg] of args.entries()) {",
      '  if (arg !== "--mcp-config") continue;',
      "  const server = JSON.parse(readFileSync(args[index+1])).mcpServers.afdesk_pm;",
      "  if (!server) continue;",
      `  const baseOid = execFileSync("git", ["-C",${repo},"rev-parse","HEAD"],{encoding:"utf8"}).trim();`,
      '  const slices = ["alpha","beta"].map(ref => ({ref,task:"Update "+ref+" reporting",ownedPaths:[ref+".ts"],acceptanceCommand:"pnpm test",provider:"claude",model:"claude-sonnet-4-5"}));',
      '  const response = await fetch(server.url,{method:"POST",headers:{...server.headers,"Content-Type":"application/json"},body:JSON.stringify({jsonrpc:"2.0",id:1,method:"tools/call",params:{name:"plan_slices",arguments:{baseOid,slices}}})});',
      '  if (!(await response.json()).result.structuredContent.ok) throw Error("plan_slices failed");',
      "}",
      'console.log(JSON.stringify({type:"result",subtype:"success",session_id:"swarm-ui",result:"Plan ready"}));',
      "})().catch(e => {console.error(e); process.exitCode = 1});",
    ].join("\n"),
    { mode: 0o755 },
  );
  return {
    ...withClaudeDiscovery(base, env),
    PATH: `${directory}:${env.PATH}`,
    AFDESK_TEST_PROVIDER_BIN: path,
  };
}

test("owner approves the displayed swarm plan and starts both workers", async ({ page }) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm review", path: server.repo },
    });
    expect(project.ok()).toBeTruthy();
    const {
      project: { id },
    } = await project.json();
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    expect(role.ok()).toBeTruthy();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Plan two independent changes");
    await composer.press("Enter");
    const approve = page.getByRole("button", { name: /^(Approve and start|승인하고 시작)$/ });
    await expect(approve).toBeVisible();
    await expect(page.getByText("alpha.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("beta.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("Update alpha reporting", { exact: true })).toBeVisible();
    await expect(page.getByText("Update beta reporting", { exact: true })).toBeVisible();
    const starts = () =>
      readFileSync(join(server.afStateDir, "af-calls.jsonl"), "utf8")
        .split("\n")
        .filter((line) => line && JSON.parse(line).cmd === "start");
    expect(starts()).toHaveLength(0);
    const batches = await page.request.get(`${server.url}/api/projects/${id}/swarm/batches`, {
      headers,
    });
    const {
      batches: [batch],
    } = await batches.json();
    const decision = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/approve`),
    );
    await approve.click();
    const response = await decision;
    expect(response.request().postDataJSON()).toEqual({ planSha: batch.planSha });
    expect(response.ok(), await response.text()).toBeTruthy();
    await expect(approve).toHaveCount(0);
    expect(starts()).toHaveLength(2);
  } finally {
    await server.stop();
  }
});
