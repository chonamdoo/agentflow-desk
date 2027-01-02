import {
  EventEnvelope,
  Item,
  PolicySurface,
  SessionSnapshot,
  TranscriptMessage,
  Turn,
} from "@codeden/contracts";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { evaluateAfStartProviderBlock } from "@/components/af/af-provider-policy";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { SnapshotDegradedBanner } from "@/components/shell/snapshot-degraded-banner";
import { createHttpClient } from "@/lib/api/http-client";
import { MockWorld } from "@/lib/api/mock/world";
import { parseResilientRefreshModels, parseResilientSnapshot } from "@/lib/snapshot-resilience";
import { applyAgentEvent, transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { useConnectionStore } from "@/stores/connection";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";
import { renderWithClient } from "./utils";

const unknownItem = {
  id: "cc_1",
  kind: "completion_check",
  state: "reported",
  status: null,
};

const DENY_DECISION = {
  allowed: false,
  code: "provider_disabled",
  reason: "Provider disabled by policy",
  effectiveAutonomy: null,
};

const ALLOW_DECISION = {
  allowed: true,
  code: null,
  reason: null,
  effectiveAutonomy: "auto" as const,
};

function fullMatrixRow(decision: typeof DENY_DECISION | typeof ALLOW_DECISION) {
  return Object.fromEntries(PolicySurface.options.map((surface) => [surface, decision]));
}

function wireSnapshot() {
  const world = new MockWorld();
  const snapshot = world.sessionSnapshot("s-checkout");
  const last = snapshot.items.at(-1);
  if (!last) throw new Error("fixture has no items");
  return {
    ...snapshot,
    turns: snapshot.turns.map((turn) =>
      turn.id === last.turnId ? { ...turn, kind: "completion_check" } : turn,
    ),
    items: [...snapshot.items, { ...last, position: last.position + 1, item: unknownItem }],
  };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useSnapshotDiagnosticsStore.getState().reset();
});

