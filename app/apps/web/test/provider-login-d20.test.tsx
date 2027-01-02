import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  canTransitionLoginAttemptState,
  DEFAULT_DISABLED_PROVIDER_ACCOUNT_CAPABILITIES,
  hasValidLoginVerificationPair,
  isTerminalLoginAttemptState,
  matchesLoginAuthGeneration,
  PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN,
  PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED,
  PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN,
  PROVIDER_LOGIN_CONTRACT_SCHEMA,
  PROVIDER_LOGIN_DEFAULT_TTL_SECS,
  PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
  PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS,
  type ProviderAccountCapabilities,
  ProviderAccountCapabilities as ProviderAccountCapabilitiesSchema,
  ProviderAccountIsolationStatus,
  ProviderLoginAttemptState,
  ProviderLoginCallbackRelayRequest,
  ProviderLoginCommandRequest,
  ProviderLoginCopyCommandResponse,
  ProviderLoginInteraction,
  ProviderLoginSessionResponse,
  ProviderLoginVerificationState,
  parseSafeLoginExternalUrl,
  supportsProviderConcurrentMultiAccount,
  supportsProviderIndividualLogout,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { formatProviderAccountMutationError } from "@/components/settings/provider-accounts";
import { formatIsolatedLoginCommand } from "@/components/settings/provider-login-dialog";
import { ApiRequestError } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { createHttpProviderAccountsApi } from "@/lib/api/provider-accounts-api";

const FIXTURE_DIR = resolve(import.meta.dirname, "../../../../design/fixtures/provider-login/v1");
const AUTHORIZE_URL =
  "https://login.example.com/oauth/authorize?state=s1&redirect_uri=http%3A%2F%2F127.0.0.1%3A5123%2Fcb";
const CALLBACK_URL = "http://127.0.0.1:5123/cb?code=one-time-secret&state=s1";

function loadFixture(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(resolve(FIXTURE_DIR, name), "utf8")) as Record<string, unknown>;
}

