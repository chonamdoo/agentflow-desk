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
  it("distinguishes unmeasured from zero and never saves a candidate draft", async () => {
    const client = createMockClient();
    const get = vi.fn(async () => report());
    client.getProjectReviewOutcomes = get;
    renderWithClient(<ProjectReviewPage projectId="project-a" />, client, { withRouter: true });
    expect(await screen.findByText("model-a")).toBeTruthy();
    expect(screen.getByText(/36시간이 지났습니다/)).toBeTruthy();
    expect(screen.getByText("66.7%")).toBeTruthy();
    expect(screen.getByText("미측정")).toBeTruthy();
    expect(screen.getByText("0%")).toBeTruthy();
    expect(screen.getByText(/직접 연결 3건 · 병합 내부 포함 5건/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /병합 내부/ }));
    expect(screen.getByText("b".repeat(40))).toBeTruthy();
    expect(screen.getByText(/36시간이 지났습니다/)).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "실제 결함" }));
    expect(screen.getByRole("button", { name: "판정 저장" })).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "후보 목록" }));
    expect(screen.getByText("판정 전")).toBeTruthy();
    expect(screen.getByText(/36시간이 지났습니다/)).toBeTruthy();
    expect(get).toHaveBeenCalledTimes(1);
  });
  it("counts only unanswered and unclear rows in returned candidates", async () => {
    const client = createMockClient();
    const data = report();
    const first = data.candidates[0];
    if (!first) throw new Error("Missing review candidate");
    data.candidates.push(
      { ...first, fix: "d".repeat(40), owner_verdict: "unclear" },
      { ...first, fix: "e".repeat(40), owner_verdict: "false_positive" },
    );
    client.getProjectReviewOutcomes = async () => data;
    renderWithClient(<ProjectReviewPage projectId="project-a" />, client, { withRouter: true });
    const metric = await screen.findByText("후보 3건 중");
    expect(metric.parentElement?.textContent).toBe("후보 3건 중 2건");
  });
  it("previews undecided candidates before limiting rows and keeps the full list", async () => {
    const client = createMockClient();
    const data = report();
    const first = data.candidates[0];
    if (!first) throw new Error("Missing review candidate");
    data.candidates = ["a", "d", "e", "f"].map((key, i) => ({
      ...first,
      fix: key.repeat(40),
      owner_verdict: i === 3 ? "unclear" : "false_positive",
    }));
    client.getProjectReviewOutcomes = async () => data;
    renderWithClient(<ProjectReviewPage projectId="a" />, client, { withRouter: true });
    expect(await screen.findByRole("heading", { name: /확인이 필요한 결함 후보/ })).toBeTruthy();
    expect(screen.queryByText("오탐")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /판단 보류/ }));
    expect(screen.getByText("f".repeat(40))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "후보 목록" }));
    expect(screen.getAllByText("오탐")).toHaveLength(3);
  });
  it("clears an old score if the report becomes unavailable and refresh fails", async () => {
    const client = createMockClient();
    client.getProjectReviewOutcomes = vi
      .fn()
      .mockResolvedValueOnce(report())
      .mockRejectedValueOnce(new ApiRequestError(503, "unavailable", "report unavailable"));
    renderWithClient(<ProjectReviewPage projectId="project-a" />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "새로 조회" }));
    expect(await screen.findByText("최신 집계 없음")).toBeTruthy();
    expect(screen.queryByText("model-a")).toBeNull();
  });
  it("drops verdict drafts when the account changes on the same project", async () => {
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
      fireEvent.click(screen.getByRole("radio", { name: "실제 결함" }));
      act(() => useConnectionStore.getState().setAccountScope("other"));
      expect(await screen.findByText("조회 권한 없음")).toBeTruthy();
      expect(screen.queryByText("사용자 판정")).toBeNull();
      expect(screen.queryByText("model-a")).toBeNull();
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
      throw new ApiRequestError(404, "not_connected", "disconnected");
    });
    client.getProjectReviewOutcomes = read;
    renderWithClient(<Switcher />, client, { withRouter: true });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByText("switch"));
    expect(await screen.findByText("조회 연결 대기")).toBeTruthy();
    expect(read.mock.calls[0]?.[1]?.aborted).toBe(true);
    deferred.resolve(report());
    await deferred.promise;
    expect(screen.queryByText("model-a")).toBeNull();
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
