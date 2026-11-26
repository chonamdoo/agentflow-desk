import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseAgyModelsOutput, readAgyAuth } from "@codeden/providers";
import { base, type CheckEnv, type CheckResult, installFix } from "./check-base";
import { loginFix, lookupTool, runDetail } from "./tool-lookup";

function scratchDir(): string {
  const dir = join(tmpdir(), "codeden-agy-probe");
  mkdirSync(dir, { recursive: true });
  return dir;
}

export async function checkAgy({
  exec,
  locate,
  shell,
  platform,
  userHome,
  env,
}: CheckEnv): Promise<CheckResult> {
  const tool = await lookupTool(locate, "agy", base("agy"), {
    message: "Antigravity (agy) is not installed",
    fix: installFix("agy", platform),
  });
  if (!tool.found) return tool.result;
  const installed = {
    ...base("agy"),
    ...tool.extra,
    installed: true,
    version: tool.version,
    executablePath: tool.path,
  };
  const login = loginFix("agy", shell, tool.path);
  const run = await exec(tool.path, ["models"], { timeoutMs: 10_000, cwd: scratchDir() });
  const auth = readAgyAuth({
    ...(userHome ? { home: userHome } : {}),
    env: env ?? process.env,
  });
  if (
    !run.notFound &&
    !run.timedOut &&
    run.code === 0 &&
    parseAgyModelsOutput(run.stdout).length > 0
  ) {
    return {
      ...installed,
      loggedIn: true,
      authMethod: auth.authMethod ?? "agy-cli",
      account: auth.account,
      state: "ok",
      message: "Signed in",
    };
  }
  if (!run.notFound && !run.timedOut && run.code !== 0) {
    return {
      ...installed,
      loggedIn: false,
      state: "missing",
      message: "Not signed in to Antigravity (agy)",
      detail: runDetail("agy models", run),
      fix: login,
    };
  }
  if (auth.loggedIn === true) {
    return {
      ...installed,
      loggedIn: true,
      authMethod: auth.authMethod ?? "agy-cli",
      account: auth.account,
      state: "ok",
      message: "Signed in",
    };
  }
  if (auth.loggedIn === null) {
    return {
      ...installed,
      loggedIn: null,
      authMethod: auth.authMethod,
      account: auth.account,
      state: "warning",
      message: "Could not confirm Antigravity (agy) login",
      detail: auth.note ?? runDetail("agy models", run),
      fix: login,
    };
  }
  return {
    ...installed,
    loggedIn: false,
    state: "missing",
    message: "Not signed in to Antigravity (agy)",
    ...(!run.notFound ? { detail: runDetail("agy models", run) } : {}),
    fix: login,
  };
}
