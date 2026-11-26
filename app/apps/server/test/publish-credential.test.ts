import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { agentEnv } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import { createAfInvoker } from "../src/af/invoke";
import { ProjectionDb } from "../src/af/projection-db";
import {
  CODEDEN_GIT_CREDENTIAL_FILE_ENV,
  loadPublishCredential,
  PUBLISH_CREDENTIAL_REDACTION,
  PublishCredentialError,
} from "../src/af/publish-credential";
import { markLoginShellPathApplied, resetLoginShellPathApplied } from "../src/af/tools";
import { openDatabase } from "../src/db/client";
import { projects, sessions } from "../src/db/schema";
import { HostModeError } from "../src/host";
import { startRunnerProcess } from "../src/runner/launcher";
import { startServer } from "../src/server";

const SYNTHETIC_TOKEN = "ghp_SyntheticCd5PublishToken99887766554433221100";
const PROJECT_ID = "proj-cd5-publish";
const AF_RUN = "run-0197-cd5-publish";

function writeExecutable(filePath: string, content: string): string {
  mkdirSync(dirname(filePath), { recursive: true });
  writeFileSync(filePath, content, "utf8");
  chmodSync(filePath, 0o755);
  return filePath;
}

function writeCredentialFile(filePath: string, content: string, mode = 0o400): string {
  mkdirSync(dirname(filePath), { recursive: true });
  writeFileSync(filePath, content, "utf8");
  chmodSync(filePath, mode);
  return filePath;
}

function writeToolsLock(stateRoot: string, afPath: string): void {
  mkdirSync(stateRoot, { recursive: true });
  writeFileSync(
    join(stateRoot, "tools.lock.json"),
    JSON.stringify({
      schema: 1,
      af: { path: afPath, sha256: "cd5-stub-sha256", version: "2.0.0-stub" },
      providers: { claude: null, codex: null },
      path_env: "/usr/local/bin:/usr/bin:/bin",
    }),
    "utf8",
  );
}

function initGitRepo(repoDir: string, remoteUrl = "https://github.com/example/cd5-repo.git"): void {
  mkdirSync(repoDir, { recursive: true });
  execFileSync("git", ["init", "-q"], { cwd: repoDir });
  execFileSync("git", ["remote", "add", "origin", remoteUrl], { cwd: repoDir });
}

function makeBoardSnapshot(repoDir: string, worktreeDir: string) {
  return {
    schema: "af-board/1" as const,
    projects: [
      {
        id: PROJECT_ID,
        path: repoDir,
        board: {
          runs: [
            {
              run: AF_RUN,
              desired: "live" as const,
              intent_pending: false,
              origin: "card:cd5-1",
              request_id: "af-req-cd5-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: worktreeDir,
            },
          ],
          cards: [
            {
              key: "card:cd5-1",
              origin: "card:cd5-1",
              title: "CD-5 Publish Credential Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-cd5-1",
              run: AF_RUN,
              card_state: "WORKING",
            },
          ],
          prs: [],
        },
      },
    ],
    global: { hold: null, roles: [] },
  };
}

function envContainsValue(
  env: Readonly<Record<string, string | undefined>>,
  needle: string,
): boolean {
  return Object.entries(env).some(
    ([key, value]) => key.includes(needle) || (typeof value === "string" && value.includes(needle)),
  );
}

