import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { request as httpRequest } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { QaNodeClaimResponse } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { ProjectionDb } from "../src/af/projection-db";
import { DEFAULT_AFDESK_FLAGS } from "../src/afdesk-flags";
import { openDatabase } from "../src/db/client";
import { setRequestMobileSession } from "../src/network/ingress";
import { RemoteAccessStore } from "../src/network/store";
import type { TailscaleServeAdapterOptions } from "../src/network/tailscale";
import { QaArtifactStore, QaNodeLeaseManager, QaService } from "../src/qa";
import { formatAppQaRunId } from "../src/qa/binding";
import { createHarnessProgressRoutes } from "../src/routes/harness-progress";
import { authRoutes } from "../src/routes/network";
import { createQaRoutes } from "../src/routes/qa";
import { createQaNodeRoutes } from "../src/routes/qa-node";
import { startServer } from "../src/server";
import { createStudioRoutes } from "../src/studios/studio-routes";
import { StudioStore } from "../src/studios/studio-store";

const PROJECT_ID = "proj-qa6-sec";
const AF_RUN = "run-0197-qa6-sec";
const COMMIT_SHA = "b".repeat(40);
const MAGIC_HOST = "afdesk-qa6.tail9999.ts.net";

function rawHttpRequest(opts: {
  port: number;
  method: string;
  path: string;
  headers?: Record<string, string>;
  body?: unknown;
}): Promise<{ status: number; text: string }> {
  return new Promise((resolve, reject) => {
    const payload = opts.body === undefined ? undefined : JSON.stringify(opts.body);
    const headers: Record<string, string> = {
      ...(payload !== undefined
        ? {
            "content-type": "application/json",
            "content-length": String(Buffer.byteLength(payload)),
          }
        : {}),
      ...opts.headers,
    };
    const req = httpRequest(
      {
        host: "127.0.0.1",
        port: opts.port,
        method: opts.method,
        path: opts.path,
        headers,
      },
      (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (chunk: Buffer) => chunks.push(chunk));
        res.on("end", () => {
          resolve({
            status: res.statusCode ?? 0,
            text: Buffer.concat(chunks).toString("utf8"),
          });
        });
      },
    );
    req.on("error", reject);
    if (payload !== undefined) req.write(payload);
    req.end();
  });
}

