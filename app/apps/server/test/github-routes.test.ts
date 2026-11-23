import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  renameSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CreateProjectResponse,
  GithubIssuesResponse,
  GithubPrDetails,
  GithubPrDiff,
  GithubPrsResponse,
} from "@codeden/contracts";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { AfCall, AfResult } from "../src/af/invoke";
import type { AfBoardPrRow } from "../src/af/projection-db";
import { type Exec, runTool } from "../src/services/exec";
import { GithubFactoryPort } from "../src/services/factory/github-port";
import { changeSize } from "../src/services/factory/size";
import { FakeGithub, type FakePrFile } from "./support/fake-github";
import { startInProcessServer } from "./support/in-process-server";
import { removeTree } from "./support/remove-tree";

const TOKEN = "e".repeat(64);
let home: string;
let server: Awaited<ReturnType<typeof startInProcessServer>>;
let gh: FakeGithub;
let projectId: string;
let localId: string;

function afStatus(board: object): AfResult {
  return { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false };
}

function allAfStatus(prs: AfBoardPrRow[]): AfResult {
  return afStatus({
    schema: "af-board/1",
    projects: [
      {
        id: "af-project",
        path: join(home, "another-checkout"),
        board: { schema: "af-board/1", runs: [], cards: [], prs },
      },
    ],
  });
}

const invoker = vi.fn(async (call: AfCall) =>
  afStatus(
    call.argv.includes("--all")
      ? { schema: "af-board/1", projects: [] }
      : { schema: "af-board/1", runs: [], cards: [], prs: [] },
  ),
);
const githubFetch = vi.fn<typeof fetch>((...args) => gh.fetch(...args));

