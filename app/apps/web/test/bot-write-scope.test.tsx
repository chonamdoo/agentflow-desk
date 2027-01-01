import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type BotEffectiveWriteScopeView,
  describeWriteScope,
  readEffectiveWriteScope,
  WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH,
  WRITE_SCOPE_NOTICE_REPO_TREE,
  WRITE_SCOPE_NOTICE_UNAVAILABLE,
  WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE,
  WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED,
  WRITE_SCOPE_NOTICE_UNRECOGNIZED,
  WRITE_SCOPE_NOTICE_UNVERIFIED,
  WRITE_SCOPE_NOTICE_WRITE_MISMATCH,
} from "@/components/bots/bot-write-scope";
import { BotsPage } from "@/routes/bots";
import { renderWithClient } from "./utils";

const HEX = "a".repeat(64);

const readOnlyScope = { direct: { mode: "read_only", reason: "as_configured" } };
const workspaceWriteScope = { direct: { mode: "workspace_write" } };
const unavailableScope = {
  direct: { mode: "unavailable", reason: "as_configured", blockedBy: "providers.agy_read_only" },
};

function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

function botRow(extra: Record<string, unknown>) {
  return {
    botId: "bot-1",
    slug: "bot-1",
    displayName: "Scope Bot",
    kind: "specialist",
    role: "engineer",
    soulSha256: HEX,
    autonomyLevel: 1,
    writeMode: "read_only",
    execTier: 1,
    policyEpoch: 1,
    state: "active",
    ...extra,
  };
}

type PatchHandler = () => Promise<Response> | Response;

function mockServer(row: Record<string, unknown>, onPatch?: PatchHandler) {
  const server = { row };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
    const method = init?.method ?? "GET";
    if (path === "/api/bots/status") {
      return jsonResponse({
        estop: false,
        estopEpoch: 1,
        runDriverRunning: true,
        classBEnabled: true,
      });
    }
    if (path === "/api/bots") return jsonResponse({ bots: [server.row] });
    if (path === "/api/bots/bot-1" && method === "PATCH") {
      return onPatch ? onPatch() : jsonResponse({});
    }
    if (path === "/api/bots/bot-1") {
      return jsonResponse({
        bot: server.row,
        routines: [],
        guards: [],
        capabilities: [],
        memoryNotes: [],
        deliverables: [],
        vaultCredentialRefs: [],
        usageSummary: { tokens24h: 0, costUsd24h: 0 },
      });
    }
    return jsonResponse({});
  });
  return server;
}

