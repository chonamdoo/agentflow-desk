import {
  AGY_EXTERNAL_ONLY_MESSAGE,
  AGY_EXTERNAL_ONLY_POLICY,
  AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
  readAgyAuth,
} from "@codeden/providers";
import { base, type CheckEnv, type CheckResult, installFix } from "./check-base";
import { lookupTool } from "./tool-lookup";

export async function checkAgy({
  locate,
  platform,
  userHome,
  env,
}: CheckEnv): Promise<CheckResult> {
  const tool = await lookupTool(
    locate,
    "agy",
    base("agy"),
    {
      message: `Antigravity (agy) is not installed (${AGY_EXTERNAL_ONLY_POLICY})`,
      fix: installFix("agy", platform),
    },
    { validate: async () => ({ ok: true, version: null }) },
  );
  if (!tool.found) {
    return {
      ...tool.result,
      detail: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
    };
  }
  const auth = readAgyAuth({
    ...(userHome ? { home: userHome } : {}),
    env: env ?? process.env,
  });
  return {
    ...base("agy"),
    ...tool.extra,
    installed: true,
    version: tool.version,
    executablePath: tool.path,
    loggedIn: null,
    authMethod: auth.authMethod,
    account: auth.account,
    state: "warning",
    message: `External-only by policy (${AGY_EXTERNAL_ONLY_POLICY})`,
    detail: AGY_EXTERNAL_ONLY_MESSAGE,
    fix: null,
  };
}
