import type { ItemOf, UserQuestion } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

/** An MCP server's form on the question card (#235): number fields, and how it ended. */
describe("QuestionCard for an MCP server's form", () => {
  const replicas: UserQuestion = {
    id: "replicas",
    header: "Replicas",
    question: "deploy asks: How many replicas? (a whole number)",
    options: [],
    multiSelect: false,
    allowFreeText: true,
    format: "integer",
  };
  const form: ItemOf<"user_question"> = {
    id: "q",
    kind: "user_question",
    status: "in_progress",
    requestId: "req-form",
    mcpServer: "deploy",
    questions: [replicas],
  };

  afterEach(() => {
    useConnectionStore.setState({ viewOnly: false, disconnected: false });
    vi.restoreAllMocks();
  });

  it("checks a number as it is typed and only sends one that fits", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    renderWithClient(<QuestionCard item={form} sessionId="s1" />, client);
    const input = screen.getByPlaceholderText("기타 답변");
    const send = screen.getByRole("button", { name: "답변 보내기" }) as HTMLButtonElement;

    fireEvent.change(input, { target: { value: "five" } });
    expect(screen.getByText(/정수 형식으로 입력하세요/)).toBeTruthy();
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(send.disabled).toBe(true);

    fireEvent.change(input, { target: { value: "1,000" } });
    expect(screen.queryByText(/정수 형식으로 입력하세요/)).toBeNull();
    expect(input.getAttribute("aria-invalid")).toBe("false");
    fireEvent.click(send);
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "req-form", {
        kind: "answer",
        answers: { replicas: ["1,000"] },
      }),
    );
  });

  it("blocks view-only and offline actions, prevents double-clicks, keeps answers, and resyncs on error", async () => {
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond");
    const { queryClient } = renderWithClient(<QuestionCard item={form} sessionId="s1" />, client);
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const input = screen.getByPlaceholderText("기타 답변") as HTMLTextAreaElement;
    const dismiss = screen.getByRole("button", { name: "닫기" }) as HTMLButtonElement;
    const send = screen.getByRole("button", { name: "답변 보내기" }) as HTMLButtonElement;
    fireEvent.change(input, { target: { value: "42" } });

    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(input.disabled).toBe(true);
    expect(dismiss.disabled).toBe(true);
    expect(send.disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toMatch(/view only|보기 전용/);
    fireEvent.click(send);
    fireEvent.click(dismiss);
    expect(respond).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ viewOnly: false, disconnected: true }));
    expect(input.disabled).toBe(false);
    expect(dismiss.disabled).toBe(true);
    expect(send.disabled).toBe(true);
    expect(screen.getByTestId("question-dock-offline").textContent).toMatch(/연결이 끊겨/);
    fireEvent.click(send);
    expect(respond).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ disconnected: false }));
    const gate = Promise.withResolvers<void>();
    respond.mockImplementationOnce(async () => {
      await gate.promise;
      throw new Error("already answered");
    });
    fireEvent.click(send);
    fireEvent.click(send);
    await waitFor(() => expect(respond).toHaveBeenCalledTimes(1));
    await act(async () => gate.resolve());
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session", "s1"] });
    });
    expect(input.value).toBe("42");
  });
});