async function openPermissions() {
  renderWithClient(<BotsPage routeBotId="bot-1" />);
  await screen.findByRole("heading", { name: "Scope Bot" });
  fireEvent.keyDown(await screen.findByTestId("ambient-actions"), { key: "Enter" });
  fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
  fireEvent.click(await screen.findByRole("tab", { name: "확인 기준" }));
  await screen.findByTestId("bot-write-mode-selector");
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("readEffectiveWriteScope", () => {
  it.each([
    ["an unknown mode", { direct: { mode: "teleport" } }],
    ["a read-only scope without a reason", { direct: { mode: "read_only" } }],
    ["an unknown reason", { direct: { mode: "read_only", reason: "new_reason" } }],
    [
      "an unavailable scope without blockedBy",
      { direct: { mode: "unavailable", reason: "repo_tree" } },
    ],
    [
      "an unavailable scope with a non-string blockedBy",
      { direct: { mode: "unavailable", reason: "repo_tree", blockedBy: 3 } },
    ],
    [
      "an unavailable scope with an empty blockedBy",
      { direct: { mode: "unavailable", reason: "repo_tree", blockedBy: "" } },
    ],
    ["a null direct", { direct: null }],
    ["an array direct", { direct: [] }],
    ["an empty object", {}],
    ["null", null],
    ["a string", "read_only"],
    ["a number", 3],
    ["an array", [{ direct: { mode: "workspace_write" } }]],
  ])("reads %s as unrecognized", (_label, value) => {
    expect(readEffectiveWriteScope(value, "read_only")?.kind).toBe("unrecognized");
  });
});

describe("describeWriteScope", () => {
  const known = (
    scope: unknown,
    configured: "read_only" | "workspace_write",
  ): BotEffectiveWriteScopeView | undefined => readEffectiveWriteScope(scope, configured);

  it.each([
    ["read-only as configured", readOnlyScope, "read_only", "읽기 전용", null],
    [
      "workspace write as configured",
      workspaceWriteScope,
      "workspace_write",
      "작업 폴더 수정",
      null,
    ],
    [
      "read-only while configured for writing",
      readOnlyScope,
      "workspace_write",
      "읽기 전용",
      WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH,
    ],
    [
      "writing while configured read-only",
      workspaceWriteScope,
      "read_only",
      "작업 폴더 수정",
      WRITE_SCOPE_NOTICE_WRITE_MISMATCH,
    ],
    [
      "repo-tree demotion",
      { direct: { mode: "read_only", reason: "repo_tree" } },
      "workspace_write",
      "읽기 전용",
      WRITE_SCOPE_NOTICE_REPO_TREE,
    ],
    [
      "unverified workspace",
      { direct: { mode: "read_only", reason: "workspace_unverified" } },
      "workspace_write",
      "읽기 전용",
      WRITE_SCOPE_NOTICE_UNVERIFIED,
    ],
    [
      "unavailable",
      unavailableScope,
      "read_only",
      "사용할 수 없음",
      WRITE_SCOPE_NOTICE_UNAVAILABLE,
    ],
    [
      "unavailable with an unverified workspace",
      {
        direct: {
          mode: "unavailable",
          reason: "workspace_unverified",
          blockedBy: "providers.agy_read_only",
        },
      },
      "workspace_write",
      "사용할 수 없음",
      WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED,
    ],
    [
      "unavailable in a repository",
      {
        direct: { mode: "unavailable", reason: "repo_tree", blockedBy: "providers.agy_read_only" },
      },
      "workspace_write",
      "사용할 수 없음",
      WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE,
    ],
    [
      "unrecognized",
      { direct: { mode: "teleport" } },
      "workspace_write",
      "읽기 전용",
      WRITE_SCOPE_NOTICE_UNRECOGNIZED,
    ],
  ])("%s", (_label, scope, configured, label, notice) => {
    expect(describeWriteScope(known(scope, configured as "read_only" | "workspace_write"))).toEqual(
      {
        label,
        notice,
      },
    );
  });
});

describe("permissions tab", () => {
  it("ignores a stale update response", async () => {
    const releases: Array<(res: Response) => void> = [];
    const server = mockServer(
      botRow({ writeMode: "workspace_write", effectiveWriteScope: workspaceWriteScope }),
      () =>
        new Promise<Response>((resolve) => {
          releases.push(resolve);
        }),
    );
    await openPermissions();
    await screen.findByTestId("bot-write-scope-effective");
    fireEvent.click(screen.getByTestId("bot-write-mode-read_only"));
    await waitFor(() => expect(releases.length).toBe(1));
    fireEvent.click(screen.getByTestId("bot-write-mode-workspace_write"));
    await waitFor(() => expect(releases.length).toBe(2));
    server.row = botRow({
      writeMode: "workspace_write",
      effectiveWriteScope: workspaceWriteScope,
    });
    await act(async () => {
      releases[1]?.(
        jsonResponse({
          bot: botRow({ writeMode: "workspace_write", effectiveWriteScope: workspaceWriteScope }),
        }),
      );
    });
    await act(async () => {
      releases[0]?.(
        jsonResponse({
          bot: botRow({ writeMode: "read_only", effectiveWriteScope: unavailableScope }),
        }),
      );
    });
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
    expect(screen.getByTestId("bot-write-mode-workspace_write").getAttribute("aria-pressed")).toBe(
      "true",
    );
  });
});
