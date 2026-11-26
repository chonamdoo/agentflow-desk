import { describe, expect, it } from "vitest";
import {
  assertVitestNetworkGuardrail,
  computeEndpointTargetRef,
  HttpEndpointGateError,
  isLoopbackEndpointHost,
  normalizeEndpointHostname,
  REDACTED_UPSTREAM_ERROR_MESSAGE,
  scopeEndpointHeaders,
  scrubUpstreamErrorText,
  validateHttpEndpoint,
} from "./http-endpoint-gate";
import type { DnsResolveAll } from "./ssrf-policy";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];

describe("http-endpoint-gate", () => {
  it("blocks SSRF private, LAN, metadata, .local, and .ts.net targets even if listed in allowedHosts", async () => {
    const forbiddenTargets: readonly { readonly url: string; readonly host: string }[] = [
      { url: "https://192.168.1.50/v1/images", host: "192.168.1.50" },
      { url: "https://10.0.0.12/v1/images", host: "10.0.0.12" },
      { url: "https://172.16.4.20/v1/images", host: "172.16.4.20" },
      { url: "https://100.64.0.1/v1/images", host: "100.64.0.1" },
      { url: "https://169.254.169.254/latest/meta-data", host: "169.254.169.254" },
      { url: "https://my-gpu.local/v1/images", host: "my-gpu.local" },
      { url: "https://studio-node.ts.net/v1/images", host: "studio-node.ts.net" },
      {
        url: "https://metadata.google.internal/computeMetadata/v1",
        host: "metadata.google.internal",
      },
      { url: "https://[fd00::1]/v1/images", host: "fd00::1" },
      { url: "https://[fe80::1]/v1/images", host: "fe80::1" },
    ];

    for (const target of forbiddenTargets) {
      let caught: unknown;
      try {
        await validateHttpEndpoint(target.url, {
          allowedHosts: [target.host],
          ssrfOptions: { resolveAll: PUBLIC_DNS },
        });
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(HttpEndpointGateError);
      const gateErr = caught as HttpEndpointGateError;
      expect(gateErr.code).toBe("ssrf_blocked");
      expect(gateErr.statusClass).toBe("blocked");
      expect(gateErr.targetRef).toBe(computeEndpointTargetRef(target.url));
      expect(gateErr.message).not.toContain(target.url);
      expect("cause" in gateErr).toBe(false);
    }
  });

  it("blocks remote hostnames whose DNS resolves to private, CGNAT, or loopback IPs", async () => {
    const privateIps = ["127.0.0.1", "10.1.2.3", "192.168.0.10", "100.100.100.100", "fd7a:115c::1"];
    for (const ip of privateIps) {
      const family = ip.includes(":") ? 6 : 4;
      await expect(
        validateHttpEndpoint("https://api.example.com/v1/media", {
          allowedHosts: ["api.example.com"],
          ssrfOptions: {
            resolveAll: async () => [{ address: ip, family }],
          },
        }),
      ).rejects.toMatchObject({
        code: "ssrf_blocked",
        statusClass: "blocked",
      });
    }
  });

  it("blocks non-allowlisted public hosts and rejects wildcard allowedHosts", async () => {
    await expect(
      validateHttpEndpoint("https://unlisted.example.com/v1/media", {
        allowedHosts: ["api.example.com"],
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({ code: "host_not_allowed", statusClass: "blocked" });

    await expect(
      validateHttpEndpoint("https://api.example.com/v1/media", {
        allowedHosts: ["*.example.com", "*"],
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({ code: "host_not_allowed", statusClass: "blocked" });
  });

  it("enforces remote https-only and standard port 443", async () => {
    await expect(
      validateHttpEndpoint("http://api.example.com/v1/media", {
        allowedHosts: ["api.example.com"],
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({ code: "scheme_not_allowed", statusClass: "blocked" });

    await expect(
      validateHttpEndpoint("https://api.example.com:8443/v1/media", {
        allowedHosts: ["api.example.com"],
        ssrfOptions: { resolveAll: PUBLIC_DNS },
      }),
    ).rejects.toMatchObject({ code: "port_not_allowed", statusClass: "blocked" });

    const validated = await validateHttpEndpoint("https://API.EXAMPLE.COM:443/v1/media", {
      allowedHosts: ["api.example.com"],
      apiHost: "api.example.com",
      authorization: "Bearer sk-test-allowed-1234567890abcdef",
      ssrfOptions: { resolveAll: PUBLIC_DNS },
    });
    expect(validated.kind).toBe("remote");
    expect(validated.hostname).toBe("api.example.com");
    expect(validated.port).toBe(443);
    expect(validated.authorizationAttached).toBe(true);
    expect(validated.headers.authorization).toBe("Bearer sk-test-allowed-1234567890abcdef");
    expect(validated.egressGuard).toBeDefined();
  });

  it("pins remote DNS lookup through createSafeEgressGuard to prevent DNS rebinding", async () => {
    let calls = 0;
    const rebindingDns: DnsResolveAll = async () => {
      calls += 1;
      return calls === 1
        ? [{ address: "93.184.216.34", family: 4 }]
        : [{ address: "127.0.0.1", family: 4 }];
    };

    const validated = await validateHttpEndpoint("https://api.example.com/v1/images", {
      allowedHosts: ["api.example.com"],
      ssrfOptions: { resolveAll: rebindingDns },
    });

    const resolved = await new Promise<{ address: string; family: number }>((resolve, reject) => {
      validated.lookup("api.example.com", { family: 4 }, (err, address, family) => {
        if (err) reject(err);
        else resolve({ address: String(address), family: family ?? 0 });
      });
    });

    expect(resolved).toEqual({ address: "93.184.216.34", family: 4 });
    expect(calls).toBe(1);
  });

  it("allows loopback non-reserved ports (127.0.0.1, ::1, localhost) and blocks reserved ports 4310 and 6768", async () => {
    expect(isLoopbackEndpointHost("127.0.0.1")).toBe(true);
    expect(isLoopbackEndpointHost("::1")).toBe(true);
    expect(isLoopbackEndpointHost("[::1]")).toBe(true);
    expect(isLoopbackEndpointHost("LOCALHOST.")).toBe(true);
    expect(isLoopbackEndpointHost("192.168.1.1")).toBe(false);
    expect(normalizeEndpointHostname("[::1]")).toBe("::1");

    for (const url of [
      "http://127.0.0.1:11434/v1/chat/completions",
      "https://127.0.0.1:11435/v1/images",
      "http://localhost:8188/prompt",
      "http://[::1]:8188/prompt",
    ]) {
      const validated = await validateHttpEndpoint(url);
      expect(validated.kind).toBe("loopback");
      expect(validated.egressGuard).toBeUndefined();
    }

    for (const reservedUrl of [
      "http://127.0.0.1:4310/api/status",
      "https://127.0.0.1:4310/api/status",
      "http://localhost:6768/api/status",
      "http://[::1]:4310/api/status",
      "http://[::1]:6768/api/status",
    ]) {
      await expect(validateHttpEndpoint(reservedUrl)).rejects.toMatchObject({
        code: "reserved_port",
        statusClass: "blocked",
      });
    }
  });

  it("attaches Authorization only when target host matches authorized apiHost and strips it on mismatch", () => {
    const apiTarget = new URL("https://api.example.com/v1/jobs");
    const cdnTarget = new URL("https://cdn.storage.example.net/media/job-1.mp4");
    const secretAuth = "Bearer sk-live-secret-token-9876543210abcdef";

    const matched = scopeEndpointHeaders({
      targetUrl: apiTarget,
      apiHost: "api.example.com",
      headers: { Authorization: secretAuth, Accept: "application/json" },
      targetRef: "abc123",
    });
    expect(matched.authorizationAttached).toBe(true);
    expect(matched.headers.authorization).toBe(secretAuth);
    expect(matched.headers.accept).toBe("application/json");

    const mismatched = scopeEndpointHeaders({
      targetUrl: cdnTarget,
      apiHost: "api.example.com",
      headers: { Authorization: secretAuth, Accept: "*/*" },
      targetRef: "def456",
    });
    expect(mismatched.authorizationAttached).toBe(false);
    expect(mismatched.headers.authorization).toBeUndefined();
    expect(mismatched.headers.accept).toBe("*/*");

    expect(() =>
      scopeEndpointHeaders({
        targetUrl: apiTarget,
        apiHost: "api.example.com",
        headers: { Host: "evil.example.com" },
        targetRef: "abc123",
      }),
    ).toThrowError(HttpEndpointGateError);
  });

  it("fails closed under VITEST when no resolveAll or mock transport is provided for remote hosts", async () => {
    expect(process.env.VITEST).toBe("true");

    await expect(
      validateHttpEndpoint("https://api.example.com/v1/media", {
        allowedHosts: ["api.example.com"],
      }),
    ).rejects.toMatchObject({
      code: "vitest_live_network_blocked",
      statusClass: "blocked",
    });

    expect(() =>
      assertVitestNetworkGuardrail({
        kind: "remote",
        hasMockTransport: false,
        targetRef: "0123456789abcdef",
      }),
    ).toThrowError(HttpEndpointGateError);

    expect(() =>
      assertVitestNetworkGuardrail({
        kind: "remote",
        hasMockTransport: true,
        targetRef: "0123456789abcdef",
      }),
    ).not.toThrow();

    expect(() =>
      assertVitestNetworkGuardrail({
        kind: "loopback",
        hasMockTransport: false,
        targetRef: "0123456789abcdef",
      }),
    ).not.toThrow();
  });

  it("scrubs known secrets, URLs, and falls back to fixed message when detectSecretLeaks triggers", () => {
    const knownOpaque = "my-opaque-provider-secret-99887766";
    const scrubbedKnown = scrubUpstreamErrorText(
      `Invalid credential ${knownOpaque} while calling https://api.example.com/v1?sig=topsecret`,
      [knownOpaque],
    );
    expect(scrubbedKnown).not.toContain(knownOpaque);
    expect(scrubbedKnown).not.toContain("https://api.example.com");
    expect(scrubbedKnown).not.toContain("topsecret");
    expect(scrubbedKnown).toContain("[REDACTED_SECRET]");
    expect(scrubbedKnown).toContain("[REDACTED_URL]");

    const unknownApiKey = "sk-live-unlistedkey1234567890abcdef";
    const fallback = scrubUpstreamErrorText(`Provider rejected key ${unknownApiKey}`);
    expect(fallback).toBe(REDACTED_UPSTREAM_ERROR_MESSAGE);
    expect(fallback).not.toContain(unknownApiKey);

    const err = new HttpEndpointGateError("upstream_http_error", "client", "aabbccdd11223344", {
      message: `Upstream HTTP error (401): ${fallback}`,
      upstreamStatus: 401,
      scrubbedDetail: fallback,
    });
    expect(err.toStructured()).toEqual({
      code: "upstream_http_error",
      statusClass: "client",
      targetRef: "aabbccdd11223344",
    });
  });

  it("scrubs known and pattern-matched secrets straddling byte 512 before truncating", () => {
    const knownKey = "opaque-secret-straddling-512-abcdef9876543210";
    const knownInput = `${"p".repeat(500)} key=${knownKey} trailing`;
    const scrubbedKnown = scrubUpstreamErrorText(knownInput, [knownKey]);
    expect(scrubbedKnown.length).toBeLessThanOrEqual(512);
    expect(scrubbedKnown).not.toContain(knownKey);
    expect(scrubbedKnown).not.toContain(knownKey.slice(0, 8));

    const patternKey = "sk-live-straddle512key1234567890abcdef";
    const patternInput = `${"q".repeat(504)} ${patternKey} trailing`;
    const scrubbedPattern = scrubUpstreamErrorText(patternInput);
    expect(scrubbedPattern).toBe(REDACTED_UPSTREAM_ERROR_MESSAGE);
    expect(scrubbedPattern).not.toContain("sk-live-");
    expect(scrubbedPattern).not.toContain(patternKey.slice(0, 8));
  });
});