const api = async (method: string, path: string, body?: unknown) => {
  const res = await server.request(`/api${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: res.status, body: (await res.json()) as Record<string, unknown> };
};

function repo(name: string, remote?: string): string {
  const dir = join(home, name);
  mkdirSync(dir);
  const git = (...args: string[]) => execFileSync("git", ["-C", dir, ...args], { stdio: "pipe" });
  git("init", "-q", "-b", "main");
  writeFileSync(join(dir, "README.md"), "# x\n");
  git("add", ".");
  git("-c", "user.email=t@example.com", "-c", "user.name=T", "commit", "-q", "-m", "init");
  if (remote) git("remote", "add", "origin", remote);
  return dir;
}

beforeAll(async () => {
  home = mkdtempSync(join(tmpdir(), "codeden-ghr-"));
  gh = new FakeGithub();
  // `gh auth token` is faked; every other tool (git) runs for real.
  const exec: Exec = (command, args, opts) =>
    command === "gh"
      ? Promise.resolve({
          code: 0,
          stdout: "tok-1\n",
          stderr: "",
          notFound: false,
          timedOut: false,
          path: "gh",
        })
      : runTool(command, args, opts);
  server = await startInProcessServer({
    port: 0,
    dataDir: join(home, "data"),
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    userHome: home,
    exec,
    invoker,
    github: { fetch: githubFetch, baseUrl: "https://api.github.test", sync: false },
  });
  const created = CreateProjectResponse.parse(
    (
      await api("POST", "/projects", {
        source: { type: "local", path: repo("widgets", "https://github.com/acme/widgets.git") },
      })
    ).body,
  );
  projectId = created.project.id;
  expect(created.project.kind).toBe("github");
  localId = CreateProjectResponse.parse(
    (await api("POST", "/projects", { source: { type: "local", path: repo("notes") } })).body,
  ).project.id;
}, 60_000);

afterAll(async () => {
  await server?.close();
  await removeTree(home);
});

describe("github routes", () => {
  it("lists synced issues and PRs with the connection state", async () => {
    gh.addIssue({ title: "Bug", labels: ["bug"] });
    gh.addPr(
      "codeden/fix]docs",
      { body: "Fixes #1" },
      {
        headSha: "a".repeat(40),
        checks: [{ name: "ci", status: "COMPLETED", conclusion: "SUCCESS" }],
      },
    );
    const synced = await api("POST", `/projects/${projectId}/github/sync`);
    expect(synced.status).toBe(200);

    const issues = GithubIssuesResponse.parse(
      (await api("GET", `/projects/${projectId}/github/issues`)).body,
    );
    expect(issues.connection).toMatchObject({ connected: true, login: "octo", source: "gh" });
    expect(issues.issues.map((i) => i.number)).toEqual([1]);
    const prs = GithubPrsResponse.parse(
      (await api("GET", `/projects/${projectId}/github/prs?state=all`)).body,
    );
    expect(prs.prs[0]).toMatchObject({
      number: 2,
      checks: { state: "success" },
      linkedIssues: [1],
    });

    const details = GithubPrDetails.parse(
      (await api("GET", `/prs/${encodeURIComponent(`${projectId}:2`)}`)).body,
    );
    expect(details.files).toEqual([
      { path: "src/app.ts", status: "modified", additions: 3, deletions: 1 },
    ]);

    const local = GithubIssuesResponse.parse(
      (await api("GET", `/projects/${localId}/github/issues`)).body,
    );
    expect(local).toMatchObject({ connection: { connected: false }, issues: [] });
    expect((await api("POST", `/projects/${localId}/github/issues`, { title: "x" })).status).toBe(
      409,
    );
  });

  it("creates, comments on, labels and triages issues", async () => {
    const created = await api("POST", `/projects/${projectId}/github/issues`, {
      title: "Dark mode",
    });
    expect(created.status).toBe(201);
    const n = created.body.number as number;
    expect(
      (await api("POST", `/projects/${projectId}/github/issues/${n}/comments`, { body: "On it" }))
        .status,
    ).toBe(201);
    const labeled = await api("POST", `/projects/${projectId}/github/issues/${n}/labels`, {
      add: ["feature"],
    });
    expect(labeled.body.labels).toEqual(["feature"]);
    const triaged = await api("POST", `/projects/${projectId}/github/issues/${n}/triage`, {
      decision: "ready",
    });
    expect(triaged.body).toMatchObject({ decision: "ready", closed: false });
    const issue = await api("GET", `/projects/${projectId}/github/issues/${n}`);
    expect((issue.body.recentComments as unknown[]).length).toBe(1);
  });

  it("merges a PR with squash", async () => {
    invoker.mockResolvedValueOnce(
      allAfStatus([
        { run: "run-1", sha: "done", url: "https://github.com/acme/other/pull/2", merged: false },
        { run: "run-2", sha: "done", url: "https://github.com/acme/widgets/pull/1", merged: false },
      ]),
    );
    const res = await api("POST", `/prs/${encodeURIComponent(`${projectId}:2`)}/merge`, {});
    expect(res.body).toEqual({ merged: true, sha: "merge-sha" });
    expect(gh.requests).toContainEqual(
      expect.objectContaining({
        method: "PUT",
        path: "/repos/acme/widgets/pulls/2/merge",
        body: { merge_method: "squash", sha: "a".repeat(40) },
      }),
    );
    const prs = GithubPrsResponse.parse(
      (await api("GET", `/projects/${projectId}/github/prs?state=closed`)).body,
    );
    expect(prs.prs[0]?.state).toBe("merged");
    expect((await api("POST", "/prs/not-an-id/merge", {})).body).toMatchObject({
      error: { code: "invalid_pr_id" },
    });
  });

  it.each([
    ["ordinary with observed SHA", 200, null],
    ["ordinary with supplied SHA", 200, null],
    ["reserved GitHub head", 409, "af_pr_merge_required"],
    ["recorded PR", 409, "af_pr_merge_required"],
    ["global read failure", 503, "af_pr_ownership_unavailable"],
    ["malformed global board", 503, "af_pr_ownership_unavailable"],
    ["unresolved registration", 503, "af_pr_ownership_unavailable"],
    ["registration with an incomplete board", 503, "af_pr_ownership_unavailable"],
    ["registration board without a schema", 503, "af_pr_ownership_unavailable"],
    ["incompatible project board schema", 503, "af_pr_ownership_unavailable"],
    ["invalid PR identity", 503, "af_pr_ownership_unavailable"],
  ])("handles %s after the checkout disappears", async (scenario, status, errorCode) => {
    const path = repo(`missing-${scenario}`, "https://github.com/acme/widgets.git");
    const { project } = CreateProjectResponse.parse(
      (await api("POST", "/projects", { source: { type: "local", path } })).body,
    );
    expect(project.kind).toBe("github");
    renameSync(path, `${path}-moved`);
    expect(existsSync(path)).toBe(false);

    const sha = "b".repeat(40);
    const pr = gh.addPr(
      scenario === "reserved GitHub head" ? "af/019abcde-1234-789a-8bcd-0123456789ab" : "feature",
      {},
      { headSha: sha },
    );
    const remotePath = `/repos/acme/widgets/pulls/${pr.number}`;
    const recorded = {
      run: "run-1",
      sha,
      url: `https://github.com/acme/widgets/pull/${pr.number}`,
      merged: false,
    };
    const readGlobalBoard = () => {
      if (scenario === "global read failure") {
        return { code: 1, stdout: "", stderr: "unavailable", timedOut: false };
      }
      if (scenario === "malformed global board") return afStatus({ schema: "af-board/1" });
      if (scenario === "unresolved registration") {
        return afStatus({
          schema: "af-board/1",
          projects: [{ id: "unresolved", path, error: "checkout unavailable" }],
        });
      }
      if (scenario === "registration with an incomplete board") {
        return afStatus({
          schema: "af-board/1",
          projects: [
            {
              id: "unresolved",
              path,
              board: { schema: "af-board/1", prs: [], error: "ledger unreadable" },
            },
          ],
        });
      }
      if (scenario === "registration board without a schema") {
        return afStatus({
          schema: "af-board/1",
          projects: [{ id: "unresolved", path, board: { prs: [] } }],
        });
      }
      if (scenario === "incompatible project board schema") {
        return afStatus({
          schema: "af-board/1",
          projects: [{ id: "af-project", path, board: { schema: "af-board/2", prs: [] } }],
        });
      }
      if (scenario === "invalid PR identity") {
        return allAfStatus([{ ...recorded, number: pr.number + 1 }]);
      }
      return allAfStatus(scenario === "recorded PR" ? [recorded] : []);
    };
    const invocationsBefore = invoker.mock.calls.length;
    invoker.mockImplementationOnce(async (call) => {
      expect(statSync(call.cwd).isDirectory()).toBe(true);
      return readGlobalBoard();
    });
    const requestsBefore = gh.requests.length;
    const res = await api(
      "POST",
      `/prs/${encodeURIComponent(`${project.id}:${pr.number}`)}/merge`,
      {
        method: "rebase",
        ...(scenario === "ordinary with supplied SHA" ? { sha } : {}),
        commitTitle: "Supplied title",
        commitMessage: "Supplied message",
      },
    );

    expect(res.status).toBe(status);
    expect(invoker.mock.calls.slice(invocationsBefore)).toEqual([
      [{ argv: ["status", "--all", "--board"], kind: "read", cwd: join(home, "data") }],
    ]);
    const requests = gh.requests.slice(requestsBefore);
    if (errorCode) {
      expect(res.body).toMatchObject({ error: { code: errorCode } });
      expect(requests).toEqual(
        scenario === "reserved GitHub head"
          ? [expect.objectContaining({ method: "GET", path: remotePath })]
          : [],
      );
      expect(pr.pr?.merged).toBe(false);
    } else {
      expect(res.body).toEqual({ merged: true, sha: "merge-sha" });
      expect(requests.slice(0, 2)).toEqual([
        expect.objectContaining({ method: "GET", path: remotePath }),
        expect.objectContaining({
          method: "PUT",
          path: `${remotePath}/merge`,
          body: {
            merge_method: "rebase",
            sha,
            commit_title: "Supplied title",
            commit_message: "Supplied message",
          },
        }),
      ]);
      expect(pr.pr?.merged).toBe(true);
    }
  });

  it("rejects an AF PR already on GitHub before pr.opened is recorded", async () => {
    const headSha = "a".repeat(40);
    const pr = gh.addPr("af/019abcde-1234-789a-8bcd-0123456789ab", {}, { headSha });
    const remotePath = `/repos/acme/widgets/pulls/${pr.number}`;
    invoker
      .mockResolvedValueOnce(allAfStatus([]))
      .mockResolvedValueOnce(afStatus({ schema: "af-board/1", prs: [] }));

    const res = await api("POST", `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`, {
      sha: headSha,
    });

    expect(res.status).toBe(409);
    expect(res.body).toMatchObject({ error: { code: "af_pr_merge_required" } });
    expect(gh.requests).toContainEqual(
      expect.objectContaining({ method: "GET", path: remotePath }),
    );
    expect(gh.requests).not.toContainEqual(
      expect.objectContaining({ method: "PUT", path: `${remotePath}/merge` }),
    );
  });

  it.each(["caller-supplied", "observed"])(
    "keeps the %s SHA when a generic PR head moves",
    async (source) => {
      const expectedSha = "a".repeat(40);
      const movedSha = "b".repeat(40);
      const pr = gh.addPr("af/019abcde-1234-489a-8bcd-0123456789ab", {}, { headSha: expectedSha });
      const remotePath = `/repos/acme/widgets/pulls/${pr.number}`;
      const moveHead = () =>
        gh.touch(pr.number, (issue) => {
          if (issue.pr) issue.pr.headSha = movedSha;
        });
      if (source === "caller-supplied") {
        moveHead();
      } else {
        githubFetch.mockImplementationOnce(async (...args) => {
          const response = await gh.fetch(...args);
          moveHead();
          return response;
        });
      }

      const res = await api(
        "POST",
        `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`,
        {
          method: "rebase",
          ...(source === "caller-supplied" ? { sha: expectedSha } : {}),
        },
      );

      expect(res.status).toBe(409);
      expect(res.body).toMatchObject({ error: { code: "github_conflict" } });
      expect(gh.requests).toContainEqual(
        expect.objectContaining({
          method: "PUT",
          path: `${remotePath}/merge`,
          body: { merge_method: "rebase", sha: expectedSha },
        }),
      );
      expect(pr.pr?.merged).toBe(false);
    },
  );

  it("rejects a recorded AF PR with a moved head even before the app projects it", async () => {
    expect(server.services.projectionDb.getProjects()).toEqual([]);
    const currentHead = "a".repeat(40);
    const pr = gh.addPr("af/run-1", {}, { headSha: currentHead });
    const requestPath = `/repos/acme/widgets/pulls/${pr.number}/merge`;
    invoker.mockResolvedValueOnce(
      allAfStatus([
        {
          run: "run-1",
          sha: "b".repeat(40),
          url: `https://api.github.com/repos/ACME/Widgets/pulls/${pr.number}/`,
          merged: false,
        },
      ]),
    );

    const res = await api("POST", `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`, {
      method: "squash",
      sha: currentHead,
    });

    expect(res.status).toBe(409);
    expect(res.body).toMatchObject({ error: { code: "af_pr_merge_required" } });
    expect(invoker).toHaveBeenLastCalledWith(
      expect.objectContaining({ argv: ["status", "--all", "--board"], kind: "read" }),
    );
    expect(gh.requests).not.toContainEqual(
      expect.objectContaining({ path: requestPath, method: "PUT" }),
    );
    expect(pr.pr?.merged).toBe(false);
  });

  it("rejects an AF PR recorded in the checkout after project deregistration", async () => {
    const headSha = "b".repeat(40);
    const pr = gh.addPr("feature", {}, { headSha });
    invoker
      .mockResolvedValueOnce(afStatus({ schema: "af-board/1", projects: [] }))
      .mockResolvedValueOnce(
        afStatus({
          schema: "af-board/1",
          prs: [
            {
              run: "run-2",
              sha: headSha,
              url: `https://github.com/acme/widgets/pull/${pr.number}`,
              number: pr.number,
              merged: false,
            },
          ],
        }),
      );

    const res = await api("POST", `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`, {
      method: "squash",
      sha: headSha,
    });

    expect(res.status).toBe(409);
    expect(res.body).toMatchObject({ error: { code: "af_pr_merge_required" } });
    expect(invoker).toHaveBeenLastCalledWith({
      argv: ["status", "--board"],
      kind: "read",
      cwd: realpathSync(join(home, "widgets")),
    });
    expect(pr.pr?.merged).toBe(false);
  });

  it("does not merge when af status partially fails", async () => {
    const pr = gh.addPr("feature");
    invoker.mockResolvedValueOnce(
      afStatus({
        schema: "af-board/1",
        projects: [{ id: "af-project", path: join(home, "another-checkout"), error: "unreadable" }],
      }),
    );

    const res = await api(
      "POST",
      `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`,
      {},
    );

    expect(res.status).toBe(503);
    expect(res.body).toMatchObject({ error: { code: "af_pr_ownership_unavailable" } });
    expect(pr.pr?.merged).toBe(false);
  });

  it("does not merge when the target checkout's AF board read fails", async () => {
    const pr = gh.addPr("feature", {}, { headSha: "a".repeat(40) });
    invoker.mockResolvedValueOnce(allAfStatus([])).mockResolvedValueOnce({
      code: 1,
      stdout: "",
      stderr: "unreadable",
      timedOut: false,
    });

    const res = await api(
      "POST",
      `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`,
      {},
    );

    expect(res.status).toBe(503);
    expect(res.body).toMatchObject({ error: { code: "af_pr_ownership_unavailable" } });
    expect(invoker.mock.lastCall).toEqual([
      {
        argv: ["status", "--board"],
        kind: "read",
        cwd: realpathSync(join(home, "widgets")),
      },
    ]);
    expect(gh.requests).not.toContainEqual(
      expect.objectContaining({
        method: "PUT",
        path: `/repos/acme/widgets/pulls/${pr.number}/merge`,
      }),
    );
  });

  it.each([
    ["remote failure", { message: "Unavailable" }, 503, "github_error"],
    ["missing head", {}, 200, "github_pr_head_unavailable"],
    [
      "empty head ref",
      { head: { ref: "", sha: "a".repeat(40) } },
      200,
      "github_pr_head_unavailable",
    ],
    [
      "malformed head ref",
      { head: { ref: "feature[x", sha: "a".repeat(40) } },
      200,
      "github_pr_head_unavailable",
    ],
    [
      "invalid head SHA",
      { head: { ref: "feature", sha: "short" } },
      200,
      "github_pr_head_unavailable",
    ],
  ])("does not merge with %s from GitHub", async (_scenario, response, status, errorCode) => {
    const headSha = "a".repeat(40);
    const pr = gh.addPr("feature", {}, { headSha });
    const remotePath = `/repos/acme/widgets/pulls/${pr.number}`;
    const requestStart = githubFetch.mock.calls.length;
    githubFetch.mockResolvedValueOnce(Response.json(response, { status }));

    const res = await api("POST", `/prs/${encodeURIComponent(`${projectId}:${pr.number}`)}/merge`, {
      sha: headSha,
    });

    expect(res.status).toBe(502);
    expect(res.body).toMatchObject({ error: { code: errorCode } });
    expect(githubFetch.mock.calls.slice(requestStart)).toEqual([
      [expect.stringContaining(remotePath), expect.objectContaining({ method: "GET" })],
    ]);
  });

  it("exposes the agent tools through the registry", async () => {
    const tools = server.services.tools.list("agent").map((t) => t.name);
    expect(tools).toEqual(
      expect.arrayContaining([
        "create_pull_request",
        "attach_evidence",
        "comment_on_issue",
        "get_pr_status",
      ]),
    );
    expect(server.services.tools.list("pm").map((t) => t.name)).not.toContain(
      "create_pull_request",
    );
    const result = await server.services.tools.call(
      "get_pr_status",
      { number: 2 },
      {
        caller: "ui",
        role: "pm",
        sessionId: "pm-1",
        projectId,
        signal: new AbortController().signal,
      },
    );
    expect(result.isError).toBe(false);
    expect(JSON.parse(result.text)).toMatchObject({
      number: 2,
      state: "merged",
      checks: { state: "success" },
    });
    const local = await server.services.tools.call(
      "comment_on_issue",
      { number: 1, body: "hi" },
      {
        caller: "ui",
        role: "pm",
        sessionId: "pm-1",
        projectId: localId,
        signal: new AbortController().signal,
      },
    );
    expect(local).toMatchObject({ isError: true });
    // GitHub tools are not even listed for local-only projects.
    expect(local.text).toContain("Unknown tool");
    const pmLocal = server.services.tools
      .list("pm", { projectId: localId, sessionId: null })
      .map((t) => t.name);
    expect(pmLocal).not.toContain("get_pr_status");
    expect(pmLocal).not.toContain("list_issues");
    // One get_pr_status, shared by PMs and agents, next to the PM issue tools.
    const pmGithub = server.services.tools
      .list("pm", { projectId, sessionId: null })
      .map((t) => t.name);
    expect(pmGithub.filter((n) => n === "get_pr_status")).toHaveLength(1);
    expect(pmGithub).toEqual(expect.arrayContaining(["list_issues", "triage_issue"]));
  });

  it("reads every changed file of a large PR with its patch, once per head commit", async () => {
    const files: FakePrFile[] = Array.from({ length: 150 }, (_, i) => ({
      filename: `src/f${i}.ts`,
      status: "modified",
      additions: 1,
      deletions: 1,
      patch: `@@ -1 +1 @@\n-a${i}\n+b${i}`,
    }));
    // A pure rename: GitHub sends no patch.
    files.push({
      filename: "src/new.ts",
      previous_filename: "src/old.ts",
      status: "renamed",
      additions: 0,
      deletions: 0,
    });
    const pr = gh.addPr("codeden/big", { title: "Big change" }, { files });
    const id = encodeURIComponent(`${projectId}:${pr.number}`);
    const fileReads = () =>
      gh.requests.filter((r) => r.path.endsWith(`/pulls/${pr.number}/files`)).length;

    const details = GithubPrDetails.parse((await api("GET", `/prs/${id}`)).body);
    expect(details.files).toHaveLength(151);
    expect(details.changedFiles).toBe(151);
    expect(details.files[150]).toEqual({
      path: "src/new.ts",
      previousPath: "src/old.ts",
      status: "renamed",
      additions: 0,
      deletions: 0,
    });
    expect(details.files[0]).not.toHaveProperty("patch");
    expect(fileReads()).toBe(2); // 100 + 51

    // The factory's size check sees every file too.
    const factoryPr = await new GithubFactoryPort(server.services.github).prDetails(
      projectId,
      pr.number,
    );
    expect(changeSize(factoryPr)).toMatchObject({ files: 151, lines: 300 });

    const diff = GithubPrDiff.parse((await api("GET", `/prs/${id}/diff`)).body);
    expect(diff.headSha).toBe("sha-codeden/big-1");
    expect(diff.files).toHaveLength(151);
    expect(diff.files[120]?.patch).toBe(
      "diff --git a/src/f120.ts b/src/f120.ts\n--- a/src/f120.ts\n+++ b/src/f120.ts\n@@ -1 +1 @@\n-a120\n+b120\n",
    );
    expect(diff.files[150]?.patch).toBeNull();
    expect(fileReads()).toBe(2); // same head commit: read from memory

    gh.touch(pr.number, (i) => {
      if (i.pr) i.pr.headSha = "sha-codeden/big-2";
    });
    const moved = GithubPrDiff.parse((await api("GET", `/prs/${id}/diff`)).body);
    expect(moved.headSha).toBe("sha-codeden/big-2");
    expect(fileReads()).toBe(4); // a new head commit is read again

    expect((await api("GET", "/prs/not-an-id/diff")).status).toBe(400);
  });
});
