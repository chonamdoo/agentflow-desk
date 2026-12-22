import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type E2eServer, startE2eServer } from "./server";

export function startWorkTasksServer(): Promise<E2eServer> {
  return startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(
        join(bin, "claude"),
        `#!/bin/sh\nexec '${process.execPath}' '${join(import.meta.dirname, "work-tasks-provider.mjs")}' "$@"\n`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_ISOLATED_BIN_DIR: bin,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      };
    },
  });
}
