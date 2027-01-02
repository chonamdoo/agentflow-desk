import {
  EventEnvelope,
  Item,
  PolicySurface,
  SessionSnapshot,
  TranscriptMessage,
  Turn,
} from "@codeden/contracts";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { createHttpClient } from "@/lib/api/http-client";
import { MockWorld } from "@/lib/api/mock/world";
import { parseResilientRefreshModels, parseResilientSnapshot } from "@/lib/snapshot-resilience";
import { applyAgentEvent, transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { useConnectionStore } from "@/stores/connection";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";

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
    const matrixParsed = parseResilientSnapshot({
      ...baseSnap,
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

    useConnectionStore.getState().setAuth("ok");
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
        ],
      },
    };
    const seq10Snap = {
      ...baseSnap,
      seq: 10,
      generatedAt: "2027-01-02T00:00:10.000Z",
      sessions: [],
    };
    const seq12SameErrorSnap = {
      ...seq11Snap,
      seq: 12,
      generatedAt: "2027-01-02T00:00:12.000Z",
    };
    const seq13DifferentErrorSnap = {
      ...seq11Snap,
      seq: 13,
      generatedAt: "2027-01-02T00:00:13.000Z",
      projects: "bad-projects",
    };
    const responses = [
      seq11Snap,
      seq10Snap,
      { id: "claude", models: [], status: "failed", error: "timeout", fetchedAt: null },
      { invalid: "not-an-array" },
      seq12SameErrorSnap,
      seq13DifferentErrorSnap,
    ];
    let idx = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(responses[idx++])),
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

    const badSessions = await httpClient.getSessions(["s-bad"]);
    expect(badSessions).toEqual([]);
    expect(useSnapshotDiagnosticsStore.getState().unreadableByKind.sessions).toBe(2);
    expect(useSnapshotDiagnosticsStore.getState().unreadableCount).toBe(3);

    await httpClient.getSnapshot();
    expect(useSnapshotDiagnosticsStore.getState().snapshotSeq).toBe(12);
    const fp12 = useSnapshotDiagnosticsStore.getState().errorFingerprint;
    expect(fp12).not.toBeNull();
    useSnapshotDiagnosticsStore.getState().dismissBanner();
    expect(useSnapshotDiagnosticsStore.getState().dismissedFingerprint).toBe(fp12);

    useSnapshotDiagnosticsStore.getState().recordSnapshotReport({
      snapshotSeq: 12,
      snapshotGeneratedAt: "2027-01-02T00:00:12.500Z",
      unreadableCount: 2,
      unreadableByKind: useSnapshotDiagnosticsStore.getState().unreadableByKind,
      droppedModelsByProvider: useSnapshotDiagnosticsStore.getState().droppedModelsByProvider,
    });
    expect(useSnapshotDiagnosticsStore.getState().dismissedFingerprint).toBe(fp12);

    await httpClient.getSnapshot();
    expect(useSnapshotDiagnosticsStore.getState().snapshotSeq).toBe(13);
    expect(useSnapshotDiagnosticsStore.getState().dismissedFingerprint).toBeNull();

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
