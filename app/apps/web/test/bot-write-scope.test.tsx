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
import {
  type BotApiSummaryRow,
  type BotDetailPayload,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
} from "@/components/bots/bots-api";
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
  renderWithClient(<BotsPage />);
  fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
  fireEvent.click(await screen.findByRole("tab", { name: "확인 기준" }));
  await screen.findByTestId("bot-write-mode-selector");
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("readEffectiveWriteScope", () => {
  it("reads an absent field as none", () => {
    expect(readEffectiveWriteScope(undefined, "read_only")).toBeUndefined();
  });

  it.each([
    ["read-only", readOnlyScope],
    ["workspace write", workspaceWriteScope],
    ["unavailable", unavailableScope],
    ["repo-tree read-only", { direct: { mode: "read_only", reason: "repo_tree" } }],
  ])("reads a well-formed %s scope as known", (_label, value) => {
    expect(readEffectiveWriteScope(value, "read_only")?.kind).toBe("known");
  });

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

  it("says nothing for an old server", () => {
    expect(describeWriteScope(undefined)).toBeNull();
  });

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

describe("roster mapping", () => {
  it("carries the field and the configured mode from the API row", () => {
    const item = mapApiBotToRosterItem(
      botRow({
        writeMode: "workspace_write",
        effectiveWriteScope: readOnlyScope,
      }) as BotApiSummaryRow,
    );
    expect(item.effectiveWriteScope).toEqual({
      kind: "known",
      scope: readOnlyScope,
      configured: "workspace_write",
    });
  });

  it("uses the configured mode that the detail resolves, falling back to the roster item's", () => {
    const base = mapApiBotToRosterItem(
      botRow({ writeMode: "workspace_write" }) as BotApiSummaryRow,
    );
    const withoutMode = botRow({ effectiveWriteScope: readOnlyScope });
    withoutMode.writeMode = undefined as never;
    const merged = mergeBotDetailIntoRosterItem(base, { bot: withoutMode } as BotDetailPayload);
    expect(merged.writeMode).toBe("workspace_write");
    expect(merged.effectiveWriteScope).toMatchObject({ configured: "workspace_write" });
    expect(describeWriteScope(merged.effectiveWriteScope)?.notice).toBe(
      WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH,
    );
  });

  it("carries the field from the bot detail", () => {
    const base = mapApiBotToRosterItem(botRow({}) as BotApiSummaryRow);
    const merged = mergeBotDetailIntoRosterItem(base, {
      bot: botRow({ effectiveWriteScope: unavailableScope }),
    } as BotDetailPayload);
    expect(merged.effectiveWriteScope?.kind).toBe("known");
    expect(describeWriteScope(merged.effectiveWriteScope)?.notice).toBe(
      WRITE_SCOPE_NOTICE_UNAVAILABLE,
    );
  });
});

describe("permissions tab", () => {
  it("shows the unavailable notice and effective row for an AGY read-only bot", async () => {
    mockServer(botRow({ effectiveWriteScope: unavailableScope }));
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_UNAVAILABLE,
    );
    expect(screen.getByTestId("bot-write-scope-effective").textContent).toContain("사용할 수 없음");
  });

  it("shows the repository notice for a repo-tree demotion", async () => {
    mockServer(
      botRow({
        writeMode: "workspace_write",
        effectiveWriteScope: { direct: { mode: "read_only", reason: "repo_tree" } },
      }),
    );
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_REPO_TREE,
    );
  });

  it("shows the unverified notice", async () => {
    mockServer(
      botRow({
        writeMode: "workspace_write",
        effectiveWriteScope: { direct: { mode: "read_only", reason: "workspace_unverified" } },
      }),
    );
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_UNVERIFIED,
    );
  });

  it("shows a mismatch notice when the effective mode differs from the configured one", async () => {
    mockServer(botRow({ writeMode: "workspace_write", effectiveWriteScope: readOnlyScope }));
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH,
    );
  });

  it("shows no notice for an aligned bot", async () => {
    mockServer(botRow({ effectiveWriteScope: readOnlyScope }));
    await openPermissions();
    await screen.findByTestId("bot-write-scope-effective");
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
  });

  it("shows nothing for an old server without the field", async () => {
    mockServer(botRow({}));
    await openPermissions();
    await screen.findByTestId("bot-write-scope-status");
    expect(screen.queryByTestId("bot-write-scope-effective")).toBeNull();
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
  });

  it("reads an unrecognized scope as read-only with a notice", async () => {
    mockServer(botRow({ effectiveWriteScope: { direct: { mode: "teleport" } } }));
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_UNRECOGNIZED,
    );
    expect(screen.getByTestId("bot-write-scope-effective").textContent).toContain("읽기 전용");
  });

  it("keeps the confirmed state, with no false mismatch, until the update response arrives", async () => {
    let release: (res: Response) => void = () => {};
    const server = mockServer(
      botRow({ writeMode: "workspace_write", effectiveWriteScope: workspaceWriteScope }),
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    await openPermissions();
    await screen.findByTestId("bot-write-scope-effective");
    fireEvent.click(screen.getByTestId("bot-write-mode-read_only"));
    await waitFor(() =>
      expect(screen.getByTestId("bot-write-mode-read_only").getAttribute("aria-pressed")).toBe(
        "true",
      ),
    );
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
    expect(screen.getByTestId("bot-write-scope-effective").textContent).toContain("작업 폴더 수정");
    const applied = botRow({ writeMode: "read_only", effectiveWriteScope: unavailableScope });
    server.row = applied;
    await act(async () => {
      release(jsonResponse({ bot: applied }));
    });
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      WRITE_SCOPE_NOTICE_UNAVAILABLE,
    );
  });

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
