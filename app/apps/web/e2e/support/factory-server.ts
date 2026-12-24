import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./server";

const host = "0190a1b2-c3d4-7e5f-8a9b-0000000000aa";

const signedInGh = (issuesFile: string) => `#!/bin/sh
case "$1 $2" in
  "api user") echo '{"login":"owner"}' ;;
  "issue list") cat '${issuesFile}' ;;
  *) echo '[]' ;;
esac
`;

export async function startFactoryServer(
  issues: readonly object[] = [],
  extraEnv: (base: string) => Record<string, string> = () => ({}),
) {
  return startE2eServer({
    legacyFixture: true,
    env: (base, env) => {
      writeFileSync(join(base, "af-state", "cost.json"), JSON.stringify({ usd: 0 }));
      const gh = join(base, "signed-in-gh");
      mkdirSync(gh);
      const issuesFile = join(gh, "issues.json");
      writeFileSync(issuesFile, JSON.stringify(issues));
      writeFileSync(join(gh, "gh"), signedInGh(issuesFile), { mode: 0o755 });
      return {
        ...env,
        AF_STUB_HOST_ID: host,
        AFDESK_TEST_GH_BIN: join(gh, "gh"),
        ...extraEnv(base),
      };
    },
  });
}

export async function openFactoryProject(server: E2eServer, page: Page, github = false) {
  const headers = { authorization: `Bearer ${server.token}` };
  if (github) {
    execFileSync(
      "git",
      ["remote", "add", "origin", "https://github.com/codeden-e2e/factory-demo.git"],
      { cwd: server.repo },
    );
  }
  const setup = await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
  expect(setup.ok(), await setup.text()).toBe(true);
  const settings = await page.request.patch(`${server.url}/api/settings`, {
    headers,
    data: { factory: { enabled: true }, appearance: { language: "en" } },
  });
  expect(settings.status()).toBe(200);
  const created = await page.request.post(`${server.url}/api/projects`, {
    headers,
    data: { source: { type: "local", path: server.repo } },
  });
  expect(created.status(), await created.text()).toBe(201);
  const { project } = (await created.json()) as {
    project: { id: string; path: string; kind: string };
  };
  expect(project.path).toBe(server.repo);
  expect(project.kind).toBe(github ? "github" : "local");
  const board = {
    schema: "af-board/1",
    host,
    state_root: server.afStateDir,
    runs: [],
    requests: [],
    prs: [],
    projects: [
      {
        id: project.id,
        path: project.path,
        kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
        board: {
          cards: [],
          runs: [],
          requests: [],
          scope: { grade: "A", root: project.path },
          control: { hold: null },
        },
      },
    ],
  };
  const seed = join(server.afStateDir, "board.seed.json");
  writeFileSync(seed, JSON.stringify(board));
  renameSync(seed, join(server.afStateDir, "board.json"));
  appendFileSync(join(server.afStateDir, "events.log"), '{"event":"fixture_seeded"}\n');
  const match = expect.arrayContaining([
    expect.objectContaining({ id: project.id, path: project.path }),
  ]);
  await expect
    .poll(async () => {
      const res = await page.request.get(`${server.url}/api/snapshot`, { headers });
      expect(res.status()).toBe(200);
      const data = await res.json();
      return [data.projects, data.af?.projects];
    })
    .toEqual([match, match]);
  await page.goto(server.launchUrl);
  return project;
}
