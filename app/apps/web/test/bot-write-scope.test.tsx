import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mapApiBotToRosterItem, readEffectiveWriteScope } from "@/components/bots/bots-api";
import { BotsPage } from "@/routes/bots";
import { renderWithClient } from "./utils";

const HEX = "a".repeat(64);
const UNAVAILABLE_COPY =
  "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. Claude나 Codex를 고르세요.";
const UNRECOGNIZED_COPY =
  "이 앱이 알아보지 못하는 권한 값이라 읽기 전용으로 표시합니다. 앱을 최신 버전으로 업데이트하세요.";
const REPO_TREE_COPY =
  "프로젝트 저장소에 연결된 봇은 1:1 대화에서 읽기 전용으로 동작합니다. 저장소를 바꾸려면 코딩 작업으로 맡기세요.";

const readOnlyScope = { direct: { mode: "read_only", reason: "as_configured" } };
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

function mockServer(row: Record<string, unknown>, patched?: Record<string, unknown>) {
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
    if (path === "/api/bots") return jsonResponse({ bots: [row] });
    if (path === "/api/bots/bot-1" && method === "PATCH") return jsonResponse({ bot: patched });
    if (path === "/api/bots/bot-1") {
      return jsonResponse({
        bot: row,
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
}

async function openPermissions() {
  renderWithClient(<BotsPage />);
  fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));
  fireEvent.click(await screen.findByRole("tab", { name: "확인 기준" }));
  return screen.findByTestId("bot-write-mode-selector");
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("bot effective write scope", () => {
  it("reads absent as none, known shapes as known, everything else as unrecognized", () => {
    expect(readEffectiveWriteScope(undefined)).toBeUndefined();
    expect(readEffectiveWriteScope(readOnlyScope)?.kind).toBe("known");
    expect(readEffectiveWriteScope({ direct: { mode: "workspace_write" } })?.kind).toBe("known");
    expect(readEffectiveWriteScope(unavailableScope)?.kind).toBe("known");
    expect(readEffectiveWriteScope({ direct: { mode: "teleport" } })?.kind).toBe("unrecognized");
    expect(
      readEffectiveWriteScope({ direct: { mode: "read_only", reason: "new_reason" } })?.kind,
    ).toBe("unrecognized");
    expect(readEffectiveWriteScope(null)?.kind).toBe("unrecognized");
  });

  it("carries the field from the API row to the roster item", () => {
    const item = mapApiBotToRosterItem(botRow({ effectiveWriteScope: unavailableScope }) as never);
    expect(item.effectiveWriteScope?.kind).toBe("known");
  });

  it("shows the unavailable notice for an AGY read-only bot", async () => {
    mockServer(botRow({ effectiveWriteScope: unavailableScope }));
    await openPermissions();
    const notice = await screen.findByTestId("bot-write-scope-notice");
    expect(notice.textContent).toBe(UNAVAILABLE_COPY);
  });

  it("shows the repository notice for a repo-tree demotion", async () => {
    mockServer(
      botRow({
        writeMode: "workspace_write",
        effectiveWriteScope: { direct: { mode: "read_only", reason: "repo_tree" } },
      }),
    );
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(REPO_TREE_COPY);
  });

  it("shows no notice for a configured read-only bot or an old server without the field", async () => {
    mockServer(botRow({ effectiveWriteScope: readOnlyScope }));
    await openPermissions();
    await waitFor(() => expect(screen.getByTestId("bot-write-mode-read_only")).toBeTruthy());
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
    cleanup();
    vi.restoreAllMocks();
    mockServer(botRow({}));
    await openPermissions();
    await waitFor(() => expect(screen.getByTestId("bot-write-mode-read_only")).toBeTruthy());
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
  });

  it("treats an unrecognized scope as read-only with a notice", async () => {
    mockServer(botRow({ effectiveWriteScope: { direct: { mode: "teleport" } } }));
    await openPermissions();
    expect((await screen.findByTestId("bot-write-scope-notice")).textContent).toBe(
      UNRECOGNIZED_COPY,
    );
  });

  it("uses the update response's scope after a permission change", async () => {
    mockServer(
      botRow({
        writeMode: "workspace_write",
        effectiveWriteScope: { direct: { mode: "workspace_write" } },
      }),
      botRow({ writeMode: "read_only", effectiveWriteScope: unavailableScope }),
    );
    await openPermissions();
    await waitFor(() => expect(screen.getByTestId("bot-write-mode-read_only")).toBeTruthy());
    expect(screen.queryByTestId("bot-write-scope-notice")).toBeNull();
    fireEvent.click(screen.getByTestId("bot-write-mode-read_only"));
    const notice = await screen.findByTestId("bot-write-scope-notice");
    expect(notice.textContent).toBe(UNAVAILABLE_COPY);
  });
});
