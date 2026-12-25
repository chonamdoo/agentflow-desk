import { writeFileSync } from "node:fs";
import { join } from "node:path";

const HOST = "desk.example-tailnet.ts.net";

const tailscale = (state: string, offline: string) => `#!/bin/sh
if [ "$1 $2" = "status --json" ]; then
  if [ -f '${offline}' ]; then
    printf '{"BackendState":"Stopped"}\\n'
  else
    printf '{"BackendState":"Running","CertDomains":["${HOST}"],"Self":{"DNSName":"${HOST}.","TailscaleIPs":["100.64.0.9"]}}\\n'
  fi
  exit 0
fi
if [ "$1 $2 $3" = "serve status --json" ]; then
  if [ -s '${state}' ]; then
    IFS='|' read -r port target < '${state}'
    printf '{"Web":{"${HOST}:%s":{"Handlers":{"/":{"Proxy":"%s"}}}}}\\n' "$port" "$target"
  else
    printf '{}\\n'
  fi
  exit 0
fi
if [ "$1 $2" = "serve --bg" ]; then
  printf '%s|%s\\n' "\${4#--https=}" "$5" > '${state}'
  exit 0
fi
[ "$1" = "serve" ] && : > '${state}' && exit 0
exit 1
`;

export function withTailscaleStub(base: string, env: NodeJS.ProcessEnv) {
  const bin = join(base, "tailscale-stub");
  const offline = join(base, "tailscale-offline");
  writeFileSync(bin, tailscale(join(base, "tailscale-serve"), offline), { mode: 0o755 });
  return { offline, env: { ...env, AFDESK_TAILSCALE_BIN: bin } };
}
