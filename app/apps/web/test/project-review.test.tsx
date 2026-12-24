import type { ProjectReviewOutcomes } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { ApiRequestError } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { ProjectReviewPage } from "@/routes/project-review";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const measured = { numerator: 2, denominator: 3, ratio: 2 / 3 };
const empty = { numerator: 0, denominator: 0, ratio: null };
const score = {
  spot_recall: measured,
  recall: measured,
  clean_false_alarm_n3: empty,
  format_compliance: { numerator: 0, denominator: 2, ratio: 0 },
  total_cases: 3,
  excluded_from_recall_cases: 0,
};
function report(): ProjectReviewOutcomes {
  return {
    at: Math.floor(Date.now() / 1000) - 37 * 3600,
    head: "a".repeat(40),
    stats: {
      small: { eligible: 4, direct: 2, upper: 3 },
      large: { eligible: 3, direct: 1, upper: 2 },
      pending: 9,
    },
    feedback: { true_defect: 0, false_positive: 0, non_reviewable_escape: 0, unclear: 0 },
    needs_case: 1,
    links_checked: 4,
    candidates: [
      {
        origin: "b".repeat(40),
        fix: "c".repeat(40),
        days: 1.25,
        via_inner_merge: true,
        owner_verdict: null,
      },
    ],
    model_scores: {
      project: "project-a",
      seal: "4".repeat(64),
      models: { key: { provider: "local", model: "model-a", at: 1, run: "f".repeat(64), score } },
    },
    review_score: null,
  };
}
const placeholders = ["판정 저장", "응답 채점", "예약 설정", "평가 세트 생성"];
function expectReadOnly() {
  for (const name of placeholders) {
    expect(screen.queryByRole("button", { name })).toBeNull();
    expect(screen.queryByText(name)).toBeNull();
  }
  expect(screen.queryByText("연결 대기")).toBeNull();
  expect(screen.queryByText(/선택한 내용이 사라집니다/)).toBeNull();
  expect(screen.queryAllByRole("radio")).toHaveLength(0);
  expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  expect(screen.queryAllByRole("textbox")).toHaveLength(0);
  expect(document.querySelectorAll("input, textarea, [contenteditable]")).toHaveLength(0);
}

describe("project review outcomes", () => {
  it("requests only the selected project, validates model ratios and rejects an unsealed comparison", async () => {
    const client = createHttpClient("http://desk");
    const fetch = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(report()))
      .mockResolvedValueOnce(
        Response.json({
          ...report(),
          review_score: { ...score, recall: { ...measured, ratio: 1 } },
        }),
      )
      .mockResolvedValueOnce(
        Response.json({ ...report(), model_scores: { ...report().model_scores, seal: "" } }),
      );
    const stop = new AbortController();
    try {
      await expect(client.getProjectReviewOutcomes?.("a/b", stop.signal)).resolves.toMatchObject({
        head: "a".repeat(40),
      });
      expect(fetch).toHaveBeenCalledWith(
        "http://desk/api/projects/a%2Fb/review-outcomes",
        expect.objectContaining({ method: "GET", signal: stop.signal }),
      );
      await expect(client.getProjectReviewOutcomes?.("a/b")).rejects.toThrow();
      await expect(client.getProjectReviewOutcomes?.("a/b")).rejects.toThrow();
    } finally {
      fetch.mockRestore();
    }
  });
  it("asks to reconnect without reading while unauthorized and reads after authorization returns", async () => {
    const client = createMockClient();
    const read = vi.fn(async () => report());
    client.getProjectReviewOutcomes = read;
    const initial = useConnectionStore.getState().auth;
    useConnectionStore.setState({ auth: "unauthorized" });
    const { unmount } = renderWithClient(<ProjectReviewPage projectId="a" />, client, {
      withRouter: true,
    });
    try {
      expect(await screen.findByText(/다시 연결하세요/)).toBeTruthy();
      expect(screen.queryByText("model-a")).toBeNull();
      expect(read).not.toHaveBeenCalled();
      act(() => useConnectionStore.setState({ auth: initial }));
      expect(await screen.findByText("model-a")).toBeTruthy();
      expect(read).toHaveBeenCalledTimes(1);
      expectReadOnly();
    } finally {
      unmount();
      useConnectionStore.setState({ auth: initial });
    }
  });
  it("clears the visible candidate detail when the account changes on the same project", async () => {
    const client = createMockClient();
    const initial = useConnectionStore.getState().accountScope;
    const read = vi
      .fn()
      .mockResolvedValueOnce(report())
      .mockRejectedValueOnce(new ApiRequestError(403, "forbidden", "denied"));
    client.getProjectReviewOutcomes = read;
    const { unmount } = renderWithClient(<ProjectReviewPage projectId="a" />, client, {
      withRouter: true,
    });
    try {
      fireEvent.click(await screen.findByRole("button", { name: /병합 내부/ }));
      expect(screen.getByRole("heading", { name: "사용자 판정" })).toBeTruthy();
      expect(screen.getByText("b".repeat(40))).toBeTruthy();
      expect(screen.getByText("판정 전")).toBeTruthy();
      expectReadOnly();
      act(() => useConnectionStore.getState().setAccountScope("other"));
      expect(await screen.findByText("조회 권한 없음")).toBeTruthy();
      expect(screen.queryByRole("heading", { name: "사용자 판정" })).toBeNull();
      expect(screen.queryByText("사용자 판정")).toBeNull();
      expect(screen.queryByRole("heading", { name: "결함 후보 상세" })).toBeNull();
      expect(screen.queryByText("b".repeat(40))).toBeNull();
      expect(screen.queryByText("판정 전")).toBeNull();
      expect(screen.queryByText("model-a")).toBeNull();
      expectReadOnly();
      expect(read).toHaveBeenCalledTimes(2);
    } finally {
      unmount();
      useConnectionStore.getState().setAccountScope(initial);
    }
  });
  it("cancels the first request and discards its result after project change", async () => {
    const client = createMockClient();
    const deferred = Promise.withResolvers<ProjectReviewOutcomes>();
    const read = vi.fn(async (id: string, _signal?: AbortSignal) => {
      if (id === "a") return deferred.promise;
      throw new ApiRequestError(404, "review_not_connected", "disconnected");
    });
    client.getProjectReviewOutcomes = read;
    renderWithClient(<Switcher />, client, { withRouter: true });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByText("switch"));
    expect(await screen.findByRole("heading", { name: "연결된 평가 결과 없음" })).toBeTruthy();
    expect(screen.queryByText("조회 연결 대기")).toBeNull();
    expect(screen.queryByRole("heading", { name: "평가 조회 불가" })).toBeNull();
    expect(read.mock.calls[0]?.[1]?.aborted).toBe(true);
    deferred.resolve(report());
    await deferred.promise;
    expect(screen.queryByText("model-a")).toBeNull();
    expectReadOnly();
    expect(read).toHaveBeenCalledTimes(2);
  });
});
function Switcher() {
  const [id, setId] = useState("a");
  return (
    <>
      <button type="button" onClick={() => setId("b")}>
        switch
      </button>
      <ProjectReviewPage key={id} projectId={id} />
    </>
  );
}
