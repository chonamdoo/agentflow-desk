import type { InboxItem, UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FactoryInboxCard, factoryInboxKind } from "@/components/inbox/factory-inbox";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

const startedAt = "2026-12-23T01:00:00.000Z";
let stop: (() => void) | undefined;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  vi.setSystemTime(Date.parse(startedAt));
});

afterEach(() => {
  stop?.();
  vi.useRealTimers();
});

async function workingTurn() {
  const { client, push } = await liveClient();
  const queryClient = new QueryClient();
  stop = startRealtime(client, queryClient);
  await vi.waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
  renderWithClient(
    <TimelineRowView
      sessionId="s-1"
      row={{
        type: "working",
        key: "working-t-1",
        turn: {
          id: "t-1",
          threadId: "th-1",
          status: "running",
          startedAt,
          completedAt: null,
          error: null,
        },
      }}
    />,
    createMockClient(),
  );
  const heard = (sessionId: string, turnId: string) =>
    act(() =>
      push({
        type: "events",
        events: [
          {
            seq: 0,
            sessionId,
            type: "agent.turn.progress",
            payload: {
              sessionId,
              turnId,
              label: "응답 생성 중…",
              phase: "running",
              heartbeat: true,
              hasOutput: false,
            },
            ts: new Date().toISOString(),
          },
        ],
      } as UiServerMessage),
    );
  const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
  const late = () => screen.getByTestId("working-turn-t-1").hasAttribute("data-late");
  return { push, heard, wait, late };
}

it("does not call a turn late while the server says it is working, and does once that stops", async () => {
  const { heard, wait, late } = await workingTurn();
  for (let i = 0; i < 12; i++) {
    wait(5_000);
    heard("s-1", "t-1");
    expect(late()).toBe(false);
  }
  wait(19_000);
  expect(late()).toBe(false);
  wait(2_000);
  expect(late()).toBe(true);
  heard("s-1", "t-1");
  expect(late()).toBe(false);
});

it("keeps what it heard when the server asks for a resync", async () => {
  const { push, heard, wait, late } = await workingTurn();
  wait(30_000);
  heard("s-1", "t-1");
  act(() => push({ type: "resync", reason: "projection_updated" } as UiServerMessage));
  expect(late()).toBe(false);
  wait(21_000);
  expect(late()).toBe(true);
});

it("counts only the signals of that turn", async () => {
  const { heard, wait, late } = await workingTurn();
  for (let i = 0; i < 5; i++) {
    wait(5_000);
    heard("s-2", "t-1");
    heard("s-1", "t-0");
  }
  expect(late()).toBe(true);
});

it("knows the server's factory notices by their id and kind", () => {
  const kind = (id: string, itemKind: InboxItem["kind"]) =>
    factoryInboxKind({ id, kind: itemKind } as InboxItem);
  expect(kind("factory:p-1:i-1", "conflict")).toBe("escalated");
  expect(kind("factory:p-1:i-1", "spec_approval")).toBe("spec");
  expect(kind("factory:p-1:i-1", "message")).toBeNull();
  expect(kind("factory:p-1:i-1", "pr_review")).toBeNull();
  expect(kind("conflict:p-1", "conflict")).toBeNull();
  expect(kind("inbox:factory-digest:p-1:2026-12-23", "message")).toBe("digest");
});

it.each([
  ["conflict", "Factory · settled"],
  ["spec_approval", "Spec · settled"],
] as const)("shows a settled %s notice as settled, with when and why", async (kind, label) => {
  const item = {
    id: "factory:p-1:i-1",
    kind,
    status: "resolved",
    title: "Held work",
    body: null,
    projectId: null,
    itemId: null,
    pr: null,
    resolvedAt: "2026-12-23T00:58:00.000Z",
    resolution: { by: "factory", note: "Released" },
  } as unknown as InboxItem;
  renderWithClient(<FactoryInboxCard item={item} />, createMockClient());
  expect(await screen.findByText(label)).toBeDefined();
  expect(screen.queryByText(/needs you/)).toBeNull();
  expect(screen.getByText(/^Resolved 2 min ago · Released$/)).toBeDefined();
});
