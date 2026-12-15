import { writeFileSync } from "node:fs";
import { join } from "node:path";

export const discoveredModel = "claude-fable-5-2";

export function withClaudeDiscovery(
  base: string,
  env: NodeJS.ProcessEnv,
  displayName = "Discovered Claude",
): NodeJS.ProcessEnv {
  const bin = join(base, "af-bin", "claude");
  const response = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [
          {
            value: discoveredModel,
            displayName,
            supportedEffortLevels: ["high", "max"],
          },
        ],
      },
    },
  });
  writeFileSync(bin, `#!/bin/sh\nread -r line\necho '${response}'\n`, { mode: 0o755 });
  return {
    ...env,
    AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
    AFDESK_TEST_DISCOVERY_BIN_CLAUDE: bin,
    AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
    AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
  };
}
