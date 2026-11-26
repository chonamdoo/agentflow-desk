import { parseArgs } from "node:util";
import { CODEDEN_VERSION } from "@codeden/contracts";

export const DEFAULT_PORT = 4317;

export const HELP = `codeden ${CODEDEN_VERSION}: a local-first harness for coding agents

Usage:
  codeden [options]      Start AgentFlow and open it in the browser
  codeden doctor         Check the installation (--install: add Claude Code support now)
  codeden update         Install the latest version and switch to it (--rollback: go back)
  codeden stop           Stop the server and the runner
  codeden password       Set the network access password (--generate: make one up)
  codeden network on|off Let phones on your network open AgentFlow, or stop it
  codeden host <cmd>     Manage headless host mode (status, resume, adopt)
  codeden session issue  Issue a one-time desktop attach code (--scope desktop:attach)
  codeden bots <cmd>     Inspect and control bots (status, list, inspect, packs, approvals, estop, workflows, watches)
  codeden runner-link    Connect stdin/stdout to the runner in --home (run by the server
                         inside a sandbox; stdout carries only protocol frames)

Options:
  --port <n>     Port to listen on (default ${DEFAULT_PORT})
  --home <dir>   Data directory (default ~/.codeden, or CODEDEN_HOME)
  --no-open            Do not open the browser
  --tailscale-mobile   Enable Tailscale mobile pairing and remote API ingress
  --json               Print JSON output (supported by bots subcommands)
  -v, --version        Print the version
  -h, --help           Show this help
`;

/** The command line; throws on an unknown option. */
export function parseCli(args: string[]) {
  return parseArgs({
    args,
    allowPositionals: true,
    options: {
      port: { type: "string" },
      home: { type: "string" },
      "no-open": { type: "boolean", default: false },
      "tailscale-mobile": { type: "boolean", default: false },
      install: { type: "boolean", default: false },
      rollback: { type: "boolean", default: false },
      generate: { type: "boolean", default: false },
      json: { type: "boolean", default: false },
      all: { type: "boolean", default: false },
      bot: { type: "string" },
      status: { type: "string" },
      routine: { type: "string" },
      limit: { type: "string" },
      reason: { type: "string" },
      url: { type: "string" },
      scope: { type: "string" },
      commit: { type: "boolean", default: false },
      "original-retired": { type: "string" },
      "mode-file": { type: "string" },
      hostctl: { type: "string" },
      version: { type: "boolean", short: "v", default: false },
      help: { type: "boolean", short: "h", default: false },
    },
  });
}

export type ParsedCli = ReturnType<typeof parseCli>;
