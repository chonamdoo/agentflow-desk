import { execFile } from "node:child_process";
import { accessSync, constants, mkdtempSync, rmdirSync, writeFileSync } from "node:fs";
import { delimiter, dirname, isAbsolute, join } from "node:path";
import { promisify } from "node:util";
import { AfProjectRegistration } from "@codeden/contracts";
import { startE2eServer } from "./server";

const runFile = promisify(execFile);

interface NativeBoard {
  schema: "af-board/1";
  cards: { key: string; run: string | null; card_state: string }[];
  runs: { run: string; desired: string; attempt: { n: number } | null }[];
  control: { hold: { mode: string; scope: string; drained: boolean } | null };
}

export async function startAfSeamServer() {
  const seamBin = process.env.AF_SEAM_BIN;
  const cgroupParent = process.env.AF_TEST_CGROUP_ROOT;
  if (!seamBin || !isAbsolute(seamBin)) {
    throw new Error("Set AF_SEAM_BIN to the absolute path of the integrated AF test-seams build");
  }
  if (process.platform !== "linux" || !cgroupParent || !isAbsolute(cgroupParent)) {
    throw new Error("Real AF C13 needs Linux and AF_TEST_CGROUP_ROOT set to a delegated cgroup v2");
  }
  accessSync(seamBin, constants.X_OK);
  const scopeRoot = mkdtempSync(join(cgroupParent, "afdesk-c13-"));
  let afEnv: NodeJS.ProcessEnv = {};
  try {
    const server = await startE2eServer({
      useAfStub: false,
      pinPath: true,
      env: (base, e2eEnv) => {
        afEnv = {
          PATH: [dirname(process.execPath), "/usr/bin", "/bin"].join(delimiter),
          HOME: join(base, "user-home"),
          XDG_DATA_HOME: e2eEnv.XDG_DATA_HOME,
          XDG_CONFIG_HOME: e2eEnv.XDG_CONFIG_HOME,
          XDG_STATE_HOME: e2eEnv.XDG_STATE_HOME,
          XDG_CACHE_HOME: e2eEnv.XDG_CACHE_HOME,
          AGENT_FLOW_STATE_ROOT: e2eEnv.AGENT_FLOW_STATE_ROOT,
          GIT_CONFIG_NOSYSTEM: "1",
          GIT_CONFIG_GLOBAL: "/dev/null",
          GIT_TERMINAL_PROMPT: "0",
          LC_ALL: "C",
        };
        return {
          ...afEnv,
          CODEDEN_HOME: e2eEnv.CODEDEN_HOME,
          CODEDEN_UPDATE_CHECK: e2eEnv.CODEDEN_UPDATE_CHECK,
          AFDESK_TEST: e2eEnv.AFDESK_TEST,
        };
      },
    });
    const af = async (argv: string[], cwd = server.repo) =>
      (await runFile(server.afBin, argv, { cwd, env: afEnv, timeout: 30_000 })).stdout;
    const readBoard = async () => JSON.parse(await af(["status", "--board"])) as NativeBoard;
    try {
      const manifest = { name: "demo-repo", version: "1.0.0" };
      writeFileSync(
        join(server.repo, "package-lock.json"),
        JSON.stringify({
          ...manifest,
          lockfileVersion: 3,
          requires: true,
          packages: { "": manifest },
        }),
      );
      const git = (argv: string[]) => runFile("git", argv, { cwd: server.repo, env: afEnv });
      await git(["add", "--", "package-lock.json"]);
      await git(["commit", "-m", "Declare the fixture package lock"]);
      const scope = JSON.parse(await af(["scope", "init", "--root", scopeRoot], server.home));
      if (scope.grade !== "A") throw new Error(`AF C13 requires grade A: ${JSON.stringify(scope)}`);
      await af(["install", "--ci"]);
      const registration = AfProjectRegistration.parse(
        JSON.parse(await af(["project", "add", server.repo], server.home)),
      );
      if (registration.kit.action === "blocked") {
        throw new Error(
          `AF C13 fixture kit could not be registered: ${JSON.stringify(registration)}`,
        );
      }
      return {
        ...server,
        project: registration.project,
        readBoard,
        async stop() {
          try {
            const board = await readBoard();
            for (const row of board.runs) {
              if (["live", "paused", "held"].includes(row.desired)) {
                await af(["abort", "--run", row.run]);
              }
            }
            await af(["reconcile", "--end-workers"]);
          } finally {
            try {
              await server.stop();
            } finally {
              rmdirSync(scopeRoot);
            }
          }
        },
      };
    } catch (error) {
      await server.stop();
      throw error;
    }
  } catch (error) {
    rmdirSync(scopeRoot);
    throw error;
  }
}
