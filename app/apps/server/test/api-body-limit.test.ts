import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type RunningServer, startServer } from "../src";
import { createAfLegacyRouteGuard } from "../src/af/legacy-guard";
import {
  ATTACHMENT_API_BODY_LIMIT_BYTES,
  AUDIO_UPLOAD_BODY_LIMIT_BYTES,
  AUTOMATION_IMPORT_BODY_LIMIT_BYTES,
  DEFAULT_API_BODY_LIMIT_BYTES,
  FILE_WRITE_BODY_LIMIT_BYTES,
  QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES,
  resolveApiBodyLimit,
} from "../src/routes/body-limit";
import type { Exec } from "../src/services/exec";
import { removeTree } from "./support/remove-tree";

const TOKEN = "b".repeat(64);
let home: string;
let server: RunningServer;

const fakeExec: Exec = async () => ({
  code: null,
  stdout: "",
  stderr: "",
  notFound: true,
  timedOut: false,
  path: null,
});

describe("API body limit middleware", () => {
  it("maps default, file-write, import, voice, and attachment routes to explicit caps", () => {
    expect(resolveApiBodyLimit("PATCH", "/api/settings")).toBe(DEFAULT_API_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/api/projects")).toBe(DEFAULT_API_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/api/af/start")).toBe(DEFAULT_API_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("PATCH", "/settings")).toBe(DEFAULT_API_BODY_LIMIT_BYTES);

    expect(resolveApiBodyLimit("PUT", "/api/files")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("PUT", "/files")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("PUT", "/api/agent-config/file")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/api/agent-config/file")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/api/agent-config/diff")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/agent-config/diff")).toBe(FILE_WRITE_BODY_LIMIT_BYTES);

    expect(resolveApiBodyLimit("POST", "/api/automations/import")).toBe(
      AUTOMATION_IMPORT_BODY_LIMIT_BYTES,
    );
    expect(resolveApiBodyLimit("POST", "/api/automations/import/preview")).toBe(
      AUTOMATION_IMPORT_BODY_LIMIT_BYTES,
    );

    expect(resolveApiBodyLimit("POST", "/api/stt")).toBe(AUDIO_UPLOAD_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/stt")).toBe(AUDIO_UPLOAD_BODY_LIMIT_BYTES);

    expect(resolveApiBodyLimit("POST", "/api/sessions")).toBe(ATTACHMENT_API_BODY_LIMIT_BYTES);
    expect(resolveApiBodyLimit("POST", "/api/sessions/s-1/messages")).toBe(
      ATTACHMENT_API_BODY_LIMIT_BYTES,
    );
    expect(resolveApiBodyLimit("POST", "/api/sessions/s-1/steer")).toBe(
      ATTACHMENT_API_BODY_LIMIT_BYTES,
    );
    expect(resolveApiBodyLimit("PATCH", "/api/sessions/s-1/queue/m-1")).toBe(
      ATTACHMENT_API_BODY_LIMIT_BYTES,
    );
    expect(resolveApiBodyLimit("POST", "/api/orchestration/orchestrator/messages")).toBe(
      ATTACHMENT_API_BODY_LIMIT_BYTES,
    );
    expect(resolveApiBodyLimit("POST", "/api/orchestration/projects/p-1/pm/messages")).toBe(
      ATTACHMENT_API_BODY_LIMIT_BYTES,
    );
    expect(
      resolveApiBodyLimit("PUT", "/api/qa-node/jobs/req-1/android/1/artifacts/summary.json"),
    ).toBe(QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES);
    expect(
      resolveApiBodyLimit("PUT", "/qa-node/jobs/req-1/android/1/artifacts/screenshot.png"),
    ).toBe(QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES);
  });

  describe("HTTP integration", () => {
    beforeEach(async () => {
      home = mkdtempSync(join(tmpdir(), "codeden-body-limit-"));
      mkdirSync(join(home, "user"), { recursive: true });
      server = await startServer({
        port: 0,
        dataDir: join(home, "data"),
        token: TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        exec: fakeExec,
        userHome: join(home, "user"),
        afLegacyGuard: createAfLegacyRouteGuard({ registeredWorktrees: () => [] }),
      });
    });

    afterEach(async () => {
      await server.close();
      await removeTree(home);
    });

    it("rejects >1 MiB JSON payloads on default API routes with 413 payload_too_large", async () => {
      const oversized = JSON.stringify({
        pad: "a".repeat(DEFAULT_API_BODY_LIMIT_BYTES + 1024),
      });
      const settingsRes = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: oversized,
      });
      expect(settingsRes.status).toBe(413);
      expect(await settingsRes.json()).toMatchObject({
        error: { code: "payload_too_large" },
      });

      const projectsRes = await fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: oversized,
      });
      expect(projectsRes.status).toBe(413);
      expect(await projectsRes.json()).toMatchObject({
        error: { code: "payload_too_large" },
      });
    });

    it("rejects streamed chunked >1 MiB payloads without Content-Length with 413", async () => {
      const chunk = new TextEncoder().encode("x".repeat(64 * 1024));
      let sent = 0;
      const stream = new ReadableStream<Uint8Array>({
        pull(controller) {
          if (sent > DEFAULT_API_BODY_LIMIT_BYTES + 64 * 1024) {
            controller.close();
            return;
          }
          sent += chunk.byteLength;
          controller.enqueue(chunk);
        },
      });
      const res = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: stream,
        duplex: "half",
      } as RequestInit & { duplex: "half" });
      expect(res.status).toBe(413);
      expect(await res.json()).toMatchObject({
        error: { code: "payload_too_large" },
      });
    });

    it("allows normal payloads on default routes and >1 MiB payloads on attachment routes", async () => {
      const okRes = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({}),
      });
      expect(okRes.status).toBe(200);

      const largeSessionPayload = JSON.stringify({
        projectId: "missing-project",
        input: {
          text: "b".repeat(DEFAULT_API_BODY_LIMIT_BYTES + 16_384),
          attachments: [],
        },
      });
      const attachRes = await fetch(`${server.url}/api/sessions`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: largeSessionPayload,
      });
      expect(attachRes.status).toBe(404);
      expect(await attachRes.json()).toMatchObject({
        error: { code: "project_not_found" },
      });

      const largeAgentConfigDiff = JSON.stringify({
        scope: "user",
        path: "CLAUDE.md",
        content: "c".repeat(DEFAULT_API_BODY_LIMIT_BYTES + 16_384),
      });
      const agentConfigRes = await fetch(`${server.url}/api/agent-config/diff`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: largeAgentConfigDiff,
      });
      expect(agentConfigRes.status).not.toBe(413);

      const qaArtifactRes = await fetch(
        `${server.url}/api/qa-node/jobs/req-1/android/1/artifacts/screenshot.png`,
        {
          method: "PUT",
          headers: {
            authorization: `Bearer ${TOKEN}`,
            "content-type": "application/octet-stream",
          },
          body: new Uint8Array(DEFAULT_API_BODY_LIMIT_BYTES + 16_384),
        },
      );
      expect(qaArtifactRes.status).not.toBe(413);

      const oversizedQaArtifactRes = await fetch(
        `${server.url}/api/qa-node/jobs/req-1/android/1/artifacts/too-big.png`,
        {
          method: "PUT",
          headers: {
            authorization: `Bearer ${TOKEN}`,
            "content-type": "application/octet-stream",
          },
          body: new Uint8Array(QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES + 1024),
        },
      );
      expect(oversizedQaArtifactRes.status).toBe(413);
    });
  });
});
