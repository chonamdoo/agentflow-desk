import { resolve } from "node:path";
import { ensureWebDistBuilt } from "./build-stamp";
import { startE2eServer } from "./server";

/**
 * Start one real CodeDen server for the run and hand its URLs to the tests through the
 * environment (workers inherit it). Returns the teardown.
 */
export default async function globalSetup() {
  const webRoot = resolve(import.meta.dirname, "../..");
  const repoRoot = resolve(import.meta.dirname, "../../../../..");
  const build = ensureWebDistBuilt({ repoRoot, webRoot });
  console.error(
    build.built
      ? `[e2e] web build completed in ${build.durationMs}ms (${build.reason})`
      : `[e2e] web build skipped in ${build.durationMs}ms (${build.reason})`,
  );
  const server = await startE2eServer({ legacyFixture: true });
  process.env.CODEDEN_E2E_URL = server.url;
  process.env.CODEDEN_E2E_LAUNCH_URL = server.launchUrl;
  process.env.CODEDEN_E2E_REPO = server.repo;
  process.env.CODEDEN_E2E_TOKEN = server.token;
  process.env.CODEDEN_E2E_HOME = server.home;
  process.env.CODEDEN_E2E_USER_HOME = server.userHome;
  process.env.CODEDEN_E2E_AF_STATE = server.afStateDir;
  return async () => {
    await server.stop();
  };
}
