import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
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
import { createDiskArtifactVault } from "../bots/p45-wiring/adapters";
import { HttpEndpointGateError } from "./http-endpoint-gate";
import {
  DEFAULT_JSON_MAX_BYTES,
  DEFAULT_MEDIA_MAX_BYTES,
  DEFAULT_STREAM_TIMEOUT_MS,
  downloadExternal,
  type PinnedHttpTransport,
  type PinnedTransportRequest,
  pinnedHttpsRequest,
} from "./pinned-https-stream";
import type { DnsResolveAll } from "./ssrf-policy";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];

interface LoopbackFixture {
  readonly server: Server;
  readonly port: number;
  readonly baseUrl: string;
  readonly close: () => Promise<void>;
}

async function startLoopbackServer(
  handler: (req: IncomingMessage, res: ServerResponse) => void,
): Promise<LoopbackFixture> {
  const server = createServer(handler);
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    server,
    port,
    baseUrl: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
      }),
  };
}

function createLoopbackProxyTransport(
  localPort: number,
  recorded: PinnedTransportRequest[],
): PinnedHttpTransport {
  return (reqInput) => {
    recorded.push(reqInput);
    const localUrl = new URL(
      `${reqInput.url.pathname}${reqInput.url.search}`,
      `http://127.0.0.1:${localPort}`,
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
  const dir = mkdtempSync(join(tmpdir(), "af-pinned-stream-test-"));
  activeTempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (activeTempDirs.length > 0) {
    const dir = activeTempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("pinned-https-stream", () => {
  it("exports expected streaming defaults", () => {
    expect(DEFAULT_JSON_MAX_BYTES).toBe(64 * 1024);
    expect(DEFAULT_MEDIA_MAX_BYTES).toBe(268_435_456);
    expect(DEFAULT_STREAM_TIMEOUT_MS).toBeGreaterThanOrEqual(30_000);
  });

  it("blocks remote live requests in VITEST when no mock transport is injected", async () => {
    await expect(
      pinnedHttpsRequest("https://api.example.com/v1/generate", {
        allowedHosts: ["api.example.com"],
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({
      code: "vitest_live_network_blocked",
      statusClass: "blocked",
    });

    await expect(
      downloadExternal("https://cdn.example.net/output/video.mp4", {
        apiHost: "api.example.com",
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({
      code: "vitest_live_network_blocked",
      statusClass: "blocked",
    });
  });

  it("blocks 3xx redirects without following Location", async () => {
    let secretHits = 0;
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/redirect") {
        res.writeHead(302, { Location: "/secret" });
        res.end();
        return;
      }
      secretHits += 1;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ leaked: true }));
    });

    try {
      await expect(pinnedHttpsRequest(`${fixture.baseUrl}/redirect`)).rejects.toMatchObject({
        code: "redirect_blocked",
        statusClass: "redirect",
        upstreamStatus: 302,
      });

      const recorded: PinnedTransportRequest[] = [];
      await expect(
        downloadExternal("https://cdn.example.net/redirect", {
          apiHost: "api.example.com",
          ssrfOptions: { resolveAll: PUBLIC_DNS },
          transport: createLoopbackProxyTransport(fixture.port, recorded),
        }),
      ).rejects.toMatchObject({
        code: "redirect_blocked",
        statusClass: "redirect",
        upstreamStatus: 302,
      });

      expect(secretHits).toBe(0);
    } finally {
      await fixture.close();
    }
  });

  it("strips Authorization on cross-host downloadExternal while preserving it on same apiHost", async () => {
    const receivedAuthHeaders: Array<string | undefined> = [];
    const mediaBytes = Buffer.from("00000018ftypmp42-sample-video-payload");
    const expectedSha = createHash("sha256").update(mediaBytes).digest("hex");

    const fixture = await startLoopbackServer((req, res) => {
      receivedAuthHeaders.push(req.headers.authorization);
      res.writeHead(200, {
        "Content-Type": "video/mp4",
        "Content-Length": String(mediaBytes.length),
      });
      res.end(mediaBytes);
    });

    const tmpDir = createTempDir();
    try {
      const crossHostRequests: PinnedTransportRequest[] = [];
      const crossRes = await downloadExternal("https://cdn-media.example.net/job-1.mp4", {
        apiHost: "api.example.com",
        authorization: "Bearer sk-live-secret-key-1234567890abcdef",
        headers: { "X-Trace-Id": "trace-1" },
        tmpDir,
        ssrfOptions: { resolveAll: PUBLIC_DNS },
        transport: createLoopbackProxyTransport(fixture.port, crossHostRequests),
      });
      expect(crossRes.kind).toBe("file");
      if (crossRes.kind === "file") {
        expect(crossRes.contentType).toBe("video/mp4");
        expect(crossRes.bytes).toBe(mediaBytes.length);
        expect(crossRes.sha256).toBe(expectedSha);
        expect(readFileSync(crossRes.tmpPath)).toEqual(mediaBytes);
      }
      expect(crossHostRequests[0]?.agent).toBe(false);
      expect(crossHostRequests[0]?.servername).toBe("cdn-media.example.net");
      expect(crossHostRequests[0]?.headers.authorization).toBeUndefined();
      expect(receivedAuthHeaders[0]).toBeUndefined();

      const sameHostRequests: PinnedTransportRequest[] = [];
      const sameRes = await downloadExternal("https://api.example.com/v1/files/job-1.mp4", {
        apiHost: "api.example.com",
        authorization: "Bearer sk-live-secret-key-1234567890abcdef",
        tmpDir,
        ssrfOptions: { resolveAll: PUBLIC_DNS },
        transport: createLoopbackProxyTransport(fixture.port, sameHostRequests),
      });
      expect(sameRes.kind).toBe("file");
      expect(sameHostRequests[0]?.headers.authorization).toBe(
        "Bearer sk-live-secret-key-1234567890abcdef",
      );
      expect(receivedAuthHeaders[1]).toBe("Bearer sk-live-secret-key-1234567890abcdef");
    } finally {
      await fixture.close();
    }
  });

  it("reads bounded JSON up to 64 KiB and rejects oversized JSON via both content-length and chunked stream", async () => {
    const oversizedJson = JSON.stringify({ data: "a".repeat(70 * 1024) });
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/ok-json") {
        res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
        res.end(JSON.stringify({ id: "job-42", status: "queued" }));
        return;
      }
      if (req.url === "/huge-json-cl") {
        res.writeHead(200, {
          "Content-Type": "application/json",
          "Content-Length": String(Buffer.byteLength(oversizedJson)),
        });
        res.end(oversizedJson);
        return;
      }
      if (req.url === "/huge-json-chunked") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.write(oversizedJson.slice(0, 40 * 1024));
        res.end(oversizedJson.slice(40 * 1024));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const okRes = await pinnedHttpsRequest(`${fixture.baseUrl}/ok-json`);
      expect(okRes.kind).toBe("json");
      if (okRes.kind === "json") {
        expect(okRes.status).toBe(200);
        expect(okRes.body).toEqual({ id: "job-42", status: "queued" });
      }

      await expect(pinnedHttpsRequest(`${fixture.baseUrl}/huge-json-cl`)).rejects.toMatchObject({
        code: "json_size_limit_exceeded",
        statusClass: "limit",
      });

      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/huge-json-chunked`),
      ).rejects.toMatchObject({
        code: "json_size_limit_exceeded",
        statusClass: "limit",
      });
    } finally {
      await fixture.close();
    }
  });

  it("streams binary media directly to temp file with incremental sha256 and cleans up temp file on maxBytes overflow", async () => {
    const validChunk = Buffer.alloc(16 * 1024, 0x5a);
    const totalValidPayload = Buffer.concat([validChunk, validChunk, validChunk]);
    const expectedSha = createHash("sha256").update(totalValidPayload).digest("hex");

    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/media-ok") {
        res.writeHead(200, { "Content-Type": "image/png" });
        res.write(validChunk);
        res.write(validChunk);
        res.end(validChunk);
        return;
      }
      if (req.url === "/media-overflow-cl") {
        res.writeHead(200, {
          "Content-Type": "video/mp4",
          "Content-Length": String(1024 * 1024),
        });
        res.end(Buffer.alloc(1024));
        return;
      }
      if (req.url === "/media-overflow-chunked") {
        res.writeHead(200, { "Content-Type": "video/mp4" });
        res.write(Buffer.alloc(12 * 1024, 0x11));
        res.write(Buffer.alloc(12 * 1024, 0x22));
        res.end(Buffer.alloc(12 * 1024, 0x33));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const tmpDir = createTempDir();
    try {
      const okRes = await pinnedHttpsRequest(`${fixture.baseUrl}/media-ok`, {
        tmpDir,
        maxBytes: 64 * 1024,
      });
      expect(okRes.kind).toBe("file");
      if (okRes.kind === "file") {
        expect(okRes.bytes).toBe(totalValidPayload.length);
        expect(okRes.sha256).toBe(expectedSha);
        expect(okRes.contentType).toBe("image/png");
        expect(existsSync(okRes.tmpPath)).toBe(true);
        expect(readFileSync(okRes.tmpPath)).toEqual(totalValidPayload);
        rmSync(okRes.tmpPath, { force: true });
      }
      expect(readdirSync(tmpDir)).toEqual([]);

      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/media-overflow-cl`, {
          tmpDir,
          maxBytes: 32 * 1024,
        }),
      ).rejects.toMatchObject({
        code: "size_limit_exceeded",
        statusClass: "limit",
      });
      expect(readdirSync(tmpDir)).toEqual([]);

      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/media-overflow-chunked`, {
          tmpDir,
          maxBytes: 20 * 1024,
        }),
      ).rejects.toMatchObject({
        code: "size_limit_exceeded",
        statusClass: "limit",
      });
      expect(readdirSync(tmpDir)).toEqual([]);
    } finally {
      await fixture.close();
    }
  });

  it("never includes upstream error bodies or echoed secrets straddling byte 512 on non-2xx responses", async () => {
    const leakedProviderKey = "sk-live-upstreamleakedkey1234567890";
    const leakedCustomSecret = "custom-bearer-secret-xyz987654321";
    const straddleSecret = "sk-live-straddleboundary512secret99887766";
    const straddleBody500 = `${"a".repeat(504)}${straddleSecret} internal-stack-trace`;
    const straddleBody400 = `${"b".repeat(504)}${straddleSecret} raw-upstream-validation-body`;

    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/err-sk") {
        res.writeHead(401, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            error: `Invalid API key ${leakedProviderKey} at https://api.example.com/v1?token=${leakedProviderKey}`,
          }),
        );
        return;
      }
      if (req.url === "/err-custom") {
        res.writeHead(502, { "Content-Type": "text/plain" });
        res.end(`Gateway failed with token ${leakedCustomSecret}`);
        return;
      }
      if (req.url === "/err-straddle-500") {
        res.writeHead(500, { "Content-Type": "text/plain" });
        res.end(straddleBody500);
        return;
      }
      if (req.url === "/err-straddle-400") {
        res.writeHead(400, { "Content-Type": "text/plain" });
        res.end(straddleBody400);
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      let caughtSk: unknown;
      try {
        await pinnedHttpsRequest(`${fixture.baseUrl}/err-sk`);
      } catch (err) {
        caughtSk = err;
      }
      expect(caughtSk).toBeInstanceOf(HttpEndpointGateError);
      const errSk = caughtSk as HttpEndpointGateError;
      expect(errSk.code).toBe("upstream_http_error");
      expect(errSk.statusClass).toBe("client");
      expect(errSk.upstreamStatus).toBe(401);
      expect(errSk.message).toBe("Upstream HTTP error 401");
      expect(errSk.scrubbedDetail).toBeUndefined();
      expect(errSk.message).not.toContain(leakedProviderKey);
      expect(errSk.message).not.toContain("https://api.example.com");
      expect("cause" in errSk).toBe(false);

      let caughtCustom: unknown;
      try {
        await pinnedHttpsRequest(`${fixture.baseUrl}/err-custom`, {
          apiHost: `127.0.0.1:${fixture.port}`,
          authorization: `Bearer ${leakedCustomSecret}`,
        });
      } catch (err) {
        caughtCustom = err;
      }
      expect(caughtCustom).toBeInstanceOf(HttpEndpointGateError);
      const errCustom = caughtCustom as HttpEndpointGateError;
      expect(errCustom.code).toBe("upstream_http_error");
      expect(errCustom.statusClass).toBe("server");
      expect(errCustom.upstreamStatus).toBe(502);
      expect(errCustom.message).toBe("Upstream HTTP error 502");
      expect(errCustom.scrubbedDetail).toBeUndefined();
      expect(errCustom.message).not.toContain(leakedCustomSecret);

      for (const [path, expectedStatus, expectedClass] of [
        ["/err-straddle-500", 500, "server"],
        ["/err-straddle-400", 400, "client"],
      ] as const) {
        let caughtStraddle: unknown;
        try {
          await pinnedHttpsRequest(`${fixture.baseUrl}${path}`, {
            apiHost: `127.0.0.1:${fixture.port}`,
            authorization: `Bearer ${straddleSecret}`,
          });
        } catch (err) {
          caughtStraddle = err;
        }
        expect(caughtStraddle).toBeInstanceOf(HttpEndpointGateError);
        const errStraddle = caughtStraddle as HttpEndpointGateError;
        expect(errStraddle.code).toBe("upstream_http_error");
        expect(errStraddle.statusClass).toBe(expectedClass);
        expect(errStraddle.upstreamStatus).toBe(expectedStatus);
        expect(errStraddle.message).toBe(`Upstream HTTP error ${expectedStatus}`);
        expect(errStraddle.scrubbedDetail).toBeUndefined();
        expect(errStraddle.message).not.toContain(straddleSecret.slice(0, 8));
        expect(errStraddle.message).not.toContain("internal-stack-trace");
        expect(errStraddle.message).not.toContain("raw-upstream-validation-body");
        expect(errStraddle.message).not.toContain("aaaaaaaa");
        expect(errStraddle.message).not.toContain("bbbbbbbb");
      }
    } finally {
      await fixture.close();
    }
  });

  it("enforces a single deadline and AbortSignal across DNS lookup through transfer", async () => {
    const timers: NodeJS.Timeout[] = [];
    const recorded: PinnedTransportRequest[] = [];
    const fixture = await startLoopbackServer((_req, res) => {
      const t = setTimeout(() => {
        if (!res.destroyed) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ ok: true }));
        }
      }, 90);
      t.unref();
      timers.push(t);
    });

    const hangingDns: DnsResolveAll = () => new Promise(() => undefined);

    try {
      await expect(
        pinnedHttpsRequest("https://api.example.com/v1/jobs", {
          allowedHosts: ["api.example.com"],
          timeoutMs: 60,
          ssrfOptions: { resolveAll: hangingDns },
          transport: createLoopbackProxyTransport(fixture.port, recorded),
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });
      expect(recorded).toHaveLength(0);

      const ac = new AbortController();
      const abortTimer = setTimeout(() => ac.abort(), 30);
      timers.push(abortTimer);

      await expect(
        downloadExternal("https://cdn.example.net/output.mp4", {
          apiHost: "api.example.com",
          timeoutMs: 5_000,
          signal: ac.signal,
          ssrfOptions: { resolveAll: hangingDns },
          transport: createLoopbackProxyTransport(fixture.port, recorded),
        }),
      ).rejects.toMatchObject({
        code: "transfer_aborted",
        statusClass: "aborted",
      });
      expect(recorded).toHaveLength(0);

      const slowDns: DnsResolveAll = () =>
        new Promise((resolve) => {
          const t = setTimeout(() => resolve([{ address: "93.184.216.34", family: 4 }]), 60);
          t.unref();
          timers.push(t);
        });

      await expect(
        pinnedHttpsRequest("https://api.example.com/v1/jobs", {
          allowedHosts: ["api.example.com"],
          timeoutMs: 110,
          ssrfOptions: { resolveAll: slowDns },
          transport: createLoopbackProxyTransport(fixture.port, recorded),
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });
    } finally {
      for (const t of timers) clearTimeout(t);
      await fixture.close();
    }
  });

  it("handles AbortSignal and timeoutMs cleanly and removes partial temp files", async () => {
    const timers: NodeJS.Timeout[] = [];
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/slow-stream") {
        res.writeHead(200, { "Content-Type": "video/mp4" });
        res.write(Buffer.alloc(4096, 0xaa));
        const t = setTimeout(() => {
          if (!res.destroyed) res.end(Buffer.alloc(4096, 0xbb));
        }, 5_000);
        t.unref();
        timers.push(t);
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const tmpDir = createTempDir();
    try {
      const ac = new AbortController();
      setTimeout(() => ac.abort(), 50);

      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/slow-stream`, {
          tmpDir,
          signal: ac.signal,
          timeoutMs: 5_000,
        }),
      ).rejects.toMatchObject({
        code: "transfer_aborted",
        statusClass: "aborted",
      });
      expect(readdirSync(tmpDir)).toEqual([]);

      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/slow-stream`, {
          tmpDir,
          timeoutMs: 60,
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });
      expect(readdirSync(tmpDir)).toEqual([]);
    } finally {
      for (const t of timers) clearTimeout(t);
      await fixture.close();
    }
  });

  it("streams media from downloadExternal directly into DiskArtifactVault via putFile", async () => {
    const payload = Buffer.alloc(128 * 1024, 0x42);
    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(200, { "Content-Type": "video/mp4" });
      res.write(payload.subarray(0, 64 * 1024));
      res.end(payload.subarray(64 * 1024));
    });

    const tmpDir = createTempDir();
    const vaultHome = createTempDir();
    const vault = createDiskArtifactVault(vaultHome);
    const recorded: PinnedTransportRequest[] = [];
    try {
      const dl = await downloadExternal("https://cdn.example.net/render.mp4", {
        apiHost: "api.example.com",
        authorization: "Bearer sk-live-must-not-leak-1234567890abcd",
        tmpDir,
        ssrfOptions: { resolveAll: PUBLIC_DNS },
        transport: createLoopbackProxyTransport(fixture.port, recorded),
      });
      expect(dl.kind).toBe("file");
      if (dl.kind !== "file") return;

      const committed = await vault.putFile(dl.tmpPath, dl.sha256);
      expect(committed.vaultRef).toBe(`sha256:${dl.sha256}`);
      expect(committed.bytes).toBe(payload.length);
      expect(existsSync(dl.tmpPath)).toBe(false);
      expect(vault.get(committed.vaultRef)?.bytes).toEqual(payload);
    } finally {
      await fixture.close();
    }
  });

  it("honors exact sub-25ms timeoutMs (1ms rejects 11ms response) and bounds headers/JSON by headerTimeoutMs while allowing slower binary streams", async () => {
    const timers: NodeJS.Timeout[] = [];
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/delay-11ms") {
        const t = setTimeout(() => {
          if (!res.destroyed) {
            res.writeHead(200, { "Content-Type": "application/json" });
            res.end(JSON.stringify({ ok: true }));
          }
        }, 15);
        t.unref();
        timers.push(t);
        return;
      }
      if (req.url === "/hang-headers") {
        return;
      }
      if (req.url === "/slow-binary") {
        res.writeHead(200, { "Content-Type": "video/mp4" });
        res.write(Buffer.alloc(1024, 0x11));
        const t = setTimeout(() => {
          if (!res.destroyed) {
            res.end(Buffer.alloc(1024, 0x22));
          }
        }, 110);
        t.unref();
        timers.push(t);
        return;
      }
      if (req.url === "/slow-json-body") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.write('{"status":');
        const t = setTimeout(() => {
          if (!res.destroyed) {
            res.end('"ok"}');
          }
        }, 200);
        t.unref();
        timers.push(t);
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const tmpDir = createTempDir();
    try {
      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/delay-11ms`, {
          timeoutMs: 1,
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });

      const hangStart = Date.now();
      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/hang-headers`, {
          headerTimeoutMs: 50,
          timeoutMs: 500,
          tmpDir,
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });
      const hangElapsed = Date.now() - hangStart;
      expect(hangElapsed).toBeLessThan(350);

      const jsonBodyStart = Date.now();
      await expect(
        pinnedHttpsRequest(`${fixture.baseUrl}/slow-json-body`, {
          headerTimeoutMs: 50,
          timeoutMs: 500,
          tmpDir,
        }),
      ).rejects.toMatchObject({
        code: "transfer_timeout",
        statusClass: "aborted",
      });
      expect(Date.now() - jsonBodyStart).toBeLessThan(350);

      const binaryRes = await pinnedHttpsRequest(`${fixture.baseUrl}/slow-binary`, {
        headerTimeoutMs: 50,
        timeoutMs: 500,
        tmpDir,
      });
      expect(binaryRes.kind).toBe("file");
      if (binaryRes.kind === "file") {
        expect(binaryRes.bytes).toBe(2048);
        rmSync(binaryRes.tmpPath, { force: true });
      }
    } finally {
      for (const t of timers) clearTimeout(t);
      await fixture.close();
    }
  });
});
