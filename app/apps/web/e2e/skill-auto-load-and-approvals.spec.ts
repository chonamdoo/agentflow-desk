import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const FLOW = [
  "# team note",
  "id: team-flow",
  "version: 1",
  "kind: graph",
  "entry: work",
  "nodes:",
  "  work: { kind: agent_step, phase: executing, prompt_ref: prompts/work.md }",
  "  review: { kind: review, phase: verifying, scope: run }",
  "  done: { kind: done, disposition: pr }",
  "routes:",
  "  work: { exited: review }",
  "  review: { approve: done, request-changes: work }",
  "",
].join("\n");

let server: E2eServer;
let headers: Record<string, string>;

test.setTimeout(120_000);

test.beforeEach(async () => {
  server = await startE2eServer({ builtin: true });
  headers = { authorization: `Bearer ${server.token}`, "content-type": "application/json" };
  await call("POST", "/api/setup/complete", {});
});

test.afterEach(async () => {
  await server?.stop();
});

async function call(method: string, path: string, body?: unknown) {
  const res = await fetch(`${server.url}${path}`, {
    method,
    headers,
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  expect(res.ok, `${method} ${path} ${res.status}`).toBe(true);
  return res.json();
}

async function openSettings(page: Page) {
  await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
  await page.goto(`${server.url}/settings/general`);
}

async function savedAutoLoad() {
  return (await call("GET", "/api/snapshot")).settings.skills?.autoLoad;
}

test("turning automatic skills off is stored by the server and survives a restart", async ({
  page,
}) => {
  await openSettings(page);
  const toggle = page.getByTestId("settings-skills-auto-load");
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  expect(await savedAutoLoad()).toBeUndefined();

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect.poll(savedAutoLoad).toBe(false);

  await server.restart();
  headers = { ...headers, authorization: `Bearer ${server.token}` };
  expect(await savedAutoLoad()).toBe(false);
  await openSettings(page);
  await expect(toggle).toHaveAttribute("aria-checked", "false");

  await toggle.click();
  await expect.poll(savedAutoLoad).toBe(true);
});

test("the required approvals picked in a flow are written to its file and read back", async ({
  page,
}) => {
  const { project } = await call("POST", "/api/projects", { path: server.repo });
  const kitDir = join(server.repo, ".git", "agent-flow", "kit");
  mkdirSync(kitDir, { recursive: true });
  writeFileSync(
    join(kitDir, "kit.json"),
    JSON.stringify({ kit: { version: "installed", capabilities: ["afdesk/5"] } }),
  );
  const dir = join(server.repo, ".agent-flow", "compositions");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, "team-flow.yaml");
  writeFileSync(file, FLOW);
  expect(project.id).toBeTruthy();

  const openReview = async () => {
    await openSettings(page);
    await page.getByTestId("settings-edit-workflows-btn").click();
    await page.getByTestId("af-workflow-item-team-flow").click();
    await page
      .getByTestId("af-workflow-stage-review")
      .getByRole("button", { name: /코드 리뷰/ })
      .click();
    return page.getByTestId("af-inspector-min-approvals");
  };

  const approvals = await openReview();
  await expect(approvals).toHaveValue("2");
  expect(readFileSync(file, "utf8")).toBe(FLOW);

  await approvals.selectOption("3");
  await expect(page.getByTestId("af-inspector-min-approvals-note")).toContainText("3명");
  await page.getByTestId("af-workflow-save").click();
  await expect.poll(() => readFileSync(file, "utf8")).toContain("min_approvals: 3");
  expect(readFileSync(file, "utf8")).toContain("request-changes: work");

  await server.restart();
  headers = { ...headers, authorization: `Bearer ${server.token}` };
  await expect(await openReview()).toHaveValue("3");
});