describe("CD-5 publish-only Git credential injection and startup guards (§5.2, §11.2)", () => {
  const tempDirs: string[] = [];
  const cleanups: Array<() => void | Promise<void>> = [];
  const savedEnvValues = new Map<string, string | undefined>();

  function setEnv(key: string, value: string | undefined): void {
    if (!savedEnvValues.has(key)) {
      savedEnvValues.set(key, process.env[key]);
    }
    if (value === undefined) {
      delete process.env[key];
    } else {
      process.env[key] = value;
    }
  }

  function mkDir(prefix = "cd5-publish-cred-"): string {
    const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
    tempDirs.push(dir);
    return dir;
  }

  afterEach(async () => {
    resetLoginShellPathApplied();
    for (const fn of cleanups.splice(0).reverse()) {
      await fn();
    }
    for (const [key, prev] of savedEnvValues.entries()) {
      if (prev === undefined) {
        delete process.env[key];
      } else {
        process.env[key] = prev;
      }
    }
    savedEnvValues.clear();
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("injects the synthetic token ONLY into af publish child env, works with git credential fill for github.com only, redacts child output and server logs, and keeps 0 occurrences in process.env, runner, worker, af-calls.jsonl, remote URL, and .git/config", async () => {
    const root = mkDir();
    const etcDir = join(root, "etc-afdesk");
    const dataVolume = join(root, "data-vol");
    const homeDir = join(dataVolume, "desk-home");
    const stateRoot = join(dataVolume, "af-state");
    const repoDir = join(dataVolume, "repos", "demo");
    const worktreeDir = join(dataVolume, "repos", "wt-1");
    const credFile = writeCredentialFile(
      join(etcDir, "git-credential"),
      `${SYNTHETIC_TOKEN}\n`,
      0o400,
    );
    const captureDir = join(root, "captures");
    mkdirSync(captureDir, { recursive: true });
    mkdirSync(homeDir, { recursive: true });
    mkdirSync(worktreeDir, { recursive: true });
    initGitRepo(repoDir);

    const fakeAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/usr/bin/env node
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const args = process.argv.slice(2);
const verb = args[0] || "unknown";
const captureDir = ${JSON.stringify(captureDir)};

if (verb === "host" && args[1] === "id") {
  process.stdout.write("host-cd5-test\\n");
  process.exit(0);
}
if (verb === "state-root") {
  process.stdout.write(JSON.stringify({ resolved: ${JSON.stringify(stateRoot)} }) + "\\n");
  process.exit(0);
}
if (verb === "status") {
  fs.writeFileSync(path.join(captureDir, "status-env.json"), JSON.stringify(process.env), "utf8");
  process.stdout.write(JSON.stringify(${JSON.stringify(makeBoardSnapshot(repoDir, worktreeDir))}) + "\\n");
  process.exit(0);
}

const fileName = verb + "-env.json";
fs.writeFileSync(path.join(captureDir, fileName), JSON.stringify(process.env), "utf8");

if (verb === "publish") {
  const ghFill = execFileSync("git", ["credential", "fill"], {
    input: "protocol=https\\nhost=github.com\\n\\n",
    encoding: "utf8",
    env: process.env,
  });
  fs.writeFileSync(path.join(captureDir, "git-fill-github.txt"), ghFill, "utf8");
  let otherFill = "";
  try {
    otherFill = execFileSync("git", ["credential", "fill"], {
      input: "protocol=https\\nhost=evil.example\\n\\n",
      encoding: "utf8",
      env: process.env,
    });
  } catch (err) {
    otherFill = "FAILED:" + String(err.status ?? 1);
  }
  fs.writeFileSync(path.join(captureDir, "git-fill-other.txt"), otherFill, "utf8");
  process.stdout.write("published ok raw=" + process.env.GH_TOKEN + "\\n");
  process.stderr.write("debug leaked=" + process.env.GH_TOKEN + " encoded=" + encodeURIComponent(process.env.GH_TOKEN || "") + "\\n");
  process.exit(0);
}

process.stdout.write(JSON.stringify({ ok: true, verb }) + "\\n");
`,
    );

    writeToolsLock(stateRoot, fakeAf);
    markLoginShellPathApplied();
    setEnv("AGENT_FLOW_STATE_ROOT", stateRoot);
    setEnv(CODEDEN_GIT_CREDENTIAL_FILE_ENV, credFile);

    const serverLogs: string[] = [];
    const projectionDb = new ProjectionDb(join(root, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(repoDir, worktreeDir));
    cleanups.push(() => projectionDb.close());

    const token = "cd5-install-token-0123456789abcdef";
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb,
      publishCredential: {
        dataVolumeRoot: dataVolume,
      },
      log: (msg) => {
        serverLogs.push(msg);
      },
    });
    cleanups.push(() => server.close());

    expect(envContainsValue(process.env, SYNTHETIC_TOKEN)).toBe(false);

    const authHeaders = {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    };

    const publishRes = await fetch(`${server.url}/api/af/publish`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ project: PROJECT_ID, run: AF_RUN }),
    });
    expect(publishRes.status).toBe(200);
    const publishBody = (await publishRes.json()) as {
      code: number;
      stdout: string;
      stderr: string;
    };
    expect(publishBody.code).toBe(0);
    expect(publishBody.stdout).not.toContain(SYNTHETIC_TOKEN);
    expect(publishBody.stdout).toContain(PUBLISH_CREDENTIAL_REDACTION);
    expect(publishBody.stderr).not.toContain(SYNTHETIC_TOKEN);
    expect(publishBody.stderr).not.toContain(encodeURIComponent(SYNTHETIC_TOKEN));
    expect(publishBody.stderr).toContain(PUBLISH_CREDENTIAL_REDACTION);

    const publishEnv = JSON.parse(
      readFileSync(join(captureDir, "publish-env.json"), "utf8"),
    ) as Record<string, string>;
    expect(publishEnv.GH_TOKEN).toBe(SYNTHETIC_TOKEN);
    expect(publishEnv.GIT_TERMINAL_PROMPT).toBe("0");
    expect(publishEnv[CODEDEN_GIT_CREDENTIAL_FILE_ENV]).toBeUndefined();
    const configCount = Number.parseInt(publishEnv.GIT_CONFIG_COUNT ?? "0", 10);
    expect(configCount).toBeGreaterThanOrEqual(2);
    const gitConfigPairs: Array<[string, string]> = [];
    for (let i = 0; i < configCount; i += 1) {
      gitConfigPairs.push([
        publishEnv[`GIT_CONFIG_KEY_${i}`] ?? "",
        publishEnv[`GIT_CONFIG_VALUE_${i}`] ?? "",
      ]);
    }
    expect(gitConfigPairs).toContainEqual(["credential.helper", ""]);
    const scopedHelper = gitConfigPairs.find(([k]) => k === "credential.https://github.com.helper");
    expect(scopedHelper).toBeDefined();
    expect(scopedHelper?.[1]).not.toContain(SYNTHETIC_TOKEN);

    const gitFillGithub = readFileSync(join(captureDir, "git-fill-github.txt"), "utf8");
    expect(gitFillGithub).toContain("username=x-access-token");
    expect(gitFillGithub).toContain(`password=${SYNTHETIC_TOKEN}`);
    const gitFillOther = readFileSync(join(captureDir, "git-fill-other.txt"), "utf8");
    expect(gitFillOther).not.toContain(SYNTHETIC_TOKEN);

    const pauseRes = await fetch(`${server.url}/api/af/pause`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ project: PROJECT_ID, run: AF_RUN }),
    });
    expect(pauseRes.status).toBe(200);
    const pauseEnv = JSON.parse(readFileSync(join(captureDir, "pause-env.json"), "utf8")) as Record<
      string,
      string
    >;
    expect(envContainsValue(pauseEnv, SYNTHETIC_TOKEN)).toBe(false);
    expect(pauseEnv.GH_TOKEN).toBeUndefined();
    expect(pauseEnv.AF_PUBLISH_GIT_PASSWORD).toBeUndefined();

    expect(server.afInvoker).toBeDefined();
    const scopeResult =
      typeof server.afInvoker === "function"
        ? await server.afInvoker({
            argv: ["scope", "exec", "--run", AF_RUN, "--", "echo", "hi"],
            cwd: repoDir,
            kind: "write",
          })
        : await server.afInvoker?.af({
            argv: ["scope", "exec", "--run", AF_RUN, "--", "echo", "hi"],
            cwd: repoDir,
            kind: "write",
          });
    expect(scopeResult?.code).toBe(0);
    const scopeEnv = JSON.parse(readFileSync(join(captureDir, "scope-env.json"), "utf8")) as Record<
      string,
      string
    >;
    expect(envContainsValue(scopeEnv, SYNTHETIC_TOKEN)).toBe(false);

    if (existsSync(join(captureDir, "status-env.json"))) {
      const statusEnv = JSON.parse(
        readFileSync(join(captureDir, "status-env.json"), "utf8"),
      ) as Record<string, string>;
      expect(envContainsValue(statusEnv, SYNTHETIC_TOKEN)).toBe(false);
    }

    const callsLogPath = join(homeDir, "af-calls.jsonl");
    const callsLog = readFileSync(callsLogPath, "utf8");
    expect(callsLog).toContain('"publish"');
    expect(callsLog).not.toContain(SYNTHETIC_TOKEN);

    expect(serverLogs.join("\n")).not.toContain(SYNTHETIC_TOKEN);
    expect(envContainsValue(process.env, SYNTHETIC_TOKEN)).toBe(false);

    const remoteUrl = execFileSync("git", ["remote", "get-url", "origin"], {
      cwd: repoDir,
      encoding: "utf8",
    });
    expect(remoteUrl).not.toContain(SYNTHETIC_TOKEN);
    const gitConfig = readFileSync(join(repoDir, ".git", "config"), "utf8");
    expect(gitConfig).not.toContain(SYNTHETIC_TOKEN);
  });

  it("isolates spawned runner and worker environments from the loaded publish credential", async () => {
    const root = mkDir();
    const etcDir = join(root, "etc-afdesk");
    const dataVolume = join(root, "data-vol");
    const homeDir = join(dataVolume, "desk-home");
    mkdirSync(homeDir, { recursive: true });
    const credFile = writeCredentialFile(
      join(etcDir, "git-credential"),
      `${SYNTHETIC_TOKEN}\n`,
      0o400,
    );
    setEnv(CODEDEN_GIT_CREDENTIAL_FILE_ENV, credFile);

    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token: "cd5-runner-isolation-token-0123456789",
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      publishCredential: {
        dataVolumeRoot: dataVolume,
      },
    });
    cleanups.push(() => server.close());

    const runnerEnvOut = join(root, "runner-env.json");
    const runnerLockFile = join(homeDir, "runner", "runner.json");
    const fakeRunner = writeExecutable(
      join(root, "bin", "fake-runner.cjs"),
      `#!/usr/bin/env node
const fs = require("node:fs");
const path = require("node:path");
fs.writeFileSync(${JSON.stringify(runnerEnvOut)}, JSON.stringify(process.env), "utf8");
const lockFile = ${JSON.stringify(runnerLockFile)};
fs.mkdirSync(path.dirname(lockFile), { recursive: true });
fs.writeFileSync(lockFile, JSON.stringify({
  pid: process.pid,
  port: 49999,
  token: "r".repeat(32),
  version: "0.0.0-test",
  protocolVersion: 1,
  runnerId: "cd5-fake-runner",
  startedAt: new Date().toISOString(),
}), "utf8");
setTimeout(() => process.exit(0), 5000);
`,
    );
    const runnerLock = await startRunnerProcess({
      launch: { command: process.execPath, args: [fakeRunner] },
      home: homeDir,
      lockFile: runnerLockFile,
      timeouts: { slowAfterMs: 5_000, timeoutMs: 10_000 },
    });
    cleanups.push(() => {
      try {
        process.kill(runnerLock.pid, "SIGTERM");
      } catch {}
    });

    const runnerEnv = JSON.parse(readFileSync(runnerEnvOut, "utf8")) as Record<string, string>;
    expect(envContainsValue(runnerEnv, SYNTHETIC_TOKEN)).toBe(false);
    expect(runnerEnv.GH_TOKEN).toBeUndefined();
    expect(runnerEnv.AF_PUBLISH_GIT_PASSWORD).toBeUndefined();

    const workerFilteredEnv = agentEnv({}, runnerEnv);
    expect(envContainsValue(workerFilteredEnv, SYNTHETIC_TOKEN)).toBe(false);
    expect(envContainsValue(process.env, SYNTHETIC_TOKEN)).toBe(false);
  });

  it("redacts the synthetic token from server logs when an af error message echoes it", async () => {
    const root = mkDir();
    const etcDir = join(root, "etc-afdesk");
    const dataVolume = join(root, "data-vol");
    const homeDir = join(dataVolume, "desk-home");
    mkdirSync(homeDir, { recursive: true });
    const credFile = writeCredentialFile(
      join(etcDir, "git-credential"),
      `${SYNTHETIC_TOKEN}\n`,
      0o400,
    );
    const serverLogs: string[] = [];

    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token: "cd5-log-redact-token-0123456789",
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      publishCredential: {
        file: credFile,
        dataVolumeRoot: dataVolume,
      },
      hostId: async () => {
        throw new Error(`upstream auth failed with ${SYNTHETIC_TOKEN}`);
      },
      log: (msg) => {
        serverLogs.push(msg);
      },
    });
    cleanups.push(() => server.close());

    await new Promise((resolve) => setTimeout(resolve, 100));
    const joined = serverLogs.join("\n");
    expect(joined).toContain("Failed to resolve AF host ID");
    expect(joined).toContain(PUBLISH_CREDENTIAL_REDACTION);
    expect(joined).not.toContain(SYNTHETIC_TOKEN);
  });

  it("never leaks the token via handle serialization, onLine streaming, or incident publish", async () => {
    const root = mkDir();
    const credFile = writeCredentialFile(join(root, "etc", "cred"), `${SYNTHETIC_TOKEN}\n`, 0o400);
    const handle = loadPublishCredential({
      file: credFile,
      dataVolumeRoot: join(root, "data"),
      forbiddenRoots: [join(root, "home")],
    });
    expect(handle).toBeDefined();
    expect(JSON.stringify(handle)).not.toContain(SYNTHETIC_TOKEN);
    expect(String(handle)).not.toContain(SYNTHETIC_TOKEN);

    const stateRoot = join(root, "state");
    const homeDir = join(root, "home");
    const envDumpFile = join(root, "incident-env.json");
    const fakeAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/usr/bin/env node
const fs = require("node:fs");
const args = process.argv.slice(2);
if (args[0] === "incident") {
  fs.writeFileSync(${JSON.stringify(envDumpFile)}, JSON.stringify(process.env), "utf8");
  process.stdout.write("incident ok\\n");
  process.exit(0);
}
process.stdout.write("line1 " + (process.env.GH_TOKEN || "") + "\\n");
process.stderr.write("err " + (process.env.GH_TOKEN || "") + "\\n");
`,
    );
    writeToolsLock(stateRoot, fakeAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      stateRoot,
      env: { HOME: homeDir, PATH: process.env.PATH, AGENT_FLOW_STATE_ROOT: stateRoot },
      publishCredential: handle,
    });

    const incidentRes = await invoker.af({
      argv: ["incident", "publish", "--id", "inc-1"],
      cwd: root,
      kind: "write",
    });
    expect(incidentRes.code).toBe(0);
    const incidentEnv = JSON.parse(readFileSync(envDumpFile, "utf8")) as Record<string, string>;
    expect(envContainsValue(incidentEnv, SYNTHETIC_TOKEN)).toBe(false);

    const streamedLines: string[] = [];
    const pubRes = await invoker.af({
      argv: ["--project", "p1", "publish", "--run", "r1"],
      cwd: root,
      kind: "write",
      onLine: (line) => streamedLines.push(line),
    });
    expect(pubRes.code).toBe(0);
    expect(streamedLines.join("\n")).not.toContain(SYNTHETIC_TOKEN);
    expect(streamedLines.join("\n")).toContain(PUBLISH_CREDENTIAL_REDACTION);
    expect(pubRes.stdout).not.toContain(SYNTHETIC_TOKEN);
    expect(pubRes.stderr).not.toContain(SYNTHETIC_TOKEN);
  });

  it("refuses server startup when credential file lies inside data volume, dataDir, stateRoot, registered repo/worktree, or any git repo — directly or via symlink", async () => {
    const root = mkDir();
    const dataVolume = join(root, "data");
    const homeDir = join(dataVolume, "desk-home");
    const stateRoot = join(root, "af-state");
    const repoDir = join(root, "repos", "registered");
    const worktreeDir = join(root, "repos", "wt-registered");
    const unregisteredGitRepo = join(root, "unregistered-git");
    const etcDir = join(root, "etc");
    mkdirSync(homeDir, { recursive: true });
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(worktreeDir, { recursive: true });
    mkdirSync(etcDir, { recursive: true });
    initGitRepo(repoDir);
    initGitRepo(unregisteredGitRepo);

    const seedDb = openDatabase(join(homeDir, "agentflow.db"));
    const nowIso = new Date().toISOString();
    seedDb.db
      .insert(projects)
      .values({
        id: "proj-guard-1",
        kind: "local",
        name: "Guarded Repo",
        slug: "guarded-repo",
        path: repoDir,
        isGitRepo: true,
        defaultBranch: "main",
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .run();
    seedDb.db
      .insert(sessions)
      .values({
        id: "sess-guard-1",
        projectId: "proj-guard-1",
        role: "agent",
        startedBy: { kind: "user" },
        purpose: "guard",
        workKey: "task:guard",
        scope: { projectId: "proj-guard-1" },
        provider: "codex",
        autonomy: "supervised",
        status: "idle",
        cwd: worktreeDir,
        worktreePath: worktreeDir,
        title: "Guard session",
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .run();
    seedDb.close();

    const insideDataVol = writeCredentialFile(join(dataVolume, "secret.token"), SYNTHETIC_TOKEN);
    const insideHome = writeCredentialFile(join(homeDir, "secret.token"), SYNTHETIC_TOKEN);
    const insideStateRoot = writeCredentialFile(join(stateRoot, "secret.token"), SYNTHETIC_TOKEN);
    const insideRepo = writeCredentialFile(join(repoDir, "secret.token"), SYNTHETIC_TOKEN);
    const insideWorktree = writeCredentialFile(join(worktreeDir, "secret.token"), SYNTHETIC_TOKEN);
    const insideUnregisteredGit = writeCredentialFile(
      join(unregisteredGitRepo, "nested", "secret.token"),
      SYNTHETIC_TOKEN,
    );
    const validOutside = writeCredentialFile(join(etcDir, "real.token"), SYNTHETIC_TOKEN);

    const symlinkToDataVol = join(etcDir, "link-to-data.token");
    symlinkSync(insideDataVol, symlinkToDataVol);

    const symlinkToRepo = join(etcDir, "link-to-repo.token");
    symlinkSync(insideRepo, symlinkToRepo);

    const symlinkInsideDataToOutside = join(dataVolume, "link-inside-data.token");
    symlinkSync(validOutside, symlinkInsideDataToOutside);

    setEnv("AGENT_FLOW_STATE_ROOT", stateRoot);

    const forbiddenPaths = [
      insideDataVol,
      insideHome,
      insideStateRoot,
      insideRepo,
      insideWorktree,
      insideUnregisteredGit,
      symlinkToDataVol,
      symlinkToRepo,
      symlinkInsideDataToOutside,
    ];

    for (const badPath of forbiddenPaths) {
      await expect(
        startServer({
          port: 0,
          dataDir: homeDir,
          token: "guard-test-token-0123456789",
          runner: false,
          secrets: "memory",
          checkSetupOnStart: false,
          publishCredential: {
            file: badPath,
            dataVolumeRoot: dataVolume,
          },
        }),
      ).rejects.toSatisfy(
        (err: unknown) =>
          err instanceof PublishCredentialError && err.code === "publish_credential_forbidden_path",
      );
    }
  });

  it("refuses startup on overly permissive file permissions, relative paths, missing files, or invalid token content", async () => {
    const root = mkDir();
    const etcDir = join(root, "etc");
    const homeDir = join(root, "data", "home");
    mkdirSync(etcDir, { recursive: true });
    mkdirSync(homeDir, { recursive: true });

    if (process.platform !== "win32") {
      for (const badMode of [0o644, 0o440, 0o660, 0o604]) {
        const badPermFile = writeCredentialFile(
          join(etcDir, `cred-${badMode.toString(8)}.token`),
          SYNTHETIC_TOKEN,
          badMode,
        );
        await expect(
          startServer({
            port: 0,
            dataDir: homeDir,
            token: "perm-test-token-0123456789",
            runner: false,
            secrets: "memory",
            checkSetupOnStart: false,
            publishCredential: { file: badPermFile, dataVolumeRoot: join(root, "data") },
          }),
        ).rejects.toSatisfy(
          (err: unknown) =>
            err instanceof PublishCredentialError &&
            err.code === "publish_credential_permissions_too_open",
        );
      }
    }

    const emptyFile = writeCredentialFile(join(etcDir, "empty.token"), "   \n", 0o400);
    await expect(
      startServer({
        port: 0,
        dataDir: homeDir,
        token: "empty-test-token-0123456789",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        publishCredential: { file: emptyFile, dataVolumeRoot: join(root, "data") },
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof PublishCredentialError && err.code === "publish_credential_invalid_content",
    );

    const multiLineFile = writeCredentialFile(
      join(etcDir, "multiline.token"),
      `${SYNTHETIC_TOKEN}\nextra-line\n`,
      0o400,
    );
    await expect(
      startServer({
        port: 0,
        dataDir: homeDir,
        token: "multiline-test-token-0123456789",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        publishCredential: { file: multiLineFile, dataVolumeRoot: join(root, "data") },
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof PublishCredentialError && err.code === "publish_credential_invalid_content",
    );

    await expect(
      startServer({
        port: 0,
        dataDir: homeDir,
        token: "rel-test-token-0123456789",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        publishCredential: { file: "relative/git-credential", dataVolumeRoot: join(root, "data") },
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof PublishCredentialError && err.code === "publish_credential_invalid_path",
    );

    await expect(
      startServer({
        port: 0,
        dataDir: homeDir,
        token: "missing-test-token-0123456789",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        publishCredential: {
          file: join(etcDir, "does-not-exist"),
          dataVolumeRoot: join(root, "data"),
        },
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof PublishCredentialError && err.code === "publish_credential_unreadable",
    );
  });

  it("blocks POST /api/af/publish in boot-hold mode (409 host_boot_hold) and refuses startup in quarantine mode even with a valid publish credential", async () => {
    const root = mkDir();
    const etcDir = join(root, "etc");
    const dataVolume = join(root, "data");
    const homeDir = join(dataVolume, "home");
    const stateRoot = join(dataVolume, "state");
    const repoDir = join(dataVolume, "repos", "demo");
    const worktreeDir = join(dataVolume, "repos", "wt-1");
    mkdirSync(homeDir, { recursive: true });
    mkdirSync(worktreeDir, { recursive: true });
    initGitRepo(repoDir);

    const credFile = writeCredentialFile(
      join(etcDir, "git-credential"),
      `${SYNTHETIC_TOKEN}\n`,
      0o400,
    );
    const modeFile = join(root, "host-mode");
    writeFileSync(modeFile, "quarantine\n", "utf8");

    await expect(
      startServer({
        port: 0,
        dataDir: homeDir,
        token: "quarantine-token-0123456789",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        afdeskFlags: { headlessHost: true },
        host: { modeFile },
        publishCredential: { file: credFile, dataVolumeRoot: dataVolume },
      }),
    ).rejects.toThrow(HostModeError);

    writeFileSync(modeFile, "boot-hold\n", "utf8");
    const publishMarker = join(root, "publish-should-not-run");
    const fakeAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/usr/bin/env node
const fs = require("node:fs");
const args = process.argv.slice(2);
if (args[0] === "publish") {
  fs.writeFileSync(${JSON.stringify(publishMarker)}, "RAN", "utf8");
}
if (args[0] === "host" && args[1] === "id") {
  process.stdout.write("host-cd5-boothold\\n");
  process.exit(0);
}
process.stdout.write(JSON.stringify(${JSON.stringify(makeBoardSnapshot(repoDir, worktreeDir))}) + "\\n");
`,
    );
    writeToolsLock(stateRoot, fakeAf);
    markLoginShellPathApplied();
    setEnv("AGENT_FLOW_STATE_ROOT", stateRoot);

    const projectionDb = new ProjectionDb(join(root, "projection-bh.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(repoDir, worktreeDir));
    cleanups.push(() => projectionDb.close());

    const token = "boot-hold-publish-token-0123456789";
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: true },
      host: { modeFile },
      projectionDb,
      publishCredential: { file: credFile, dataVolumeRoot: dataVolume },
    });
    cleanups.push(() => server.close());

    const res = await fetch(`${server.url}/api/af/publish`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ project: PROJECT_ID, run: AF_RUN }),
    });
    expect(res.status).toBe(409);
    expect(await res.json()).toMatchObject({ error: { code: "host_boot_hold" } });
    expect(existsSync(publishMarker)).toBe(false);
  });
});
