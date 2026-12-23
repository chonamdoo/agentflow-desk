import type { ServerDeployment, Snapshot } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ServerDeploymentSection } from "@/components/settings/server-deployment-card";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const BASE: ServerDeployment = {
  state: "confirmed",
  kind: "deploy",
  currentRelease: "0.7.14-aaaaaaaa",
  previousRelease: "0.7.13-bbbbbbbb",
  targetRelease: "0.7.14-aaaaaaaa",
  reason: null,
  verified: true,
  finishedAt: "2026-12-23T01:04:05Z",
};

async function show(answer: () => unknown, available = true) {
  const get = vi.fn(async (path: string, parse: (value: unknown) => unknown) => {
    expect(path).toBe("/updates/deployment");
    return parse(answer());
  });
  const base = createMockClient();
  const snapshot: Snapshot = {
    ...(await base.getSnapshot()),
    capabilities: {
      schema: 1,
      items: {
        "updates.server_deployment": available
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    } as unknown as Snapshot["capabilities"],
  };
  const getSnapshot = vi.fn(async () => snapshot);
  renderWithClient(<ServerDeploymentSection />, {
    ...base,
    getSnapshot,
    updates: { ...base.updates, http: { get } as unknown as Fetcher },
  } as typeof base);
  await waitFor(() => expect(getSnapshot).toHaveBeenCalled());
  return get;
}

beforeEach(() => {
  act(() => useLocaleStore.getState().setLanguage("ko"));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("server deployment result", () => {
  const cases: readonly (readonly [string, Partial<ServerDeployment>, string, string | null])[] = [
    ["a confirmed deploy", {}, "새 판이 실행 중", null],
    [
      "an automatic return",
      { state: "rolled_back", reason: "not_confirmed" },
      "자동으로 되돌림",
      "새 판이 정상으로 뜨지 않았어요.",
    ],
    [
      "an automatic return that was not checked",
      { state: "rolled_back", reason: "not_confirmed", verified: false },
      "자동으로 되돌림 · 동작 확인 전",
      "새 판이 정상으로 뜨지 않았어요.",
    ],
    ["a return by a person", { state: "rolled_back", kind: "rollback" }, "사람이 되돌림", null],
    [
      "a cancelled deploy",
      { state: "cancelled", reason: "active_runs" },
      "바꾸지 않고 끝남",
      "진행 중인 실행이 있었어요.",
    ],
    [
      "a halted deploy",
      { state: "needs_human", reason: "migration_present", verified: false },
      "사람 확인 필요",
      "새 판에 데이터베이스 변경이 들어 있어 자동으로 되돌리지 않았어요.",
    ],
    [
      "a halt after the database changed",
      { state: "needs_human", reason: "db_changed", verified: false },
      "사람 확인 필요",
      "데이터베이스 구조가 바뀌어 되돌리지 않았어요.",
    ],
    [
      "a running deploy",
      { state: "in_progress", verified: false, finishedAt: null },
      "배포 중",
      null,
    ],
    [
      "an unknown result",
      {
        state: "unknown",
        kind: null,
        previousRelease: null,
        targetRelease: null,
        verified: false,
        finishedAt: null,
      },
      "알 수 없음",
      null,
    ],
    [
      "a reason this app does not know",
      { state: "cancelled", reason: "later_reason" },
      "바꾸지 않고 끝남",
      "이유 코드: later_reason",
    ],
    [
      "a reason named like a built-in property",
      { state: "cancelled", reason: "constructor" },
      "바꾸지 않고 끝남",
      "이유 코드: constructor",
    ],
  ];

  it.each(cases)("names %s", async (_name, changes, result, reason) => {
    await show(() => ({ ...BASE, ...changes }));
    expect((await screen.findByTestId("server-deployment-result")).textContent).toBe(result);
    expect(screen.queryByTestId("server-deployment-reason")?.textContent ?? null).toBe(reason);
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("shows the releases and says when there is none", async () => {
    await show(() => ({ ...BASE, previousRelease: null }));
    expect((await screen.findByTestId("server-deployment-current")).textContent).toBe(
      "0.7.14-aaaaaaaa",
    );
    expect(screen.getByTestId("server-deployment-previous").textContent).toBe("없음");
  });

  it("never shows a result it could not read, and can try again", async () => {
    let answer: unknown = { ...BASE, state: "later_state" };
    const get = await show(() => answer);
    expect((await screen.findByRole("alert")).textContent).toContain("불러오지 못했어요");
    expect(screen.queryByTestId("server-deployment-result")).toBeNull();
    answer = BASE;
    fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    expect((await screen.findByTestId("server-deployment-result")).textContent).toBe(
      "새 판이 실행 중",
    );
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("stays hidden and asks nothing while the server keeps it off", async () => {
    const get = await show(() => BASE, false);
    expect(screen.queryByTestId("server-deployment")).toBeNull();
    expect(get).not.toHaveBeenCalled();
  });
});
