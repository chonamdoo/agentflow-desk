import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import { Capabilities, CapabilityId } from "@codeden/contracts";
import { createFetcher } from "../src/lib/api/http";
import { httpMcpMarketplaceApi } from "../src/lib/api/http-features";
import { isCapabilityAvailable } from "../src/lib/capabilities";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";

const actions = ["read_local", "write_scoped"];
const entries = actions.map((action, index) => ({
  id: `sample-${index}`,
  name: `sample-${index}`,
  titleKo: "테스트",
  summaryKo: "외부 카탈로그 시험",
  publisher: "Test",
  trustTier: "community_pinned",
  category: "dev_code",
  transport: "stdio",
  hostCompat: "both",
  riskTier: "read_only",
  defaultActionClasses: [action],
  commandTemplate: { command: "npx", args: ["fixture-sample"] },
  pinnedPackage: { registry: "npm", name: "fixture-sample", exactVersion: "1.0.0" },
  requiredSecrets: [],
  configFields: [],
  expectedToolsPreview: ["sample"],
  tags: [],
}));
const body = JSON.stringify({ schemaVersion: 1, entries });
const remote = createServer((_req, res) => {
  res.writeHead(200, {
    "Content-Type": "application/json",
    "Content-Length": Buffer.byteLength(body),
  });
  res.end(body);
});
const server = await startE2eServer();
const upstreamHost = new URL(server.url).host;
const forwarded: { method: string; path: string; host: unknown; status: number }[] = [];
const presetAuthorization: unknown[] = [];
let proxy: LoopbackProxy | undefined;
try {
  proxy = await startLoopbackProxy({
    target: server.url,
    onRequest: async (ctx) => {
      presetAuthorization.push(ctx.headers.authorization);
      ctx.headers.authorization = `Bearer ${server.token}`;
      const upstream = await ctx.forward();
      forwarded.push({
        method: ctx.method,
        path: ctx.pathname,
        host: ctx.headers.host,
        status: upstream.status,
      });
      return undefined;
    },
  });
  remote.listen(0, "127.0.0.1");
  await once(remote, "listening");
  const address = remote.address();
  assert(address && typeof address !== "string");
  const marketplace = httpMcpMarketplaceApi(createFetcher(proxy.url, () => {}));
  const refresh = await marketplace.refreshRemote({
    url: `http://127.0.0.1:${address.port}/catalog`,
    expectedSha256: createHash("sha256").update(body).digest("hex"),
  });
  assert.equal(refresh.count, entries.length);
  const catalog = await marketplace.catalog();
  assert.deepEqual(
    catalog.entries.map((entry) => [entry.id, entry.riskTier]),
    [
      ["sample-0", "read_only"],
      ["sample-1", "mutating_requires_approval"],
    ],
  );
  console.log("P-03 real Web marketplace: 2/2 remote risk tiers");
  const response = await fetch(`${proxy.url}/api/snapshot`, { redirect: "error" });
  assert.equal(response.status, 200);
  const caps = Capabilities.parse((await response.json()).capabilities);
  assert.deepEqual(Object.keys(caps.items).sort(), [...CapabilityId.options].sort());
  for (const id of CapabilityId.options) {
    assert.equal(isCapabilityAvailable(caps, id), caps.items[id]?.state === "available");
  }
  console.log(`P-08 real Web snapshot: ${CapabilityId.options.length} capability states`);
  assert.deepEqual(
    forwarded.map(({ method, path }) => [method, path]),
    [
      ["POST", "/api/mcp-marketplace/refresh-remote"],
      ["GET", "/api/mcp-marketplace/catalog"],
      ["GET", "/api/snapshot"],
    ],
  );
  for (const entry of forwarded) {
    assert.equal(entry.host, upstreamHost);
    assert(entry.status >= 200 && entry.status < 300, `${entry.path} ${entry.status}`);
  }
  assert.deepEqual(presetAuthorization, [undefined, undefined, undefined]);
} finally {
  await proxy?.close();
  remote.closeAllConnections();
  await new Promise<void>((resolve) => remote.close(() => resolve()));
  await server.stop();
}