function remoteSession(
  id: string,
  over: Partial<ProviderLoginSessionResponse> = {},
): ProviderLoginSessionResponse {
  return {
    attemptId: "att-remote",
    accountId: id,
    state: "awaiting_user",
    interaction: "host_browser",
    expiresAt: "2026-12-28T10:05:00Z",
    verificationState: "needs_login",
    authGeneration: 1,
    ...over,
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("D20 S0/W1 shared provider-login v1 fixtures", () => {
  it("01-legacy-copy-command roundtrips and formats shellCommand/envRemove", () => {
    const doc = loadFixture("01-legacy-copy-command.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    const cases = doc.cases as Array<{
      name: string;
      request: unknown;
      response: unknown;
    }>;
    expect(cases.length).toBeGreaterThanOrEqual(2);
    for (const item of cases) {
      expect(ProviderLoginCommandRequest.parse(item.request)).toEqual(item.request);
      const parsed = ProviderLoginCopyCommandResponse.parse(item.response);
      expect(parsed).toEqual(item.response);
    }
    const rebindResp = ProviderLoginCopyCommandResponse.parse(cases[1]?.response);
    expect(formatIsolatedLoginCommand(rebindResp)).toBe(rebindResp.shellCommand);
  });

  it("02-login-session-requests accepts valid actions and rejects invalid payloads", () => {
    const doc = loadFixture("02-login-session-requests.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    for (const entry of doc.valid as Array<{ request: unknown }>) {
      expect(ProviderLoginCommandRequest.parse(entry.request)).toEqual(entry.request);
    }
    for (const entry of doc.invalid as Array<{ name: string; request: unknown }>) {
      expect(
        ProviderLoginCommandRequest.safeParse(entry.request).success,
        `expected rejection for ${entry.name}`,
      ).toBe(false);
    }
  });

  it("03-login-session-states enforces state machine, verification pair, and authGeneration fencing", () => {
    const doc = loadFixture("03-login-session-states.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    expect(doc.defaultTtlSecs).toBe(PROVIDER_LOGIN_DEFAULT_TTL_SECS);
    const poll = doc.pollIntervalMs as { min: number; max: number };
    expect(poll.min).toBe(PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS);
    expect(poll.max).toBe(PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS);

    for (const entry of doc.states as Array<{ response: unknown }>) {
      const resp = ProviderLoginSessionResponse.parse(entry.response);
      expect(hasValidLoginVerificationPair(resp)).toBe(true);
    }
    const transitions = doc.transitions as {
      allowed: Array<{ from: string; to: string }>;
      rejected: Array<{ from: string; to: string }>;
    };
    for (const edge of transitions.allowed) {
      expect(
        canTransitionLoginAttemptState(
          ProviderLoginAttemptState.parse(edge.from),
          ProviderLoginAttemptState.parse(edge.to),
        ),
      ).toBe(true);
    }
    for (const edge of transitions.rejected) {
      expect(
        canTransitionLoginAttemptState(
          ProviderLoginAttemptState.parse(edge.from),
          ProviderLoginAttemptState.parse(edge.to),
        ),
      ).toBe(false);
    }

    expect(
      hasValidLoginVerificationPair({ state: "succeeded", verificationState: "unverified" }),
    ).toBe(false);

    const fencing = doc.authGenerationFencing as {
      currentGeneration: number;
      attemptResponse: unknown;
    };
    const staleResp = ProviderLoginSessionResponse.parse(fencing.attemptResponse);
    expect(matchesLoginAuthGeneration(staleResp, fencing.currentGeneration)).toBe(false);
    expect(matchesLoginAuthGeneration(staleResp, staleResp.authGeneration ?? -1)).toBe(true);
    expect(matchesLoginAuthGeneration({ authGeneration: undefined }, 1)).toBe(false);
  });

  it("04-access-control-errors confirms zero mirroring and formats mandatory 409/403 codes", () => {
    const doc = loadFixture("04-access-control-errors.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    const callers = doc.callerMatrix as Array<{ caller: string; mirrorAuthUrlOrCode: boolean }>;
    expect(callers.length).toBe(5);
    for (const row of callers) {
      expect(row.mirrorAuthUrlOrCode).toBe(false);
    }

    for (const code of [
      PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN,
      PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN,
      PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED,
    ]) {
      const msg = formatProviderAccountMutationError(
        new ApiRequestError(409, code, "blocked"),
        "fallback",
      );
      expect(msg).not.toBe("fallback blocked");
      expect(msg.length).toBeGreaterThan(5);
    }
  });

  it("05-capabilities-n-account unlocks N accounts strictly from descriptor and maps unknowns", () => {
    const doc = loadFixture("05-capabilities-n-account.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    expect(supportsProviderMultiAccount(DEFAULT_DISABLED_PROVIDER_ACCOUNT_CAPABILITIES)).toBe(
      false,
    );

    for (const profile of doc.profiles as Array<{
      name: string;
      capabilities: ProviderAccountCapabilities;
      expectedMultiAccountUnlocked: boolean;
      sampleAccounts: Array<{ isolationStatus: string; verificationState: string }>;
    }>) {
      const caps = ProviderAccountCapabilitiesSchema.parse(profile.capabilities);
      expect(supportsProviderMultiAccount(caps), profile.name).toBe(
        profile.expectedMultiAccountUnlocked,
      );
      expect(supportsProviderConcurrentMultiAccount(caps)).toBe(
        profile.expectedMultiAccountUnlocked && caps.concurrentMultiAccount,
      );
      expect(supportsProviderIndividualLogout(caps)).toBe(
        caps.isolatedMultiProfile && caps.individualLogout,
      );
      if (profile.expectedMultiAccountUnlocked) {
        expect(profile.sampleAccounts.length).toBeGreaterThanOrEqual(3);
      }
      for (const acc of profile.sampleAccounts) {
        expect(ProviderAccountIsolationStatus.parse(acc.isolationStatus)).not.toBe("unknown");
        expect(ProviderLoginVerificationState.parse(acc.verificationState)).not.toBe("unknown");
      }
    }

    const unknownState = ProviderLoginAttemptState.parse("future_state");
    expect(unknownState).toBe("unknown");
    expect(isTerminalLoginAttemptState(unknownState)).toBe(false);
    expect(ProviderLoginInteraction.parse("future_interaction")).toBe("unknown");
    expect(ProviderLoginVerificationState.parse("future_verification")).toBe("unknown");
    expect(ProviderAccountIsolationStatus.parse("future_isolation")).toBe("unknown");
  });
});

describe("remote owner login contracts", () => {
  it("keeps only https login links and drops unsafe ones without failing the session", () => {
    const parse = (url: string) =>
      ProviderLoginSessionResponse.parse(remoteSession("a", { authorizationUrl: url }))
        .authorizationUrl;
    expect(parse(AUTHORIZE_URL)).toBe(AUTHORIZE_URL);
    for (const bad of [
      "http://login.example.com/oauth",
      "javascript:alert(1)",
      "https://login.example.com@evil.example/oauth",
      "https://@login.example.com/oauth",
      "https:login.example.com@evil.example",
      "https:/login.example.com/oauth",
      "https:\\\\login.example.com",
      "https://login.example.com\\@evil.example",
      "https:///login.example.com",
      "https://",
      "https://login.example.com/a b",
      "https://login.example.com/a\nb",
      "\thttps://login.example.com",
      `https://login.example.com/${"a".repeat(4_096)}`,
      "not a url",
    ]) {
      expect(parse(bad), bad).toBeUndefined();
      expect(parseSafeLoginExternalUrl(bad), bad).toBeUndefined();
    }
    expect(parseSafeLoginExternalUrl(undefined)).toBeUndefined();
  });

  it("accepts exactly one callback input", () => {
    const ok = (value: unknown) => ProviderLoginCallbackRelayRequest.safeParse(value).success;
    expect(ok({ callbackUrl: CALLBACK_URL })).toBe(true);
    expect(ok({ code: "c", state: "s" })).toBe(true);
    expect(ok({ query: "code=c" })).toBe(true);
    for (const bad of [
      {},
      { callbackUrl: " " },
      { state: "s" },
      { callbackUrl: CALLBACK_URL, code: "c" },
      { query: "code=c", state: "s" },
    ]) {
      expect(ok(bad), JSON.stringify(bad)).toBe(false);
    }
  });

  it("posts the callback to the encoded attempt path", async () => {
    const fetchSpy = vi.fn(async (_url: string, _init: RequestInit) =>
      Response.json({ ok: true, attemptId: "a:1", outcome: "relayed", forwardedStatus: 200 }),
    );
    vi.stubGlobal("fetch", fetchSpy);
    const api = createHttpProviderAccountsApi(createFetcher("http://nara.test"));
    const result = await api.relayLoginCallback("a:1", { callbackUrl: CALLBACK_URL });
    expect(result.outcome).toBe("relayed");
    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(url).toBe("http://nara.test/api/provider-accounts/login-sessions/a%3A1/callback");
    expect(JSON.parse(String(init?.body))).toEqual({ callbackUrl: CALLBACK_URL });
  });
});
