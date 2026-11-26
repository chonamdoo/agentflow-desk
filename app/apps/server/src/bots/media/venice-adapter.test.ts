import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import type {
  PinnedHttpTransport,
  PinnedTransportRequest,
} from "../../security/pinned-https-stream";
import type { DnsResolveAll } from "../../security/ssrf-policy";
import { createDiskArtifactVault } from "../p45-wiring/adapters";
import { MediaProbePayloadSchema } from "../receipts/receipt-validators";
import {
  buildSyntheticJpeg,
  buildSyntheticMp4,
  buildSyntheticPng,
  buildSyntheticWebp,
} from "./fixtures/synthetic-media";
import {
  assertMetadataFreeOfSecrets,
  createMediaAdapterContext,
  createMediaArtifactSink,
  MediaAdapterRegistry,
} from "./media-adapter";
import { toMediaProbePayload } from "./mp4-probe";
import { createVeniceMediaAdapter } from "./venice-adapter";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];

interface LoopbackFixture {
  readonly server: Server;
  readonly port: number;
  readonly baseUrl: string;
  readonly close: () => Promise<void>;
}

async function startLoopbackServer(
  handler: (req: IncomingMessage, res: ServerResponse, bodyText: string) => void,
): Promise<LoopbackFixture> {
  const server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => {
      handler(req, res, Buffer.concat(chunks).toString("utf8"));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    server,
    port,
    baseUrl: `http://127.0.0.1:${port}`,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

function createLoopbackHostRouterTransport(
  portByHost: Readonly<Record<string, number>>,
  recorded: PinnedTransportRequest[],
): PinnedHttpTransport {
  return (reqInput) => {
    recorded.push(reqInput);
    const targetPort = portByHost[reqInput.url.hostname.toLowerCase()];
    if (targetPort === undefined) {
      throw new Error(`No mock port registered for host ${reqInput.url.hostname}`);
    }
    const localUrl = new URL(
      `${reqInput.url.pathname}${reqInput.url.search}`,
      `http://127.0.0.1:${targetPort}`,
    );
    let clientReq: ReturnType<typeof httpRequest> | null = null;
    const response = new Promise<IncomingMessage>((resolvePromise, rejectPromise) => {
      const req = httpRequest(
        localUrl,
        {
          method: reqInput.method,
          headers: { ...reqInput.headers },
          agent: false,
        },
        (res) => resolvePromise(res),
      );
      clientReq = req;
      req.on("error", rejectPromise);
      if (reqInput.body !== undefined) {
        req.write(reqInput.body);
      }
      req.end();
    });
    return {
      response,
      destroy: () => clientReq?.destroy(),
    };
  };
}

const activeTempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-venice-adapter-test-"));
  activeTempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (activeTempDirs.length > 0) {
    const dir = activeTempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("venice-adapter and media-adapter registry", () => {
  it("registers and resolves adapters via MediaAdapterRegistry", () => {
    const registry = new MediaAdapterRegistry();
    const venice = createVeniceMediaAdapter();
    expect(venice.id).toBe("venice");
    expect(venice.kinds).toEqual(["image", "video"]);
    expect(venice.cancel).toBeUndefined();

    registry.register(venice);
    expect(registry.has("venice")).toBe(true);
    expect(registry.get("venice")).toBe(venice);
    expect(registry.require("venice")).toBe(venice);
    expect(registry.list()).toEqual([venice]);
    expect(registry.get("missing")).toBeNull();
    expect(() => registry.require("missing")).toThrow(/Unknown media adapter/);
    expect(() => registry.register(venice)).toThrow(/already registered/);
  });

  it("handles image submit for both JSON base64 (images[0] & data[0].b64_json) and binary image/png", async () => {
    const png = buildSyntheticPng(64, 48);
    const pngSha = createHash("sha256").update(png).digest("hex");
    const seenBodies: Record<string, unknown>[] = [];
    let callIndex = 0;

    const fixture = await startLoopbackServer((req, res, bodyText) => {
      expect(req.url).toBe("/api/v1/image/generate");
      expect(req.method).toBe("POST");
      seenBodies.push(JSON.parse(bodyText) as Record<string, unknown>);
      callIndex += 1;

      if (callIndex === 1) {
        res.writeHead(200, {
          "Content-Type": "application/json",
          "X-Venice-Request-Id": "req-img-json-1",
        });
        res.end(JSON.stringify({ id: "img-receipt-1", images: [png.toString("base64")] }));
        return;
      }
      if (callIndex === 2) {
        res.writeHead(200, {
          "Content-Type": "application/json",
          "X-Request-Id": "req-img-b64-2",
        });
        res.end(
          JSON.stringify({
            data: [{ b64_json: `data:image/png;base64,${png.toString("base64")}` }],
          }),
        );
        return;
      }
      res.writeHead(200, {
        "Content-Type": "image/png",
        "X-Venice-Request-Id": "req-img-bin-3",
      });
      res.end(png);
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const refSha = "a".repeat(64);
      const ctx = createMediaAdapterContext({
        endpoint: `${fixture.baseUrl}/api/v1`,
        authorization: "Bearer test-venice-key-123456",
        allowLoopback: true,
        tmpDir,
        resolveReferenceImageBase64: async (sha) => (sha === refSha ? "REF_IMAGE_B64" : null),
      });
      const venice = createVeniceMediaAdapter();

      const res1 = await venice.submit(
        {
          kind: "image",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "synthetic-image-model-v1",
          prompt: "a lighthouse at dawn",
          aspectRatio: "16:9",
          referenceImageSha256: refSha,
        },
        ctx,
        sink,
      );
      expect(res1.kind).toBe("sync");
      if (res1.kind === "sync") {
        expect(res1.receiptId).toBe("img-receipt-1");
        expect(res1.stored.sha256).toBe(pngSha);
        expect(res1.stored.width).toBe(64);
        expect(res1.stored.height).toBe(48);
        expect(res1.stored.contentType).toBe("image/png");
        expect(vault.get(res1.stored.vaultRef)?.sha256).toBe(pngSha);
      }
      expect(seenBodies[0]).toEqual({
        model: "synthetic-image-model-v1",
        prompt: "a lighthouse at dawn",
        aspect_ratio: "16:9",
        image: "REF_IMAGE_B64",
      });

      const res2 = await venice.submit(
        {
          kind: "image",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "synthetic-image-model-v1",
          prompt: "second prompt",
        },
        ctx,
        sink,
      );
      expect(res2.kind).toBe("sync");
      if (res2.kind === "sync") {
        expect(res2.receiptId).toBe("req-img-b64-2");
        expect(res2.stored.sha256).toBe(pngSha);
      }

      const res3 = await venice.submit(
        {
          kind: "image",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "synthetic-image-model-v1",
          prompt: "binary image response",
        },
        ctx,
        sink,
      );
      expect(res3.kind).toBe("sync");
      if (res3.kind === "sync") {
        expect(res3.receiptId).toBe("req-img-bin-3");
        expect(res3.stored.sha256).toBe(pngSha);
        expect(res3.stored.bytes).toBe(png.byteLength);
      }
    } finally {
      await fixture.close();
    }
  });

  it("executes video quote -> queue -> retrieve (pending, raw mp4, ready_url with cross-host auth strip) -> complete", async () => {
    const mp4 = buildSyntheticMp4({
      width: 1280,
      height: 720,
      durationSec: 5,
      fps: 24,
      timescale: 24_000,
      videoCodec: "avc1",
      hasAudioTrack: true,
    });
    const mp4Sha = createHash("sha256").update(mp4).digest("hex");
    const secretToken = "sk-venice-secret-token-9876543210";
    let retrieveCalls = 0;
    const apiAuthHeaders: Array<string | undefined> = [];
    const cdnAuthHeaders: Array<string | undefined> = [];
    const completedQueueIds: string[] = [];

    const apiServer = await startLoopbackServer((req, res, bodyText) => {
      apiAuthHeaders.push(req.headers.authorization);
      const parsed = bodyText.length > 0 ? (JSON.parse(bodyText) as Record<string, unknown>) : {};

      if (req.url === "/api/v1/video/quote") {
        expect(parsed).toEqual({
          model: "synthetic-video-model-v1",
          duration: "5s",
          resolution: "720p",
          aspect_ratio: "16:9",
          audio: true,
        });
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.425 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        expect(parsed.model).toBe("synthetic-video-model-v1");
        expect(parsed.prompt).toBe("ocean waves at sunset");
        expect(parsed.image_url).toBe("data:image/png;base64,QUJD");
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "q-venice-777" }));
        return;
      }
      if (req.url === "/api/v1/video/retrieve") {
        expect(parsed).toEqual({
          queue_id: "q-venice-777",
          model: "synthetic-video-model-v1",
          delete_media_on_completion: false,
        });
        retrieveCalls += 1;
        if (retrieveCalls === 1) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ status: "PROCESSING", average_execution_time: 12_000 }));
          return;
        }
        if (retrieveCalls === 2) {
          res.writeHead(200, { "Content-Type": "video/mp4" });
          res.end(mp4);
          return;
        }
        if (retrieveCalls === 3) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(
            JSON.stringify({
              status: "COMPLETED",
              download_url: "https://cdn.venice-downloads.test/renders/q-venice-777.mp4",
            }),
          );
          return;
        }
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ status: "failed", error_code: "safety_filter" }));
        return;
      }
      if (req.url === "/api/v1/video/complete") {
        completedQueueIds.push(String(parsed.queue_id));
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ success: true }));
        return;
      }
      res.writeHead(404, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: "not_found" }));
    });

    const cdnServer = await startLoopbackServer((req, res) => {
      cdnAuthHeaders.push(req.headers.authorization);
      if (req.url === "/renders/q-venice-777.mp4") {
        res.writeHead(200, { "Content-Type": "video/mp4" });
        res.end(mp4);
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const recorded: PinnedTransportRequest[] = [];
      const transport = createLoopbackHostRouterTransport(
        {
          "api.venice.test": apiServer.port,
          "cdn.venice-downloads.test": cdnServer.port,
        },
        recorded,
      );

      const endpoint = "https://api.venice.test/api/v1";
      const ctx = createMediaAdapterContext({
        endpoint,
        authorization: `Bearer ${secretToken}`,
        allowedHosts: ["api.venice.test"],
        tmpDir,
        ssrfOptions: { resolveAll: PUBLIC_DNS },
        transport,
      });
      const venice = createVeniceMediaAdapter();

      const reqInput = {
        kind: "video" as const,
        endpoint,
        model: "synthetic-video-model-v1",
        prompt: "ocean waves at sunset",
        duration: "5s",
        resolution: "720p",
        aspectRatio: "16:9",
        audio: true,
        referenceImageBase64: "QUJD",
      };

      const quote = await venice.quote?.(reqInput, ctx);
      expect(quote).toEqual({ costMicros: 425_000 });

      const submitted = await venice.submit(reqInput, ctx, sink);
      expect(submitted).toEqual({ kind: "queued", remoteJobId: "q-venice-777" });

      const job = {
        kind: "video" as const,
        endpoint,
        model: "synthetic-video-model-v1",
        remoteJobId: "q-venice-777",
      };

      const pollPending = await venice.poll(job, ctx, sink);
      expect(pollPending).toEqual({ status: "pending" });

      const pollRaw = await venice.poll(job, ctx, sink);
      expect(pollRaw.status).toBe("ready");
      if (pollRaw.status === "ready") {
        expect(pollRaw.stored.sha256).toBe(mp4Sha);
        expect(pollRaw.stored.probe?.hasAudioTrack).toBe(true);
        expect(pollRaw.stored.probe?.width).toBe(1280);
        expect(pollRaw.stored.probe?.height).toBe(720);
        expect(pollRaw.stored.probe).toBeDefined();
        if (pollRaw.stored.probe) {
          expect(
            MediaProbePayloadSchema.safeParse(
              toMediaProbePayload(pollRaw.stored.probe, pollRaw.stored.vaultRef),
            ).success,
          ).toBe(true);
        }
      }

      const pollUrl = await venice.poll(job, ctx, sink);
      expect(pollUrl).toEqual({
        status: "ready_url",
        downloadUrl: "https://cdn.venice-downloads.test/renders/q-venice-777.mp4",
      });

      if (pollUrl.status === "ready_url") {
        const downloaded = await ctx.downloadExternal(pollUrl.downloadUrl, sink, { kind: "video" });
        expect(downloaded.sha256).toBe(mp4Sha);
        expect(downloaded.probe?.videoCodec).toBe("avc1");
      }

      const pollFailed = await venice.poll(job, ctx, sink);
      expect(pollFailed).toEqual({ status: "failed", code: "venice_failed" });

      await venice.complete?.(job, ctx);
      expect(completedQueueIds).toEqual(["q-venice-777"]);

      expect(apiAuthHeaders.every((hdr) => hdr === `Bearer ${secretToken}`)).toBe(true);
      expect(cdnAuthHeaders).toEqual([undefined]);
      const cdnRecorded = recorded.find((r) => r.url.hostname === "cdn.venice-downloads.test");
      expect(cdnRecorded?.headers.authorization).toBeUndefined();
    } finally {
      await apiServer.close();
      await cdnServer.close();
    }
  });

  it("maps 4xx responses to structured rejection without leaking Authorization secret", async () => {
    const secret = "sk-venice-top-secret-do-not-leak-999";
    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(422, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: `Invalid request using ${secret}` }));
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const ctx = createMediaAdapterContext({
        endpoint: `${fixture.baseUrl}/api/v1`,
        authorization: `Bearer ${secret}`,
        allowLoopback: true,
        tmpDir,
      });
      const venice = createVeniceMediaAdapter();

      const imgRes = await venice.submit(
        {
          kind: "image",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "synthetic-image-model",
          prompt: "bad prompt",
        },
        ctx,
        sink,
      );
      expect(imgRes).toEqual({ kind: "rejected", httpStatus: 422, code: "http_422" });
      expect(JSON.stringify(imgRes)).not.toContain(secret);

      const vidRes = await venice.submit(
        {
          kind: "video",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "synthetic-video-model",
          prompt: "bad prompt",
        },
        ctx,
        sink,
      );
      expect(vidRes).toEqual({ kind: "rejected", httpStatus: 422, code: "http_422" });
      expect(JSON.stringify(vidRes)).not.toContain(secret);
    } finally {
      await fixture.close();
    }
  });

  it("preserves VPS queue download_url and handles COMPLETED with execution_duration without misclassifying as pending", async () => {
    let pollStep = 0;
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/queue") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            queue_id: "q-vps-101",
            download_url: "https://cdn.venice-vps.test/out/q-vps-101.mp4",
          }),
        );
        return;
      }
      if (req.url === "/api/v1/video/retrieve") {
        pollStep += 1;
        res.writeHead(200, { "Content-Type": "application/json" });
        if (pollStep === 1) {
          res.end(
            JSON.stringify({
              status: "COMPLETED",
              execution_duration: 14_200,
              average_execution_time: 12_000,
            }),
          );
          return;
        }
        res.end(
          JSON.stringify({
            status: "COMPLETED",
            execution_duration: 14_200,
          }),
        );
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const ctx = createMediaAdapterContext({
        endpoint: `${fixture.baseUrl}/api/v1`,
        allowLoopback: true,
        tmpDir,
      });
      const venice = createVeniceMediaAdapter();

      const submitted = await venice.submit(
        {
          kind: "video",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "vps-video-model",
          prompt: "vps clip",
        },
        ctx,
        sink,
      );
      expect(submitted).toEqual({
        kind: "queued",
        remoteJobId: "q-vps-101",
        downloadUrl: "https://cdn.venice-vps.test/out/q-vps-101.mp4",
      });

      const pollWithPinnedUrl = await venice.poll(
        {
          kind: "video",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "vps-video-model",
          remoteJobId: "q-vps-101",
          downloadUrl: submitted.kind === "queued" ? submitted.downloadUrl : undefined,
        },
        ctx,
        sink,
      );
      expect(pollWithPinnedUrl).toEqual({
        status: "ready_url",
        downloadUrl: "https://cdn.venice-vps.test/out/q-vps-101.mp4",
      });

      const pollWithoutUrl = await venice.poll(
        {
          kind: "video",
          endpoint: `${fixture.baseUrl}/api/v1`,
          model: "vps-video-model",
          remoteJobId: "q-vps-101",
        },
        ctx,
        sink,
      );
      expect(pollWithoutUrl).toEqual({
        status: "failed",
        code: "venice_completed_without_media",
      });
    } finally {
      await fixture.close();
    }
  });

  it("rejects provider metadata (queue_id, receiptId, download_url) that echoes API secret", async () => {
    const secret = "sk-venice-echo-guard-987654321";
    let call = 0;
    const fixture = await startLoopbackServer((req, res) => {
      call += 1;
      if (req.url === "/api/v1/video/queue") {
        res.writeHead(200, { "Content-Type": "application/json" });
        if (call === 1) {
          res.end(JSON.stringify({ queue_id: `echo-${secret}` }));
          return;
        }
        res.end(
          JSON.stringify({
            queue_id: "safe-queue-id",
            download_url: `https://cdn.test/video.mp4?key=${secret}`,
          }),
        );
        return;
      }
      if (req.url === "/api/v1/image/generate") {
        res.writeHead(200, {
          "Content-Type": "image/png",
          "X-Venice-Request-Id": `req-${secret}`,
        });
        res.end(buildSyntheticPng(16, 16));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const ctx = createMediaAdapterContext({
        endpoint: `${fixture.baseUrl}/api/v1`,
        authorization: `Bearer ${secret}`,
        allowLoopback: true,
        tmpDir,
      });
      const venice = createVeniceMediaAdapter();

      await expect(
        venice.submit(
          {
            kind: "video",
            endpoint: `${fixture.baseUrl}/api/v1`,
            model: "m1",
            prompt: "echo queue id",
          },
          ctx,
          sink,
        ),
      ).rejects.toMatchObject({ code: "secret_echoed_in_response" });

      await expect(
        venice.submit(
          {
            kind: "video",
            endpoint: `${fixture.baseUrl}/api/v1`,
            model: "m1",
            prompt: "echo download url",
          },
          ctx,
          sink,
        ),
      ).rejects.toMatchObject({ code: "secret_echoed_in_response" });

      await expect(
        venice.submit(
          {
            kind: "image",
            endpoint: `${fixture.baseUrl}/api/v1`,
            model: "m1",
            prompt: "echo receipt id",
          },
          ctx,
          sink,
        ),
      ).rejects.toMatchObject({ code: "secret_echoed_in_response" });
    } finally {
      await fixture.close();
    }
  });

  it("quotes image models via GET /models?type=image, keeps processing+download_url pending, allowlists error codes, checks short secrets, rejects missing reference images, and times out hanging /video/retrieve headers", async () => {
    let retrieveMode: "processing_with_url" | "error_with_secret" | "hang" = "processing_with_url";
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/models?type=image" && req.method === "GET") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            data: [
              {
                id: "model-spec-priced",
                model_spec: { pricing: { generation: { usd: 0.035 } } },
              },
              {
                id: "direct-priced",
                pricing: { generation: { usd: 0.012 } },
              },
              {
                id: "unpriced-model",
              },
            ],
          }),
        );
        return;
      }
      if (req.url === "/api/v1/video/retrieve") {
        if (retrieveMode === "processing_with_url") {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(
            JSON.stringify({
              status: "processing",
              download_url: "https://cdn.venice-downloads.test/partial.mp4",
            }),
          );
          return;
        }
        if (retrieveMode === "error_with_secret") {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(
            JSON.stringify({
              status: "error",
              error_code: "leaked_abc_provider_detail",
            }),
          );
          return;
        }
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const homeDir = createTempDir();
      const tmpDir = createTempDir();
      const vault = createDiskArtifactVault(homeDir);
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const venice = createVeniceMediaAdapter();
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({
        endpoint,
        authorization: "Bearer abc",
        allowLoopback: true,
        timeoutMs: 50,
        downloadTimeoutMs: 500,
        tmpDir,
        resolveReferenceImageBase64: async () => null,
      });

      expect(() =>
        assertMetadataFreeOfSecrets("job-abc-1", ctx.knownSecrets, "remoteJobId"),
      ).toThrow(/echoed sensitive credential/i);

      expect(
        await venice.quote?.(
          { kind: "image", endpoint, model: "model-spec-priced", prompt: "x" },
          ctx,
        ),
      ).toEqual({ costMicros: 35_000 });
      expect(
        await venice.quote?.({ kind: "image", endpoint, model: "direct-priced", prompt: "x" }, ctx),
      ).toEqual({ costMicros: 12_000 });
      expect(
        await venice.quote?.(
          { kind: "image", endpoint, model: "unpriced-model", prompt: "x" },
          ctx,
        ),
      ).toEqual({ costMicros: 0 });
      expect(
        await venice.quote?.({ kind: "image", endpoint, model: "unknown-model", prompt: "x" }, ctx),
      ).toEqual({ costMicros: 0 });

      await expect(
        venice.submit(
          {
            kind: "video",
            endpoint,
            model: "vid-1",
            prompt: "missing ref",
            referenceImageSha256: "b".repeat(64),
          },
          ctx,
          sink,
        ),
      ).rejects.toMatchObject({ code: "reference_image_unavailable" });

      const job = {
        kind: "video" as const,
        endpoint,
        model: "vid-1",
        remoteJobId: "q-order-1",
      };
      expect(await venice.poll(job, ctx, sink)).toEqual({ status: "pending" });

      retrieveMode = "error_with_secret";
      expect(await venice.poll(job, ctx, sink)).toEqual({
        status: "failed",
        code: "venice_error",
      });

      retrieveMode = "hang";
      const hangStart = Date.now();
      await expect(venice.poll(job, ctx, sink)).rejects.toMatchObject({
        code: "transfer_timeout",
      });
      expect(Date.now() - hangStart).toBeLessThan(350);
    } finally {
      await fixture.close();
    }
  });

  it("parses real width and height for JPEG and WebP (VP8, VP8L, VP8X) images and rejects corrupt dimensions", async () => {
    const homeDir = createTempDir();
    const tmpDir = createTempDir();
    const vault = createDiskArtifactVault(homeDir);
    const sink = createMediaArtifactSink({ vault, tmpDir });

    const jpeg = buildSyntheticJpeg(640, 480, 128);
    const storedJpeg = await sink.commitBase64({
      kind: "image",
      base64: jpeg.toString("base64"),
      contentType: "image/jpeg",
    });
    expect(storedJpeg.contentType).toBe("image/jpeg");
    expect(storedJpeg.width).toBe(640);
    expect(storedJpeg.height).toBe(480);

    const webpVp8 = buildSyntheticWebp(320, 240, "vp8");
    const storedVp8 = await sink.commitBase64({
      kind: "image",
      base64: webpVp8.toString("base64"),
      contentType: "image/webp",
    });
    expect(storedVp8.contentType).toBe("image/webp");
    expect(storedVp8.width).toBe(320);
    expect(storedVp8.height).toBe(240);

    const webpVp8l = buildSyntheticWebp(512, 384, "vp8l");
    const storedVp8l = await sink.commitBase64({
      kind: "image",
      base64: webpVp8l.toString("base64"),
      contentType: "image/webp",
    });
    expect(storedVp8l.contentType).toBe("image/webp");
    expect(storedVp8l.width).toBe(512);
    expect(storedVp8l.height).toBe(384);

    const webpVp8x = buildSyntheticWebp(1024, 768, "vp8x");
    const storedVp8x = await sink.commitBase64({
      kind: "image",
      base64: webpVp8x.toString("base64"),
      contentType: "image/webp",
    });
    expect(storedVp8x.contentType).toBe("image/webp");
    expect(storedVp8x.width).toBe(1024);
    expect(storedVp8x.height).toBe(768);

    const corruptJpeg = Buffer.from([0xff, 0xd8, 0xff, 0xd9]);
    await expect(
      sink.commitBase64({
        kind: "image",
        base64: corruptJpeg.toString("base64"),
        contentType: "image/jpeg",
      }),
    ).rejects.toThrow(/valid PNG\/JPEG\/WebP/i);

    const corruptWebp = Buffer.from("RIFF\x10\x00\x00\x00WEBPVPX0\x00\x00\x00\x00", "latin1");
    await expect(
      sink.commitBase64({
        kind: "image",
        base64: corruptWebp.toString("base64"),
        contentType: "image/webp",
      }),
    ).rejects.toThrow(/valid PNG\/JPEG\/WebP/i);

    // Extended ITU-T T.81 JPEG SOF marker (0xC9 arithmetic sequential)
    const sof9Jpeg = Buffer.from([
      0xff, 0xd8, 0xff, 0xc9, 0x00, 0x0b, 0x08, 0x01, 0xe0, 0x02, 0x80, 0x01, 0x01, 0x11, 0x00,
      0xff, 0xd9,
    ]);
    const storedSof9 = await sink.commitBase64({
      kind: "image",
      base64: sof9Jpeg.toString("base64"),
      contentType: "image/jpeg",
    });
    expect(storedSof9.contentType).toBe("image/jpeg");
    expect(storedSof9.width).toBe(640);
    expect(storedSof9.height).toBe(480);
  });
});
