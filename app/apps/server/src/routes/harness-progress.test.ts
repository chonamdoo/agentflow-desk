import { Hono } from "hono";
import { describe, expect, it } from "vitest";
import { HarnessProgressProjector } from "../harness-progress";
import { QaEvidenceCollector } from "../qa-evidence";
import { createHarnessProgressRoutes, type HarnessProgressRouteActor } from "./harness-progress";

const VALID_SHA = "a".repeat(40);
const VALID_DIGEST = "b".repeat(64);
const TS = "2026-11-25T04:30:00.000Z";

function createTestApp(actor: HarnessProgressRouteActor | undefined) {
  const projector = new HarnessProgressProjector();
  projector.registerRun({
    managedRun: {
      runId: "run-route-1",
      projectId: "proj-1",
      cardKey: "card:1",
      cardState: "WORKING",
      desired: "live",
      runDoneVerified: false,
      capacityCounted: 1,
      attempt: { task: "t1", n: 1 },
    },
    provider: "codex",
    adapter: "codex_app_server",
    providerVersion: "0.171.0",
    providerSessionId: "sess-1",
  });
  projector.ingest({
    runId: "run-route-1",
    provider: "codex",
    adapter: "codex_app_server",
    epoch: 1,
    observedAt: TS,
    eventType: "subAgentActivity.started",
    payload: { agentThreadId: "sub-1", title: "Subworker" },
  });

  const qaEvidence = new QaEvidenceCollector();
  const app = new Hono().route(
    "/api",
    createHarnessProgressRoutes({
      projector,
      qaEvidence,
      resolveActor: () => actor,
    }),
  );
  return { app, projector, qaEvidence };
}

function makeQaPayload() {
  return {
    projectId: "proj-1",
    runId: "run-route-1",
    layer: "release_build",
    hostCli: "manual_external",
    externalManualHandoff: true,
    build: {
      platform: "android",
      packageName: "com.example.demo",
      sourceCommitSha: VALID_SHA,
      artifactSha256: VALID_DIGEST,
      versionCode: 7,
      versionName: "1.0.7",
      buildVariant: "release",
      producer: "release-pipeline",
    },
  };
}

describe("createHarnessProgressRoutes", () => {
  it("fails closed with 401 when actor is unauthenticated on default and custom resolvers", async () => {
    const { app } = createTestApp(undefined);

    const listRes = await app.request("/api/harness-progress");
    expect(listRes.status).toBe(401);

    const runRes = await app.request("/api/harness-progress/run-route-1");
    expect(runRes.status).toBe(401);

    const qaListRes = await app.request("/api/qa-evidence");
    expect(qaListRes.status).toBe(401);

    const qaPostRes = await app.request("/api/qa-evidence", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(makeQaPayload()),
    });
    expect(qaPostRes.status).toBe(401);

    const defaultApp = new Hono().route("/api", createHarnessProgressRoutes());
    const remoteDefaultRes = await defaultApp.request("/api/harness-progress");
    expect(remoteDefaultRes.status).toBe(401);
  });

  it("allows mobile_readonly to read progress and QA evidence, but denies POST /api/qa-evidence with 403", async () => {
    const { app } = createTestApp({ kind: "mobile_readonly", id: "mob-ro-1" });

    const listRes = await app.request("/api/harness-progress");
    expect(listRes.status).toBe(200);
    const listBody = (await listRes.json()) as {
      runs: unknown[];
      summary: { observedRunningChildren: number };
    };
    expect(listBody.runs).toHaveLength(1);
    expect(listBody.summary.observedRunningChildren).toBe(1);

    const runRes = await app.request("/api/harness-progress/run-route-1");
    expect(runRes.status).toBe(200);

    const qaListRes = await app.request("/api/qa-evidence");
    expect(qaListRes.status).toBe(200);

    const qaPostRes = await app.request("/api/qa-evidence", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(makeQaPayload()),
    });
    expect(qaPostRes.status).toBe(403);
    const errBody = (await qaPostRes.json()) as { error: { code: string } };
    expect(errBody.error.code).toBe("mobile_scope_denied");
  });

  it("allows desktop_owner to read runs, submit QA evidence, retrieve by ID, and rejects malformed inputs", async () => {
    const { app } = createTestApp({ kind: "desktop_owner", id: "local-human" });

    const missingRun = await app.request("/api/harness-progress/does-not-exist");
    expect(missingRun.status).toBe(404);

    const badRunId = await app.request("/api/harness-progress/..bad");
    expect(badRunId.status).toBe(400);

    const createRes = await app.request("/api/qa-evidence", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(makeQaPayload()),
    });
    expect(createRes.status).toBe(201);
    const created = (await createRes.json()) as {
      evidenceId: string;
      verdict: { status: string; isAfRunDone: boolean; isStoreApproval: boolean };
    };
    expect(created.verdict.status).toBe("observed_valid");
    expect(created.verdict.isAfRunDone).toBe(false);
    expect(created.verdict.isStoreApproval).toBe(false);

    const getRes = await app.request(`/api/qa-evidence/${created.evidenceId}`);
    expect(getRes.status).toBe(200);

    const listRes = await app.request("/api/qa-evidence?projectId=proj-1&layer=release_build");
    expect(listRes.status).toBe(200);
    const listBody = (await listRes.json()) as { records: unknown[] };
    expect(listBody.records).toHaveLength(1);

    const badJsonRes = await app.request("/api/qa-evidence", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: "{not-json",
    });
    expect(badJsonRes.status).toBe(400);

    const unknownFieldRes = await app.request("/api/qa-evidence", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ ...makeQaPayload(), extraForbidden: true }),
    });
    expect(unknownFieldRes.status).toBe(400);
  });
});