function makeStubTailscaleAdapter(): TailscaleServeAdapterOptions {
  let activeServeTargetPort: number | null = null;
  return {
    runCommand: async (args) => {
      if (args[0] === "status" && args[1] === "--json") {
        return {
          code: 0,
          stdout: JSON.stringify({
            BackendState: "Running",
            Self: {
              DNSName: `${MAGIC_HOST}.`,
              TailscaleIPs: ["100.64.0.42"],
              CapMap: { https: [] },
            },
          }),
          stderr: "",
          timedOut: false,
        };
      }
      if (args[0] === "serve" && args[1] === "status" && args[2] === "--json") {
        if (activeServeTargetPort !== null) {
          return {
            code: 0,
            stdout: JSON.stringify({
              Web: {
                [`${MAGIC_HOST}:443`]: {
                  Handlers: { "/": { Proxy: `http://127.0.0.1:${activeServeTargetPort}` } },
                },
              },
            }),
            stderr: "",
            timedOut: false,
          };
        }
        return { code: 0, stdout: "{}", stderr: "", timedOut: false };
      }
      if (args[0] === "serve" && args[1] === "--bg") {
        const targetArg = args[3] ?? "";
        const match = /:(\d+)$/.exec(targetArg);
        activeServeTargetPort = match ? Number(match[1]) : null;
        return { code: 0, stdout: "Available within your tailnet\n", stderr: "", timedOut: false };
      }
      if (args[0] === "serve" && (args.includes("reset") || args.at(-1) === "off")) {
        activeServeTargetPort = null;
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    },
    probeEnvironment: async () => {
      if (activeServeTargetPort === null) return { ok: false };
      const res = await rawHttpRequest({
        port: activeServeTargetPort,
        method: "GET",
        path: "/.well-known/afdesk/environment",
        headers: { host: MAGIC_HOST },
      });
      if (res.status !== 200) return { ok: false };
      return { ok: true, body: JSON.parse(res.text) as unknown };
    },
  };
}

function makeBoardSnapshot(dir: string) {
  return {
    schema: "af-board/1" as const,
    projects: [
      {
        id: PROJECT_ID,
        path: join(dir, "repo"),
        board: {
          runs: [
            {
              run: AF_RUN,
              desired: "live" as const,
              intent_pending: false,
              origin: "card:qa6-1",
              request_id: "af-req-qa6-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(dir, "wt-qa6-1"),
            },
          ],
          cards: [
            {
              key: "card:qa6-1",
              origin: "card:qa6-1",
              title: "QA-6 Security Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-qa6-1",
              run: AF_RUN,
              card_state: "WORKING",
            },
          ],
          prs: [
            {
              run: AF_RUN,
              sha: COMMIT_SHA,
              url: "https://example.test/pr/601",
              merged: false,
            },
          ],
        },
      },
    ],
    global: { hold: null, roles: [] },
  };
}

describe("QA-6 qa:node security isolation, principal allowlist, and negative controls (§3.2, §8.5, §11.2)", () => {
  const tempDirs: string[] = [];
  const cleanups: Array<() => void | Promise<void>> = [];

  function mkDir(prefix = "qa6-sec-"): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  afterEach(async () => {
    for (const fn of cleanups.splice(0).reverse()) {
      await fn();
    }
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  async function bootTailscaleServer(dir: string) {
    const homeDir = join(dir, "home");
    mkdirSync(homeDir, { recursive: true });
    const projectionDb = new ProjectionDb(join(dir, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(dir));
    cleanups.push(() => projectionDb.close());

    const installToken = "qa6-install-token-0123456789abcdef";
    const snapshot = makeBoardSnapshot(dir);
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token: installToken,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { tailscaleMobile: true },
      projectionDb,
      afInvoker: async (call) => {
        if (call.argv[0] === "host") {
          return { code: 0, stdout: "host-qa6-sec\n", stderr: "", timedOut: false };
        }
        return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
      },
      hostId: "host-qa6-sec",
      tailscaleMobile: { adapter: makeStubTailscaleAdapter() },
      qa: {
        dispatchEnabled: true,
        catalog: {
          "p0-smoke": {
            suiteId: "p0-smoke",
            suiteVersion: "p0-smoke-v1",
            platforms: {
              android: {
                appId: "com.agentflow.mobile",
                deviceId: "avd-pixel-8-qa",
                deviceName: "Pixel 8 QA",
                requiredTestIds: ["launch-app"],
              },
              ios: {
                appId: "com.agentflow.mobile.ios",
                deviceId: "sim-iphone-16-qa",
                deviceName: "iPhone 16 QA",
                requiredTestIds: ["launch-app"],
              },
            },
          },
        },
      },
    });
    cleanups.push(() => server.close());
    await new Promise((resolve) => setTimeout(resolve, 100));

    const enableRes = await fetch(`${server.url}/api/network/tailscale/enable`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${installToken}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({}),
    });
    expect(enableRes.status).toBe(200);
    const tsStatus = server.tailscale.status();
    if (tsStatus.tsIngressPort === null) {
      throw new Error("Expected tsIngressPort");
    }
    const tsPort = tsStatus.tsIngressPort;

    async function pairDevice(
      scope: "qa:node" | "mobile:standard" | "mobile:readonly",
      deviceLabel: string,
    ): Promise<{ sessionId: string; sessionToken: string }> {
      const pairRes = await fetch(`${server.url}/api/network/tailscale/pair`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${installToken}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ scope }),
      });
      expect(pairRes.status).toBe(200);
      const opened = (await pairRes.json()) as { code: string };

      const exchangeRes = await rawHttpRequest({
        port: tsPort,
        method: "POST",
        path: "/api/auth/pair/exchange",
        headers: { host: MAGIC_HOST },
        body: {
          code: opened.code,
          deviceLabel,
          env: "host-qa6-sec",
        },
      });
      expect(exchangeRes.status).toBe(200);
      return JSON.parse(exchangeRes.text) as { sessionId: string; sessionToken: string };
    }

    return { server, installToken, tsPort, pairDevice };
  }

  it("enforces negative controls over Tailscale ingress: Node A spoofing Node B, revoked session 401, pre-revocation WS ticket rejected, qa:node -> /api/af/*·/api/qa/*·mobile 403, mobile -> /api/qa-node/* 403", async () => {
    const dir = mkDir();
    const { server, installToken, tsPort, pairDevice } = await bootTailscaleServer(dir);

    const nodeA = await pairDevice("qa:node", "Mac Mini QA A");
    const nodeB = await pairDevice("qa:node", "Mac Mini QA B");
    const mobileOwner = await pairDevice("mobile:standard", "Owner iPhone");
    const mobileReadonly = await pairDevice("mobile:readonly", "Readonly iPhone");

    const nodeARecord = server.qaNodeLease?.getNodeBySessionId(nodeA.sessionId);
    const nodeBRecord = server.qaNodeLease?.getNodeBySessionId(nodeB.sessionId);
    expect(nodeARecord).not.toBeNull();
    expect(nodeBRecord).not.toBeNull();
    expect(nodeARecord?.nodeId).not.toBe(nodeBRecord?.nodeId);

    const localHeaders = {
      authorization: `Bearer ${installToken}`,
      "content-type": "application/json",
    };
    const createReqRes = await fetch(`${server.url}/api/qa/requests`, {
      method: "POST",
      headers: localHeaders,
      body: JSON.stringify({
        requestId: "qa-sec-req-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android", "ios"],
      }),
    });
    expect(createReqRes.status).toBe(200);
    const createdReq = (await createReqRes.json()) as { payloadSha256: string };

    const approveRes = await fetch(`${server.url}/api/qa/requests/qa-sec-req-1/approve`, {
      method: "POST",
      headers: localHeaders,
      body: JSON.stringify({ expectedPayloadSha256: createdReq.payloadSha256 }),
    });
    expect(approveRes.status).toBe(200);

    const tsCall = (token: string, method: string, path: string, body?: unknown) =>
      rawHttpRequest({
        port: tsPort,
        method,
        path,
        headers: {
          host: MAGIC_HOST,
          authorization: `Bearer ${token}`,
        },
        body,
      });

    const nodeASpoofClaimRes = await tsCall(nodeA.sessionToken, "POST", "/api/qa-node/claim", {
      nodeId: nodeBRecord?.nodeId,
      platforms: ["android"],
    });
    expect(nodeASpoofClaimRes.status).toBe(200);
    const nodeAClaimed = JSON.parse(nodeASpoofClaimRes.text) as QaNodeClaimResponse;
    expect(nodeAClaimed.job).not.toBeNull();
    expect(nodeAClaimed.job?.platform).toBe("android");

    const nodeBClaimRes = await tsCall(nodeB.sessionToken, "POST", "/api/qa-node/claim", {
      platforms: ["ios"],
    });
    expect(nodeBClaimRes.status).toBe(200);
    const nodeBClaimed = JSON.parse(nodeBClaimRes.text) as QaNodeClaimResponse;
    expect(nodeBClaimed.job).not.toBeNull();
    expect(nodeBClaimed.job?.platform).toBe("ios");

    const nodeATouchBHeartbeat = await tsCall(
      nodeA.sessionToken,
      "POST",
      "/api/qa-node/heartbeat",
      {
        nodeId: nodeBRecord?.nodeId,
        leaseId: nodeBClaimed.job?.leaseId,
      },
    );
    expect(nodeATouchBHeartbeat.status).toBe(403);

    const nodeATouchBStart = await tsCall(nodeA.sessionToken, "POST", "/api/qa-node/started", {
      nodeId: nodeBRecord?.nodeId,
      leaseId: nodeBClaimed.job?.leaseId,
    });
    expect(nodeATouchBStart.status).toBe(403);

    const nodeATouchBReport = await tsCall(nodeA.sessionToken, "POST", "/api/qa-node/report", {
      nodeId: nodeBRecord?.nodeId,
      leaseId: nodeBClaimed.job?.leaseId,
      status: "BLOCKED",
      code: "spoof",
      builtCommitSha: COMMIT_SHA,
      appQaRunId: formatAppQaRunId("qa-sec-req-1", "ios", 1),
      requiredTestIds: ["launch-app"],
      tests: [],
      resultSha256: createHash("sha256").update("spoof").digest("hex"),
      artifactIds: [],
    });
    expect(nodeATouchBReport.status).toBe(403);

    const nodeBStart = await tsCall(nodeB.sessionToken, "POST", "/api/qa-node/started", {
      leaseId: nodeBClaimed.job?.leaseId,
    });
    expect(nodeBStart.status).toBe(200);

    const nodeBLeaseId = nodeBClaimed.job?.leaseId ?? "";
    expect(nodeBLeaseId.length).toBeGreaterThan(0);

    const summaryBytes = JSON.stringify({ status: "PASS" });
    const summarySha = createHash("sha256").update(summaryBytes, "utf8").digest("hex");
    const nodeAUploadToB = await rawHttpRequest({
      port: tsPort,
      method: "PUT",
      path: "/api/qa-node/jobs/qa-sec-req-1/ios/1/artifacts/summary.json",
      headers: {
        host: MAGIC_HOST,
        authorization: `Bearer ${nodeA.sessionToken}`,
        "x-qa-lease-id": nodeBLeaseId,
        "x-qa-kind": "summary_json",
        "x-content-sha256": summarySha,
        "x-content-bytes": String(Buffer.byteLength(summaryBytes)),
        "content-type": "application/octet-stream",
      },
      body: { status: "PASS" },
    });
    expect(nodeAUploadToB.status).toBe(403);

    const nodeBUpload = await rawHttpRequest({
      port: tsPort,
      method: "PUT",
      path: "/api/qa-node/jobs/qa-sec-req-1/ios/1/artifacts/summary.json",
      headers: {
        host: MAGIC_HOST,
        authorization: `Bearer ${nodeB.sessionToken}`,
        "x-qa-lease-id": nodeBLeaseId,
        "x-qa-kind": "summary_json",
        "x-content-sha256": summarySha,
        "x-content-bytes": String(Buffer.byteLength(summaryBytes)),
      },
      body: { status: "PASS" },
    });
    expect(nodeBUpload.status).toBe(200);

    const nodeBUploadConflict = await rawHttpRequest({
      port: tsPort,
      method: "PUT",
      path: "/api/qa-node/jobs/qa-sec-req-1/ios/1/artifacts/summary.json",
      headers: {
        host: MAGIC_HOST,
        authorization: `Bearer ${nodeB.sessionToken}`,
        "x-qa-lease-id": nodeBLeaseId,
        "x-qa-kind": "summary_json",
      },
      body: { status: "FAIL" },
    });
    expect(nodeBUploadConflict.status).toBe(409);

    const nodeAWsTicket = await tsCall(nodeA.sessionToken, "POST", "/api/auth/ws-ticket", {});
    expect(nodeAWsTicket.status).toBe(403);

    const forbiddenForQaNode: Array<{ method: string; path: string; body?: unknown }> = [
      { method: "POST", path: "/api/af/abort-run", body: { project: PROJECT_ID, run: AF_RUN } },
      { method: "GET", path: "/api/qa/requests" },
      {
        method: "POST",
        path: "/api/qa/requests/qa-sec-req-1/approve",
        body: { expectedPayloadSha256: createdReq.payloadSha256 },
      },
      { method: "GET", path: "/api/mobile/devices" },
      { method: "POST", path: "/api/mobile/push-token", body: { token: "t", platform: "ios" } },
      { method: "GET", path: "/api/harness-progress" },
      { method: "GET", path: "/api/qa-evidence" },
      { method: "POST", path: "/api/qa-evidence", body: {} },
      { method: "GET", path: "/api/host/status" },
      { method: "POST", path: "/api/host/resume", body: {} },
    ];
    for (const check of forbiddenForQaNode) {
      const res = await tsCall(nodeA.sessionToken, check.method, check.path, check.body);
      expect(res.status, `qa:node ${check.method} ${check.path}`).toBe(403);
    }

    const healthRes = await tsCall(nodeA.sessionToken, "GET", "/api/health");
    expect(healthRes.status).toBe(200);

    for (const mobile of [mobileOwner, mobileReadonly]) {
      const claimAsMobile = await tsCall(mobile.sessionToken, "POST", "/api/qa-node/claim", {});
      expect(claimAsMobile.status).toBe(403);

      const hbAsMobile = await tsCall(mobile.sessionToken, "POST", "/api/qa-node/heartbeat", {
        leaseId: nodeAClaimed.job?.leaseId,
      });
      expect(hbAsMobile.status).toBe(403);
    }

    const ticketRes = await tsCall(mobileOwner.sessionToken, "POST", "/api/auth/ws-ticket", {});
    expect(ticketRes.status).toBe(200);
    const { ticket } = JSON.parse(ticketRes.text) as { ticket: string };

    const revokeMobileRes = await fetch(
      `${server.url}/api/network/devices/${encodeURIComponent(mobileOwner.sessionId)}`,
      {
        method: "DELETE",
        headers: { authorization: `Bearer ${installToken}` },
      },
    );
    expect(revokeMobileRes.status).toBe(200);

    const consumedAfterRevoke = server.tailscale.consumeWsTicket(ticket, MAGIC_HOST);
    expect(consumedAfterRevoke).toBeUndefined();

    const wsWithRevokedTicket = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: `/ws?ticket=${encodeURIComponent(ticket)}`,
      headers: { host: MAGIC_HOST },
    });
    expect(wsWithRevokedTicket.status).toBe(401);

    const revokeNodeARes = await fetch(
      `${server.url}/api/network/devices/${encodeURIComponent(nodeA.sessionId)}`,
      {
        method: "DELETE",
        headers: { authorization: `Bearer ${installToken}` },
      },
    );
    expect(revokeNodeARes.status).toBe(200);

    const revokedNodeClaim = await tsCall(nodeA.sessionToken, "POST", "/api/qa-node/claim", {});
    expect(revokedNodeClaim.status).toBe(401);
    expect(server.qaNodeLease?.getNodeBySessionId(nodeA.sessionId)?.state).toBe("revoked");
  });

  it("enforces principal allowlist directly on QA evidence, QA, Studio, Auth WS-ticket, and QA-node routes (qa:node is never treated as owner)", async () => {
    const dir = mkDir();
    const database = openDatabase(join(dir, "direct.db"));
    cleanups.push(() => database.close());

    const artifactStore = new QaArtifactStore({
      db: database.db,
      artifactRootDir: join(dir, "artifacts"),
    });
    const qaService = new QaService({
      db: database.db,
      artifactStore,
      getProjectionDb: () => null,
    });
    const leaseManager = new QaNodeLeaseManager({
      db: database.db,
      qaService,
      artifactStore,
    });
    const studioStore = new StudioStore({ home: dir });
    const remoteStore = new RemoteAccessStore(join(dir, "remote.json"));

    const harnessApp = new Hono().route("/", createHarnessProgressRoutes());
    const qaApp = new Hono().route("/qa", createQaRoutes({ service: qaService, artifactStore }));
    const studioApp = new Hono().route("/studios", createStudioRoutes({ store: studioStore }));
    const qaNodeApp = new Hono().route("/qa-node", createQaNodeRoutes({ leaseManager }));
    const authApp = new Hono().route(
      "/auth",
      authRoutes({
        network: { store: remoteStore } as never,
        flags: {
          ...DEFAULT_AFDESK_FLAGS,
          tailscaleMobile: true,
        },
        sessionCookie: () => "s",
        tokenCookie: () => "t",
        token: "tok",
      }),
    );

    const makeReq = (
      path: string,
      method: "GET" | "POST",
      scope: "qa:node" | "mobile:standard" | "mobile:readonly",
      body?: unknown,
    ) => {
      const req = new Request(`http://127.0.0.1:4317${path}`, {
        method,
        headers: body !== undefined ? { "content-type": "application/json" } : {},
        body: body !== undefined ? JSON.stringify(body) : undefined,
      });
      setRequestMobileSession(req, {
        id: `sess-${scope}`,
        scope,
        boundHost: MAGIC_HOST,
      });
      return req;
    };

    expect((await harnessApp.fetch(makeReq("/qa-evidence", "GET", "qa:node"))).status).toBe(403);
    expect((await harnessApp.fetch(makeReq("/qa-evidence", "POST", "qa:node", {}))).status).toBe(
      403,
    );
    expect((await harnessApp.fetch(makeReq("/harness-progress", "GET", "qa:node"))).status).toBe(
      403,
    );
    expect((await qaApp.fetch(makeReq("/qa/requests", "GET", "qa:node"))).status).toBe(403);
    expect((await qaApp.fetch(makeReq("/qa/requests", "POST", "qa:node", {}))).status).toBe(403);
    expect((await studioApp.fetch(makeReq("/studios", "GET", "qa:node"))).status).toBe(403);
    expect((await studioApp.fetch(makeReq("/studios", "POST", "qa:node", {}))).status).toBe(403);
    expect((await authApp.fetch(makeReq("/auth/ws-ticket", "POST", "qa:node", {}))).status).toBe(
      403,
    );
    expect(
      (await qaNodeApp.fetch(makeReq("/qa-node/claim", "POST", "mobile:standard", {}))).status,
    ).toBe(403);
    expect(
      (await qaNodeApp.fetch(makeReq("/qa-node/claim", "POST", "mobile:readonly", {}))).status,
    ).toBe(403);
  });
});
