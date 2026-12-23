import { describe, expect, it } from "vitest";
import {
  EventEnvelope,
  InboxItem,
  InboxItemKind,
  InboxNotify,
  inboxWaitsOnYou,
  ProjectStatus,
  ServerToClientMessage,
  Settings,
  Snapshot,
} from "../src";
import { sampleInboxItem, sampleProject, sampleSession, ts } from "./fixtures";

const future = { ...sampleInboxItem, id: "x2", kind: "future_kind", notify: "future_notify" };

const snapshot = (inbox: unknown[]) => ({
  seq: 1,
  serverVersion: "0.0.0",
  generatedAt: ts,
  settings: Settings.parse({}),
  projects: [sampleProject],
  sessions: [sampleSession],
  inbox,
  automations: [],
  runner: { state: "disabled", runnerId: null, version: null, providers: [], lastError: null },
});

describe("inbox values from a newer server", () => {
  it("reads a snapshot whose inbox has an unknown kind and an unknown notify", () => {
    const parsed = Snapshot.safeParse(snapshot([sampleInboxItem, future]));
    expect(parsed.error?.issues ?? []).toEqual([]);
    expect(parsed.data?.projects.map((p) => p.id)).toEqual([sampleProject.id]);
    expect(parsed.data?.sessions.map((s) => s.id)).toEqual([sampleSession.id]);
    expect(parsed.data?.inbox).toEqual([sampleInboxItem, { ...future, notify: "needs_you" }]);
  });

  it.each([
    ["kind", { ...sampleInboxItem, kind: "future_kind" }],
    ["notify", { ...sampleInboxItem, notify: "future_notify" }],
  ])("reads live messages when only the %s is unknown", (_field, item) => {
    const frame = { type: "inbox", items: [sampleInboxItem, item] };
    expect(ServerToClientMessage.safeParse(frame).success).toBe(true);
    for (const type of ["inbox.created", "inbox.updated"]) {
      const event = { seq: 2, sessionId: null, ts, type, payload: { item } };
      expect(EventEnvelope.safeParse(event).success).toBe(true);
    }
  });

  it("reads a project status that lists an item of an unknown kind", () => {
    const inbox = {
      open: 1,
      items: [{ id: "x2", kind: "future_kind", title: "New", sessionId: null }],
    };
    const status = {
      project: { id: "p1", name: "Shop", kind: "github", mode: "assisted" },
      running: [],
      queued: [],
      scheduled: [],
      inbox,
      recent: [],
      factory: null,
    };
    expect(ProjectStatus.safeParse(status).data?.inbox).toEqual(inbox);
    const broken = { ...status, inbox: { ...inbox, items: [{ ...inbox.items[0], kind: 5 }] } };
    expect(ProjectStatus.safeParse(broken).success).toBe(false);
  });

  it("keeps every known kind and notify as it was", () => {
    for (const kind of InboxItemKind.options) {
      for (const notify of InboxNotify.options) {
        const item = { ...sampleInboxItem, kind, notify };
        expect(InboxItem.parse(item)).toEqual(item);
      }
    }
    const { notify: _notify, ...stored } = sampleInboxItem;
    expect(InboxItem.parse(stored).notify).toBe("needs_you");
  });

  it.each([
    ["kind", 5],
    ["kind", null],
    ["kind", undefined],
    ["notify", 5],
    ["notify", null],
    ["status", "future_status"],
    ["priority", "future_priority"],
    ["title", undefined],
    ["body", 5],
    ["projectId", undefined],
    ["sessionId", 5],
    ["requestId", undefined],
    ["pr", { number: "x" }],
    ["attempts", 0],
    ["createdAt", "soon"],
  ])("still refuses a wrong %s (%s) on known and unknown kinds", (field, value) => {
    for (const item of [sampleInboxItem, future]) {
      expect(InboxItem.safeParse({ ...item, [field]: value }).success).toBe(false);
    }
  });

  it("does not hold an unknown kind as an answer unless it is a high-priority need", () => {
    const base = { ...sampleInboxItem, kind: "future_kind" };
    expect(inboxWaitsOnYou(InboxItem.parse({ ...base, priority: "normal" }))).toBe(false);
    expect(inboxWaitsOnYou(InboxItem.parse({ ...base, priority: "high" }))).toBe(true);
    expect(inboxWaitsOnYou(InboxItem.parse({ ...base, notify: "automation" }))).toBe(false);
  });
});
