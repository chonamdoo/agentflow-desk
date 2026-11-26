import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { QaEvidenceSubmitRequest } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { QaEvidenceCollector } from "../qa-evidence";
import { createHarnessProgressRoutes, type HarnessProgressRouteActor } from "./harness-progress";

const TS = "2026-11-25T04:30:00.000Z";
const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function sha256(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function artifact(id: string, relativePath: string, bytes: Buffer, mimeType = "image/jpeg") {
  return {
    artifactId: id,
    kind: mimeType === "image/jpeg" ? "moru_screenshot_jpeg" : "moru_ui_hierarchy_json",
    relativePath,
    mimeType,
    sha256: sha256(bytes),
    sizeBytes: bytes.length,
    capturedAt: TS,
    humanExportApproved: false,
  };
}

function payload(artifacts: unknown[]) {
  return {
    projectId: "proj-1",
    runId: "run-1",
    layer: "release_build",
    hostCli: "manual_external",
    externalManualHandoff: true,
    build: {
      platform: "android",
      packageName: "com.example.demo",
      sourceCommitSha: "a".repeat(40),
      artifactSha256: "b".repeat(64),
      versionCode: 7,
      versionName: "1.0.7",
      buildVariant: "release",
      producer: "release-pipeline",
    },
    artifacts,
  };
}

function setup(actor: HarnessProgressRouteActor | undefined, withRoot = true) {
  const root = mkdtempSync(join(tmpdir(), "qa-image-root-"));
  tempDirs.push(root);
  mkdirSync(join(root, "captures"), { recursive: true });
  const before = Buffer.from("\xff\xd8\xffJPEG-BEFORE-bytes", "latin1");
  const after = Buffer.from("\xff\xd8\xffJPEG-AFTER--bytes", "latin1");
  const tree = Buffer.from('{"nodes":[]}', "utf8");
  writeFileSync(join(root, "captures", "before.jpg"), before);
  writeFileSync(join(root, "captures", "after.jpg"), after);
  writeFileSync(join(root, "captures", "tree.json"), tree);
  const collector = new QaEvidenceCollector(withRoot ? { artifactRootDir: root } : {});
  const app = new Hono().route(
    "/api",
    createHarnessProgressRoutes({ qaEvidence: collector, resolveActor: () => actor }),
  );
  const record = collector.submit(
    QaEvidenceSubmitRequest.parse(
      payload([
        artifact("shot-before", "captures/before.jpg", before),
        artifact("shot-after", "captures/after.jpg", after),
        artifact("tree", "captures/tree.json", tree, "application/json"),
      ]),
    ),
    "desktop_owner:local-human",
    TS,
  );
  return { app, root, record, before, after };
}

const OWNER: HarnessProgressRouteActor = { kind: "desktop_owner", id: "local-human" };

describe("GET /api/qa-evidence/:id/image", () => {
  it("serves the captured bytes with their recorded hash and safe headers", async () => {
    const { app, record, after } = setup(OWNER);
    const res = await app.request(
      `/api/qa-evidence/${record.evidenceId}/image?artifactId=shot-after`,
    );
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toBe("image/jpeg");
    expect(res.headers.get("x-content-sha256")).toBe(sha256(after));
    expect(res.headers.get("x-content-type-options")).toBe("nosniff");
    expect(res.headers.get("cache-control")).toContain("no-store");
    expect(Buffer.from(await res.arrayBuffer()).equals(after)).toBe(true);
  });

  it("defaults to the first screenshot and lets a read-only mobile session read it", async () => {
    const { app, record, before } = setup({ kind: "mobile_readonly", id: "ro-1" });
    const res = await app.request(`/api/qa-evidence/${record.evidenceId}/image`);
    expect(res.status).toBe(200);
    expect(Buffer.from(await res.arrayBuffer()).equals(before)).toBe(true);
  });

  it("refuses to serve bytes that no longer match the recorded sha256", async () => {
    const { app, record, root } = setup(OWNER);
    writeFileSync(
      join(root, "captures", "before.jpg"),
      Buffer.from("\xff\xd8\xffJPEG-TAMPER-bytes", "latin1"),
    );
    const res = await app.request(
      `/api/qa-evidence/${record.evidenceId}/image?artifactId=shot-before`,
    );
    expect(res.status).toBe(409);
    const body = (await res.json()) as { error: { code: string; message: string } };
    expect(body.error.code).toBe("artifact_unverified");
    expect(body.error.message).toContain("sha256 mismatch");
  });

  it("does not follow a path that was swapped for a symlink out of the artifact root", async () => {
    const { app, record, root } = setup(OWNER);
    const outside = mkdtempSync(join(tmpdir(), "qa-image-out-"));
    tempDirs.push(outside);
    writeFileSync(join(outside, "x.jpg"), "secret");
    rmSync(join(root, "captures", "after.jpg"));
    symlinkSync(join(outside, "x.jpg"), join(root, "captures", "after.jpg"));
    const res = await app.request(
      `/api/qa-evidence/${record.evidenceId}/image?artifactId=shot-after`,
    );
    expect(res.status).toBe(409);
    expect(await res.text()).toContain("escapes artifact root");
  });

  it("only serves image artifacts, and answers 404 for unknown evidence or artifacts", async () => {
    const { app, record } = setup(OWNER);
    expect(
      (await app.request(`/api/qa-evidence/${record.evidenceId}/image?artifactId=tree`)).status,
    ).toBe(404);
    expect(
      (await app.request(`/api/qa-evidence/${record.evidenceId}/image?artifactId=nope`)).status,
    ).toBe(404);
    expect((await app.request("/api/qa-evidence/qa-missing/image")).status).toBe(404);
    expect((await app.request("/api/qa-evidence/..bad/image")).status).toBe(400);
  });

  it("reports 503 when this host has no QA artifact directory, and 401 without an actor", async () => {
    const noRoot = setup(OWNER, false);
    // Without a root the submit path cannot check files, so the record exists but is unservable.
    const res = await noRoot.app.request(`/api/qa-evidence/${noRoot.record.evidenceId}/image`);
    expect(res.status).toBe(503);
    const anon = setup(undefined);
    expect(
      (await anon.app.request(`/api/qa-evidence/${anon.record.evidenceId}/image`)).status,
    ).toBe(401);
  });
});