describe("an item or turn kind this app does not know", () => {
  it("still opens the conversation from a snapshot, keeping every other item", async () => {
    const wire = wireSnapshot();
    const parsed = SessionSnapshot.parse(wire);
    expect(parsed.items).toHaveLength(wire.items.length);
    expect(parsed.items.slice(0, -1).map((entry) => entry.item.id)).toEqual(
      wire.items.slice(0, -1).map((entry) => entry.item.id),
    );
    expect(parsed.items.at(-1)?.item).toMatchObject({
      id: "cc_1",
      kind: "notice",
      data: { kind: "completion_check" },
    });
    expect(parsed.turns.some((turn) => turn.kind === "unknown")).toBe(true);

    const world = new MockWorld();
    const baseSnap = structuredClone(world.snapshot) as unknown as Record<string, unknown>;
    const matrixRunnerProviders = [
      {
        id: "claude",
        displayName: "Claude",
        capabilities: { readOnly: true },
        models: [],
      },
      {
        id: "codex",
        displayName: "Codex",
        capabilities: { readOnly: true },
        models: [],
      },
      {
        id: "agy",
        displayName: "Antigravity",
        capabilities: { readOnly: false },
        models: [],
      },
      {
        id: "grok",
        displayName: "Grok",
        capabilities: { readOnly: true },
        models: [],
      },
    ];
    const matrixParsed = parseResilientSnapshot({
      ...baseSnap,
      runner: {
        ...world.snapshot.runner,
        providers: matrixRunnerProviders,
      },
      executionMatrix: {
        claude: fullMatrixRow(DENY_DECISION),
        codex: "bad",
        agy: {},
        grok: {
          ...fullMatrixRow(ALLOW_DECISION),
          futureSurface: { allowed: true, code: null, reason: null, effectiveAutonomy: "full" },
        },
        "../invalid": fullMatrixRow(ALLOW_DECISION),
      },
    });
    expect(matrixParsed.snapshot.executionMatrix?.claude?.workflow).toEqual(DENY_DECISION);
    expect(matrixParsed.snapshot.executionMatrix?.claude?.session).toEqual(DENY_DECISION);
    for (const surface of PolicySurface.options) {
      expect(matrixParsed.snapshot.executionMatrix?.codex?.[surface]).toMatchObject({
        allowed: false,
        code: "unreadable_policy",
        effectiveAutonomy: null,
      });
      expect(matrixParsed.snapshot.executionMatrix?.agy?.[surface]).toMatchObject({
        allowed: false,
        code: "unreadable_policy",
        effectiveAutonomy: null,
      });
      expect(matrixParsed.snapshot.executionMatrix?.grok?.[surface]).toEqual(ALLOW_DECISION);
    }
    expect(Object.hasOwn(matrixParsed.snapshot.executionMatrix?.grok ?? {}, "futureSurface")).toBe(
      false,
    );
    expect(matrixParsed.report.unreadableByKind.other).toBe(8);
    expect(matrixParsed.report.unreadableCount).toBe(8);

    const missingProviderRow = parseResilientSnapshot({
      ...baseSnap,
      providers: [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { afCodingDelegation: true },
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: { afCodingDelegation: true },
        },
      ],
      runner: {
        ...world.snapshot.runner,
        providers: matrixRunnerProviders.slice(0, 2),
      },
      executionMatrix: {
        claude: fullMatrixRow(ALLOW_DECISION),
      },
    });
    expect(missingProviderRow.report.unreadableByKind.other).toBe(1);
    expect(missingProviderRow.report.unreadableCount).toBe(1);
    for (const surface of PolicySurface.options) {
      expect(missingProviderRow.snapshot.executionMatrix?.codex?.[surface]).toMatchObject({
        allowed: false,
        code: "unreadable_policy",
        effectiveAutonomy: null,
      });
    }
    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        runnerProviders: missingProviderRow.snapshot.runner.providers,
        executionMatrix: missingProviderRow.snapshot.executionMatrix,
        providerDescriptors: missingProviderRow.snapshot.providers,
      }),
    ).toMatchObject({
      code: "unreadable_policy",
      provider: "codex",
    });

    const nonObjectMatrix = parseResilientSnapshot({
      ...baseSnap,
      executionMatrix: "corrupted",
    });
    expect(nonObjectMatrix.snapshot.executionMatrix).toBeDefined();
    expect(nonObjectMatrix.report.unreadableByKind.other).toBeGreaterThanOrEqual(1);
    for (const provider of world.snapshot.runner.providers) {
      for (const surface of PolicySurface.options) {
        expect(nonObjectMatrix.snapshot.executionMatrix?.[provider.id]?.[surface]).toMatchObject({
          allowed: false,
          code: "unreadable_policy",
          effectiveAutonomy: null,
        });
      }
    }

    const nonArrayLists = parseResilientSnapshot({
      ...baseSnap,
      sessions: null,
      projects: {},
      inbox: "invalid",
      automations: undefined,
      runner: {
        ...world.snapshot.runner,
        providers: null,
      },
    });
    expect(nonArrayLists.report.unreadableByKind.sessions).toBe(1);
    expect(nonArrayLists.report.unreadableByKind.projects).toBe(1);
    expect(nonArrayLists.report.unreadableByKind.inbox).toBe(1);
    expect(nonArrayLists.report.unreadableByKind.automations).toBe(1);
    expect(nonArrayLists.report.unreadableByKind.providers).toBe(1);
    expect(nonArrayLists.report.unreadableCount).toBe(5);

    const malformedModels = parseResilientSnapshot({
      ...baseSnap,
      runner: {
        ...world.snapshot.runner,
        providers: [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { readOnly: true },
            models: [
              { id: "broken-default", isDefault: true },
              { id: "good-fallback", label: "Good Fallback", efforts: [] },
            ],
            droppedModels: { count: 9, reasons: ["speculative-server-field"] },
          },
          {
            id: "codex",
            displayName: "Codex",
            capabilities: { readOnly: true },
            models: "not-an-array",
          },
        ],
      },
    });
    expect(malformedModels.report.unreadableByKind.models).toBe(2);
    expect(malformedModels.report.droppedModelsByProvider.claude).toMatchObject({
      count: 1,
      defaultModelDropped: true,
      droppedDefaultId: "broken-default",
      allDropped: false,
    });
    expect(malformedModels.report.droppedModelsByProvider.codex).toMatchObject({
      count: 1,
      allDropped: true,
    });
    expect(
      parseResilientRefreshModels({
        id: "claude",
        models: "invalid",
        status: "live",
        error: null,
        fetchedAt: null,
      }).unreadableModels,
    ).toBe(1);

    useSnapshotDiagnosticsStore.getState().recordSnapshotReport(malformedModels.report);
    const bannerView = render(<SnapshotDegradedBanner />);
    const degradedBanner = bannerView.getByTestId("snapshot-unreadable-banner");
    expect(degradedBanner.textContent).toContain("2");
    fireEvent.click(bannerView.getByTestId("snapshot-unreadable-dismiss"));
    expect(bannerView.queryByTestId("snapshot-unreadable-banner")).toBeNull();
    useSnapshotDiagnosticsStore.getState().recordSnapshotReport({
      snapshotSeq: malformedModels.report.snapshotSeq + 1,
      snapshotGeneratedAt: "2027-01-02T00:00:20.000Z",
      runnerProviderIds: malformedModels.report.runnerProviderIds,
      unreadableCount: 0,
      unreadableByKind: {
        sessions: 0,
        projects: 0,
        inbox: 0,
        automations: 0,
        scheduled: 0,
        providers: 0,
        models: 0,
        other: 0,
      },
      droppedModelsByProvider: {},
    });
    useSnapshotDiagnosticsStore.getState().recordSnapshotReport({
      ...malformedModels.report,
      snapshotSeq: malformedModels.report.snapshotSeq + 2,
      snapshotGeneratedAt: "2027-01-02T00:00:21.000Z",
    });
    bannerView.rerender(<SnapshotDegradedBanner />);
    expect(bannerView.queryByTestId("snapshot-unreadable-banner")).toBeNull();

    const pickerRender = renderWithClient(
      <ModelPicker
        open={true}
        providers={malformedModels.snapshot.runner.providers}
        value={{ provider: "claude", model: null, effort: null }}
        onChange={() => {}}
      />,
      undefined,
      { withRouter: true },
    );
    const droppedNotice = await screen.findByTestId("model-picker-dropped-models-notice");
    expect(droppedNotice.getAttribute("data-dropped-count")).toBe("1");
    expect(droppedNotice.getAttribute("data-all-dropped")).toBe("false");
    const defaultChangedNotice = await screen.findByTestId("model-picker-default-changed-notice");
    expect(defaultChangedNotice.textContent).toContain("broken-default");
    expect(defaultChangedNotice.textContent).toContain("Good Fallback");
    pickerRender.unmount();

    const allBlockedPicker = renderWithClient(
      <ModelPicker
        open={true}
        providers={malformedModels.snapshot.runner.providers}
        value={null}
        onChange={() => {}}
        providerDisabledReason={(candidate) => `${candidate.displayName}: unsupported`}
      />,
      undefined,
      { withRouter: true },
    );
    const blockedBanner = await screen.findByTestId("model-picker-blocked");
    expect(blockedBanner.tagName).toBe("DIV");
    expect(blockedBanner.getAttribute("role")).toBe("note");
    const firstTab = document.querySelector('[data-picker-tab="claude"]');
    const secondTab = document.querySelector('[data-picker-tab="codex"]');
    expect(firstTab?.getAttribute("aria-disabled")).toBe("true");
    expect(firstTab?.getAttribute("tabindex")).toBe("0");
    expect(secondTab?.getAttribute("aria-disabled")).toBe("true");
    expect(secondTab?.getAttribute("tabindex")).toBe("-1");
    allBlockedPicker.unmount();
    bannerView.unmount();
    useSnapshotDiagnosticsStore.getState().reset();

    useConnectionStore.getState().setAuth("ok");
    const validSessionB = structuredClone(world.snapshot.sessions[0]);
    if (!validSessionB) throw new Error("fixture has no sessions");
    validSessionB.id = "s-b";
    const validSessionA = structuredClone(validSessionB);
    validSessionA.id = "s-a";
    const seq11Snap = {
      ...baseSnap,
      seq: 11,
      generatedAt: "2027-01-02T00:00:11.000Z",
      sessions: [{ id: 123, broken: true }],
      runner: {
        ...world.snapshot.runner,
        providers: [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { readOnly: true },
            models: [{ id: "broken-model" }],
          },
          {
            id: "codex",
            displayName: "Codex",
            capabilities: { readOnly: true },
            models: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: [] }],
          },
        ],
      },
    };
    const seq10Snap = {
      ...baseSnap,
      seq: 10,
      generatedAt: "2027-01-02T00:00:10.000Z",
      sessions: [],
    };
    const seq12ProviderGoneSnap = {
      ...baseSnap,
      seq: 12,
      generatedAt: "2027-01-02T00:00:12.000Z",
      sessions: [],
      runner: {
        ...world.snapshot.runner,
        providers: [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { readOnly: true },
            models: [{ id: "claude-ok", label: "Claude OK", efforts: [] }],
          },
        ],
      },
    };
    let resolveStaleRefresh!: (value: Response) => void;
    const staleRefreshPromise = new Promise<Response>((resolve) => {
      resolveStaleRefresh = resolve;
    });
    const fetchQueue: Array<Response | Promise<Response>> = [
      Response.json(seq11Snap),
      Response.json(seq10Snap),
      Response.json({
        id: "claude",
        models: [],
        status: "failed",
        error: "timeout",
        fetchedAt: null,
      }),
      staleRefreshPromise,
      Response.json(seq12ProviderGoneSnap),
      Response.json([validSessionB, { id: "s-a", broken: true }]),
      Response.json([{ id: "s-a", broken: true }]),
      Response.json([validSessionA]),
    ];
    let idx = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        const next = fetchQueue[idx++];
        if (!next) throw new Error(`unexpected fetch #${idx}`);
        return next;
      }),
    );
    const httpClient = createHttpClient("http://desk");
    await httpClient.getSnapshot();
    expect(useSnapshotDiagnosticsStore.getState().snapshotSeq).toBe(11);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(2);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.models).toBe(1);

    await httpClient.getSnapshot();
    expect(useSnapshotDiagnosticsStore.getState().snapshotSeq).toBe(11);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(2);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.models).toBe(1);

    await httpClient.refreshModels("claude");
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(2);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.models).toBe(1);

    const pendingStaleRefresh = httpClient.refreshModels("codex");
    await httpClient.getSnapshot();
    expect(useSnapshotDiagnosticsStore.getState().snapshotSeq).toBe(12);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(0);

    resolveStaleRefresh(
      Response.json({
        id: "codex",
        models: [{ id: "stale-broken-model" }],
        status: "live",
        error: null,
        fetchedAt: "2027-01-02T00:00:11.500Z",
      }),
    );
    await pendingStaleRefresh;
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(0);
    expect(useSnapshotDiagnosticsStore.getState().droppedModelsByProvider.codex).toBeUndefined();

    const batchWithBrokenA = await httpClient.getSessions(["s-a", "s-b"]);
    expect(batchWithBrokenA.map((s) => s.id)).toEqual(["s-b"]);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.sessions).toBe(1);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(1);

    const retryBrokenA = await httpClient.getSessions(["s-a"]);
    expect(retryBrokenA).toEqual([]);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.sessions).toBe(1);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(1);

    const recoveredA = await httpClient.getSessions(["s-a"]);
    expect(recoveredA.map((s) => s.id)).toEqual(["s-a"]);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.sessions).toBe(0);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(0);

    const { container } = render(
      <UnsupportedCapabilityReason
        variant="list"
        testId="unsupported-list-check"
        reasons={["Reason one", "Reason two"]}
      />,
    );
    const noteContainer = container.querySelector('[data-testid="unsupported-list-check"]');
    expect(noteContainer?.tagName).toBe("DIV");
    expect(noteContainer?.getAttribute("role")).toBe("note");
    const listEl = noteContainer?.querySelector("ul");
    expect(listEl).not.toBeNull();
    expect(listEl?.getAttribute("role")).toBeNull();
  });

  it("applies the live events and the watched transcript", () => {
    const wire = wireSnapshot();
    const entry = wire.items.at(-1);
    if (!entry) throw new Error("fixture has no items");
    const envelope = EventEnvelope.parse({
      seq: 1,
      sessionId: entry.sessionId,
      ts: entry.createdAt,
      type: "agent.item.completed",
      payload: {
        type: "item.completed",
        threadId: entry.threadId,
        turnId: entry.turnId,
        item: unknownItem,
      },
    });
    if (envelope.type !== "agent.item.completed") throw new Error(envelope.type);
    const before = transcriptFromSnapshot(SessionSnapshot.parse({ ...wire, items: [] }));
    const after = applyAgentEvent(before, envelope.payload, {
      seq: before.seq + 1,
      ts: entry.createdAt,
    });
    expect(after.items.cc_1?.item.kind).toBe("notice");
    expect(
      TranscriptMessage.safeParse({
        type: "transcript",
        sessionId: entry.sessionId,
        seq: 1,
        threads: wire.threads,
        turns: wire.turns,
        items: wire.items,
      }).success,
    ).toBe(true);
  });

  it("still rejects bad data of a known kind", () => {
    expect(
      Item.safeParse({ id: "a", kind: "assistant_message", status: "completed" }).success,
    ).toBe(false);
    expect(Item.safeParse({ id: "a", kind: "tool_call", status: "completed" }).success).toBe(false);
    expect(Item.safeParse({ kind: "completion_check" }).success).toBe(false);
    expect(Item.safeParse({ id: "a", status: "completed" }).success).toBe(false);
    expect(
      Turn.safeParse({ id: "u", sessionId: "s", threadId: "t", status: "running", kind: 3 })
        .success,
    ).toBe(false);
  });
});
