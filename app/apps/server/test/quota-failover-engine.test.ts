import {
  defaultSettings,
  type ProviderAccount,
  type ProviderCapabilities,
  type ProviderInfo,
  type RateLimitWindow,
  type Settings,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { RunnerCommandError } from "../src/runner/client";
import { QuotaCooldownRegistry } from "../src/services/routing/quota-cooldown";
import { QuotaFailoverCoordinator } from "../src/services/routing/quota-failover";

function makeCaps(overrides: Partial<ProviderCapabilities> = {}): ProviderCapabilities {
  return {
    resume: true,
    steer: false,
    interrupt: true,
    approvals: true,
    userQuestions: false,
    subagents: false,
    rollback: false,
    fork: false,
    images: false,
    planMode: false,
    reasoningEffort: false,
    mcp: true,
    skills: false,
    oneShot: true,
    ...overrides,
  };
}

function makeProvider(id: string, displayName: string): ProviderInfo {
  return {
    id,
    displayName,
    capabilities: makeCaps(),
    models: [{ id: `${id}-default`, label: `${id}-default`, efforts: [], isDefault: true }],
  };
}

function makeAccount(
  id: string,
  providerKind: ProviderAccount["providerKind"],
  label: string,
  priority: number,
): ProviderAccount {
  const ts = "2026-11-27T00:00:00.000Z";
  return {
    id,
    providerKind,
    label,
    authMode: "subscription_cli",
    profileIsolation: "isolated_dir",
    profileDir: `/tmp/synthetic/${id}`,
    vaultSecretRef: null,
    endpointUrl: null,
    enabled: true,
    priority,
    defaultModel: `${providerKind}-m`,
    defaultEffort: null,
    createdAt: ts,
    updatedAt: ts,
    archivedAt: null,
  };
}

function makeFailoverFixture(opts?: {
  readonly bOff?: boolean;
  readonly windows?: RateLimitWindow[];
  readonly chain?: Settings["providers"]["failoverChain"];
  readonly nowMs?: number;
}) {
  let nowMs = opts?.nowMs ?? Date.parse("2026-11-27T01:00:00.000Z");
  const cooldowns = new QuotaCooldownRegistry(() => nowMs);
  const events: Array<{ type: string; payload: unknown }> = [];
  const accounts: ProviderAccount[] = [
    makeAccount("acct_claude_personal", "claude", "Claude 개인", 0),
    makeAccount("acct_claude_work", "claude", "Claude 회사", 1),
    makeAccount("acct_codex_1", "codex", "Codex #1", 2),
    makeAccount("acct_agy_1", "agy", "AGY #1", 3),
  ];
  const base = defaultSettings();
  const settings: Settings = {
    ...base,
    providers: {
      ...base.providers,
      autoSwitchOnLimit: true,
      failoverChain: opts?.chain ?? [
        { provider: "claude", accountId: "acct_claude_personal", model: "claude-m" },
        { provider: "claude", accountId: "acct_claude_work", model: "claude-m" },
        { provider: "codex", accountId: "acct_codex_1", model: "codex-m" },
        { provider: "agy", accountId: "acct_agy_1", model: "agy-m" },
      ],
    },
  };
  const coordinator = new QuotaFailoverCoordinator({
    settings: () => settings,
    accounts: () => accounts,
    loadedProviders: () => [
      makeProvider("claude", "Claude"),
      makeProvider("codex", "Codex"),
      makeProvider("agy", "Antigravity"),
    ],
    rateLimitWindows: () => opts?.windows ?? [],
    cooldowns,
    store: {
      append: (batch) => {
        for (const item of batch) {
          events.push({ type: item.type, payload: item.payload });
        }
        return [];
      },
    },
    env: opts?.bOff ? { AFDESK_B_OFF: "1" } : {},
    now: () => nowMs,
  });
  return {
    coordinator,
    cooldowns,
    events,
    advanceMs: (ms: number) => {
      nowMs += ms;
    },
  };
}

describe("QuotaFailoverCoordinator", () => {
  it("hops across ordered accounts (Claude personal -> Claude work -> Codex #1 -> AGY #1) on usage_limit", async () => {
    const { coordinator, events } = makeFailoverFixture();
    const attempts: string[] = [];

    const out = await coordinator.runWithFailover({
      scope: "bot",
      targetId: "bot:main",
      projectId: null,
      primary: { providerId: "claude", accountId: "acct_claude_personal" },
      allowSwitch: true,
      execute: async (candidate) => {
        attempts.push(candidate.accountId);
        if (candidate.accountId === "acct_claude_personal") {
          throw new RunnerCommandError(
            "usage_limit",
            "Claude personal quota reached",
            "usage_limit",
            "2026-11-27T02:00:00.000Z",
          );
        }
        if (candidate.accountId === "acct_claude_work") {
          throw new RunnerCommandError(
            "usage_limit",
            "Claude work quota reached",
            "usage_limit",
            "2026-11-27T02:30:00.000Z",
          );
        }
        return `ok:${candidate.accountId}`;
      },
    });

    expect(out).toBe("ok:acct_codex_1");
    expect(attempts).toEqual(["acct_claude_personal", "acct_claude_work", "acct_codex_1"]);
    expect(events.map((e) => e.type)).toEqual(["provider.failover", "provider.failover"]);
  });

  it("proactively skips exhausted accounts from rate_limit_windows before execution", async () => {
    const windows: RateLimitWindow[] = [
      {
        provider: "claude",
        accountId: "acct_claude_personal",
        accountLabel: "Claude 개인",
        windowId: "5h",
        label: "5h",
        status: "limited",
        usedPercent: 100,
        usedPercentAt: "2026-11-27T00:55:00.000Z",
        resetsAt: "2026-11-27T03:00:00.000Z",
        observedAt: "2026-11-27T00:55:00.000Z",
        stale: false,
      },
    ];
    const { coordinator, events } = makeFailoverFixture({ windows });
    const attempts: string[] = [];

    const out = await coordinator.runWithFailover({
      scope: "bot",
      targetId: "bot:main",
      projectId: null,
      primary: { providerId: "claude", accountId: "acct_claude_personal" },
      allowSwitch: true,
      execute: async (candidate) => {
        attempts.push(candidate.accountId);
        return candidate.accountId;
      },
    });

    expect(out).toBe("acct_claude_work");
    expect(attempts).toEqual(["acct_claude_work"]);
    expect(events).toHaveLength(1);
    expect((events[0]?.payload as { reason: string } | undefined)?.reason).toBe("proactive_quota");
  });

  it("does not fail over on transient 429/5xx errors or when delta already streamed", async () => {
    const { coordinator, events } = makeFailoverFixture();
    const attemptsTransient: string[] = [];

    await expect(
      coordinator.runWithFailover({
        scope: "bot",
        targetId: "bot:main",
        projectId: null,
        primary: { providerId: "claude", accountId: "acct_claude_personal" },
        allowSwitch: true,
        execute: async (candidate) => {
          attemptsTransient.push(candidate.accountId);
          throw new RunnerCommandError("rate_limit", "429 busy", "transient");
        },
      }),
    ).rejects.toThrow("429 busy");
    expect(attemptsTransient).toEqual(["acct_claude_personal"]);

    let streamed = false;
    const attemptsStreamed: string[] = [];
    await expect(
      coordinator.runWithFailover({
        scope: "bot",
        targetId: "bot:main",
        projectId: null,
        primary: { providerId: "claude", accountId: "acct_claude_personal" },
        allowSwitch: true,
        hasStreamedDelta: () => streamed,
        execute: async (candidate) => {
          attemptsStreamed.push(candidate.accountId);
          streamed = true;
          throw new RunnerCommandError("usage_limit", "limit mid-stream", "usage_limit");
        },
      }),
    ).rejects.toThrow("limit mid-stream");
    expect(attemptsStreamed).toEqual(["acct_claude_personal"]);
    expect(events).toHaveLength(0);
  });

  it("disables all failover when AFDESK_B_OFF=1 (disable-to-fail check)", async () => {
    const { coordinator, events } = makeFailoverFixture({ bOff: true });
    const attempts: string[] = [];

    await expect(
      coordinator.runWithFailover({
        scope: "bot",
        targetId: "bot:main",
        projectId: null,
        primary: { providerId: "claude", accountId: "acct_claude_personal" },
        allowSwitch: true,
        execute: async (candidate) => {
          attempts.push(candidate.accountId);
          throw new RunnerCommandError("usage_limit", "limit reached", "usage_limit");
        },
      }),
    ).rejects.toThrow("limit reached");

    expect(attempts).toEqual(["acct_claude_personal"]);
    expect(events).toHaveLength(0);
    expect(coordinator.pickAfPreStartProvider("claude")).toEqual({
      providerId: "claude",
      switched: false,
    });
  });

  it("emits all_exhausted with earliest resetsAt when every account fails, and limits af pre-start to claude/codex", async () => {
    const windows: RateLimitWindow[] = [
      {
        provider: "claude",
        accountId: "acct_claude_personal",
        windowId: "5h",
        label: "5h",
        status: "limited",
        usedPercent: 100,
        usedPercentAt: "2026-11-27T00:55:00.000Z",
        resetsAt: "2026-11-27T03:00:00.000Z",
        observedAt: "2026-11-27T00:55:00.000Z",
        stale: false,
      },
      {
        provider: "claude",
        accountId: "acct_claude_work",
        windowId: "5h",
        label: "5h",
        status: "limited",
        usedPercent: 100,
        usedPercentAt: "2026-11-27T00:55:00.000Z",
        resetsAt: "2026-11-27T04:00:00.000Z",
        observedAt: "2026-11-27T00:55:00.000Z",
        stale: false,
      },
    ];
    const { coordinator, cooldowns, events } = makeFailoverFixture({ windows });

    expect(coordinator.pickAfPreStartProvider("claude")).toEqual({
      providerId: "codex",
      switched: true,
    });

    cooldowns.markLimited("acct_codex_1", "codex", "2026-11-27T02:10:00.000Z", 1_800_000);
    expect(coordinator.pickAfPreStartProvider("claude")).toEqual({
      providerId: "claude",
      switched: false,
    });

    await expect(
      coordinator.runWithFailover({
        scope: "bot",
        targetId: "bot:main",
        projectId: null,
        primary: { providerId: "agy", accountId: "acct_agy_1" },
        allowSwitch: true,
        execute: async () => {
          throw new RunnerCommandError(
            "usage_limit",
            "agy exhausted",
            "usage_limit",
            "2026-11-27T01:45:00.000Z",
          );
        },
      }),
    ).rejects.toThrow("agy exhausted");

    const exhaustedEvent = events.find(
      (e) => (e.payload as { reason?: string }).reason === "all_exhausted",
    );
    expect(exhaustedEvent).toBeDefined();
    expect((exhaustedEvent?.payload as { resetsAt?: string } | undefined)?.resetsAt).toBe(
      "2026-11-27T01:45:00.000Z",
    );
  });
});
