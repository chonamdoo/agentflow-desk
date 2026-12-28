import { type ItemOf, UserQuestion } from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { A2UiComposableCard } from "@/components/a2ui/composable-card";
import {
  buildAllQuestionAnswers,
  classifyRespondError,
  effectiveQuestionAnswer,
  formatA2UiMessagesReply,
  fromUserQuestionItem,
  initialSelectionsFromA2Ui,
  NaraQuestionDock,
  parseA2UiExpressQuestionCard,
  shouldHandleQuestionShortcut,
  stripRecommendedLabel,
} from "@/components/nara";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  type ResponsiveFoldState,
  resolveResponsiveSnapshot,
  resolveWidthTier,
  stepResponsiveShellFold,
} from "@/lib/responsive-tier";
import { computeVirtualViewportState } from "@/lib/viewport";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

const FLAT_MULTI_EXPRESS: Record<string, unknown> & {
  components: Record<string, unknown>[];
  dataModel: Record<string, unknown>;
} = {
  version: "1.0",
  surfaceId: "express-0",
  catalogId: "agentflow.a2ui.v1",
  root: "root",
  components: [
    { id: "root", component: "Card", child: "c1" },
    { id: "c1", component: "Column", children: ["title", "order", "screens", "when", "send"] },
    { id: "title", component: "Text", text: "앱 화면 맞추기", variant: "h3" },
    {
      id: "order",
      component: "ChoicePicker",
      label: "어느 앱부터 맞출까요?",
      options: [
        { id: "web", label: "웹", description: "바로 확인할 수 있어요", recommended: true },
        { id: "mac", label: "Mac" },
        { id: "phone", label: "휴대폰" },
      ],
      value: { "@path": "/order" },
    },
    {
      id: "screens",
      component: "ChoicePicker",
      label: "어느 화면을 넣을까요?",
      options: [
        { id: "chat", label: "대화", recommended: true },
        { id: "ask", label: "확인" },
        { id: "usage", label: "사용량" },
      ],
      value: { "@path": "/screens" },
      variant: "multipleSelection",
    },
    {
      id: "when",
      component: "ChoicePicker",
      label: "결과는 언제 알려 드릴까요?",
      options: [
        { id: "each", label: "하나씩 끝날 때마다" },
        { id: "all", label: "모두 끝난 뒤 한 번에" },
      ],
      value: { "@path": "/when" },
    },
    {
      id: "send",
      component: "Button",
      label: "보내기",
      action: {
        event: {
          name: "choice.submit",
          context: {
            order: { "@path": "/order" },
            screens: { "@path": "/screens" },
            when: { "@path": "/when" },
          },
        },
      },
    },
  ],
  dataModel: { order: "", screens: [], when: "" },
};

describe("question-dock-model", () => {
  it("strips leading and trailing recommended markers cleanly", () => {
    expect(stripRecommendedLabel("(추천) 웹")).toEqual({ label: "웹", recommended: true });
    expect(stripRecommendedLabel("웹 (추천)")).toEqual({ label: "웹", recommended: true });
    expect(stripRecommendedLabel("(Recommended) Web")).toEqual({
      label: "Web",
      recommended: true,
    });
    expect(stripRecommendedLabel("Web (recommended)")).toEqual({
      label: "Web",
      recommended: true,
    });
    expect(stripRecommendedLabel("일반 옵션")).toEqual({
      label: "일반 옵션",
      recommended: false,
    });
  });

  it("preserves explicit option IDs through UserQuestion Zod parsing and /respond submission", async () => {
    const parsedQuestion = UserQuestion.parse({
      id: "q0",
      question: "어떻게 진행할까요?",
      multiSelect: false,
      allowFreeText: false,
      options: [
        { id: "q0_o0", label: "정리 후 머지 (추천)", description: "한 번에 정리해요" },
        { label: "(Recommended) 지금 실행" },
      ],
    });
    expect(parsedQuestion.options[0]?.id).toBe("q0_o0");

    const item: ItemOf<"user_question"> = {
      id: "q-item",
      kind: "user_question",
      status: "in_progress",
      requestId: "toolu_01",
      questions: [parsedQuestion],
    };

    const payload = fromUserQuestionItem(item);
    expect(payload.via).toBe("respond");
    expect(payload.id).toBe("toolu_01");
    expect(payload.questions[0]?.options).toEqual([
      { id: "q0_o0", label: "정리 후 머지", description: "한 번에 정리해요", recommended: true },
      { id: "(Recommended) 지금 실행", label: "지금 실행", recommended: true },
    ]);

    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValue();
    renderWithClient(<QuestionCard item={item} sessionId="s1" />, client);
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith("s1", "toolu_01", {
        kind: "answer",
        answers: { q0: ["q0_o0"] },
      }),
    );
  });

  it("parses flat version 1.0 A2UI Express question cards and rejects wrappers or unsafe cards", () => {
    const parsed = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS);
    expect(parsed).not.toBeNull();
    expect(parsed?.via).toBe("messages");
    expect(parsed?.title).toBe("앱 화면 맞추기");
    expect(parsed?.questions).toHaveLength(3);
    expect(parsed?.questions[0]?.multiSelect).toBe(false);
    expect(parsed?.questions[0]?.options[0]).toEqual({
      id: "web",
      label: "웹",
      description: "바로 확인할 수 있어요",
      recommended: true,
    });
    expect(parsed?.questions[1]?.multiSelect).toBe(true);

    expect(parseA2UiExpressQuestionCard({ createSurface: FLAT_MULTI_EXPRESS })).toBeNull();

    const twoTexts = structuredClone(FLAT_MULTI_EXPRESS);
    twoTexts.components.push({ id: "warn", component: "Text", text: "주의 문구" });
    twoTexts.components[1]!.children = ["title", "warn", "order", "send"];
    expect(parseA2UiExpressQuestionCard(twoTexts)).toBeNull();

    const blockedBtn = structuredClone(FLAT_MULTI_EXPRESS);
    blockedBtn.components[blockedBtn.components.length - 1] = {
      id: "send",
      component: "Button",
      label: "승인",
      action: { event: { name: "choice.submit", context: {} } },
    };
    expect(parseA2UiExpressQuestionCard(blockedBtn)).toBeNull();

    const wrongAction = structuredClone(FLAT_MULTI_EXPRESS);
    wrongAction.components[wrongAction.components.length - 1] = {
      id: "send",
      component: "Button",
      label: "보내기",
      action: { event: { name: "card.reply", context: {} } },
    };
    expect(parseA2UiExpressQuestionCard(wrongAction)).toBeNull();

    const dupOpt = structuredClone(FLAT_MULTI_EXPRESS);
    dupOpt.components[3] = {
      id: "order",
      component: "ChoicePicker",
      label: "중복 테스트",
      options: [
        { id: "dup", label: "첫째" },
        { id: "dup", label: "둘째" },
      ],
      value: { "@path": "/order" },
    };
    expect(parseA2UiExpressQuestionCard(dupOpt)).toBeNull();

    expect(initialSelectionsFromA2Ui(FLAT_MULTI_EXPRESS, parsed!)).toEqual({});
    const seeded = structuredClone(FLAT_MULTI_EXPRESS);
    seeded.dataModel = { order: "mac", screens: ["chat", "ask"], when: "" };
    expect(initialSelectionsFromA2Ui(seeded, parsed!)).toEqual({
      order: ["mac"],
      screens: ["chat", "ask"],
    });
  });

  it("handles free-text override on single-select, append on multi-select, and visible labels in messages reply", () => {
    const parsed = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const [qSingle, qMulti, qWhen] = parsed.questions;

    expect(effectiveQuestionAnswer(qSingle!, ["web"], "")).toEqual(["web"]);
    expect(effectiveQuestionAnswer(qSingle!, ["web"], "직접 입력")).toEqual(["직접 입력"]);
    expect(effectiveQuestionAnswer(qSingle!, ["web"], "Mac")).toEqual(["mac"]);
    expect(effectiveQuestionAnswer(qMulti!, ["chat"], "추가 화면")).toEqual(["chat", "추가 화면"]);

    const answers = buildAllQuestionAnswers(
      parsed,
      { order: ["web"], screens: ["chat", "ask"], when: ["all"] },
      {},
    );
    expect(formatA2UiMessagesReply(parsed, answers)).toBe(
      "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
    );
  });

  it("guards numeric shortcuts for inputs, textareas, contenteditable, coarse pointers, phones, IME, and modifiers", () => {
    const baseCtx = {
      collapsed: false,
      disabled: false,
      modalOpen: false,
      isCoarsePointer: false,
      isPhone: false,
    };

    expect(shouldHandleQuestionShortcut({ key: "1" }, baseCtx)).toBe(true);
    expect(shouldHandleQuestionShortcut({ key: "9" }, baseCtx)).toBe(true);
    expect(shouldHandleQuestionShortcut({ key: "0" }, baseCtx)).toBe(false);
    expect(
      shouldHandleQuestionShortcut({ key: "1", target: { tagName: "TEXTAREA" } }, baseCtx),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut({ key: "2", target: { tagName: "INPUT" } }, baseCtx),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut({ key: "1", target: { isContentEditable: true } }, baseCtx),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut(
        { key: "2", target: { tagName: "SPAN", closest: (s) => (s.includes("contenteditable") ? {} : null) } },
        baseCtx,
      ),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut({ key: "1" }, { ...baseCtx, activeElement: { tagName: "TEXTAREA" } }),
    ).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1" }, { ...baseCtx, isCoarsePointer: true })).toBe(
      false,
    );
    expect(shouldHandleQuestionShortcut({ key: "1" }, { ...baseCtx, isPhone: true })).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1" }, { ...baseCtx, collapsed: true })).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1" }, { ...baseCtx, modalOpen: true })).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1", isComposing: true }, baseCtx)).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1", keyCode: 229 }, baseCtx)).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1", metaKey: true }, baseCtx)).toBe(false);
    expect(shouldHandleQuestionShortcut({ key: "1", ctrlKey: true }, baseCtx)).toBe(false);
  });

  it("classifies /respond errors accurately", () => {
    expect(
      classifyRespondError(new ApiRequestError(409, "request_already_settled", "settled")),
    ).toBe("already_settled");
    expect(classifyRespondError(new ApiRequestError(409, "turn_not_active", "ended"))).toBe(
      "turn_not_active",
    );
    expect(classifyRespondError(new ApiRequestError(403, "readonly_forbidden", "ro"))).toBe(
      "view_only",
    );
    expect(classifyRespondError(new Error("network down"))).toBe("other");
  });
});

describe("NaraQuestionDock interaction", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("does not trigger option shortcuts when typing 10개 or 2번으로 in the composer input", () => {
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const onSubmit = vi.fn();
    render(<NaraQuestionDock payload={payload} onSubmit={onSubmit} />);

    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    input.focus();
    fireEvent.keyDown(input, { key: "1" });
    fireEvent.change(input, { target: { value: "10개" } });
    fireEvent.keyDown(input, { key: "2" });
    fireEvent.change(input, { target: { value: "2번으로" } });

    expect(input.value).toBe("2번으로");
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("question-dock-option-1").getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-disabled")).toBe("true");
  });

  it("supports collapse summary, numeric key shortcut outside input, and multi-question stepper", () => {
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const onSubmit = vi.fn();
    render(<NaraQuestionDock payload={payload} onSubmit={onSubmit} />);

    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 1 / 3");
    expect(screen.getByTestId("question-dock-recommended-0").textContent).toBe("추천");
    expect(screen.getByTestId("question-dock-submit").textContent).toBe("다음");

    act(() => {
      fireEvent.keyDown(window, { key: "1" });
    });
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-checked")).toBe("true");

    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    expect(screen.getByTestId("question-dock-toggle").textContent).toContain("질문 2개 남음");
    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-checked")).toBe("true");

    fireEvent.click(screen.getByTestId("question-dock-submit"));
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 2 / 3");
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-option-1"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 3 / 3");
    expect(screen.getByTestId("question-dock-submit").textContent).toBe("보내기");
    fireEvent.click(screen.getByTestId("question-dock-option-1"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    expect(onSubmit).toHaveBeenCalledWith({
      order: ["web"],
      screens: ["chat", "ask"],
      when: ["all"],
    });
  });

  it("renders recommended badge and description inside A2UiComposableCard ChoicePicker", () => {
    const surface = {
      version: "1.0" as const,
      surfaceId: "comp-1",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      dataModel: { pick: "" },
      components: [
        { id: "root", component: "Card", child: "col", props: {} },
        { id: "col", component: "Column", children: ["cp", "go"], props: {} },
        {
          id: "cp",
          component: "ChoicePicker",
          props: {
            label: "어느 것?",
            value: { "@path": "/pick" },
            options: [
              { id: "a", label: "옵션 A (추천)", description: "추천 이유 한 줄" },
              { id: "b", label: "옵션 B", recommended: true },
            ],
          },
        },
        {
          id: "go",
          component: "Button",
          props: { label: "보내기", action: { event: { name: "choice.submit", context: {} } } },
        },
      ],
    };

    render(<A2UiComposableCard surface={surface} locale="ko" />);
    expect(screen.getByText("옵션 A")).toBeTruthy();
    expect(screen.getByText("추천 이유 한 줄")).toBeTruthy();
    expect(screen.getAllByText("추천")).toHaveLength(2);
  });

  it("handles prototype property names as question IDs safely", () => {
    const onSubmit = vi.fn();
    render(
      <NaraQuestionDock
        payload={{
          via: "respond",
          id: "proto-req",
          questions: [
            {
              id: "toString",
              question: "첫 질문",
              multiSelect: false,
              allowFreeText: true,
              options: [{ id: "opt1", label: "하나", recommended: false }],
            },
            {
              id: "constructor",
              question: "둘째 질문",
              multiSelect: false,
              allowFreeText: true,
              options: [{ id: "opt2", label: "둘", recommended: false }],
            },
          ],
        }}
        onSubmit={onSubmit}
      />,
    );

    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    expect(input.value).toBe("");
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));
    expect((screen.getByTestId("question-dock-input") as HTMLTextAreaElement).value).toBe("");
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));
    expect(onSubmit).toHaveBeenCalledWith({
      toString: ["opt1"],
      constructor: ["opt2"],
    });
  });

  it("keeps option selection and typing enabled while offline and blocks both when read-only", () => {
    const onSubmit = vi.fn();
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const { rerender } = render(
      <NaraQuestionDock payload={payload} offline onSubmit={onSubmit} />,
    );

    const opt0 = screen.getByTestId("question-dock-option-0") as HTMLButtonElement;
    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    const submit = screen.getByTestId("question-dock-submit") as HTMLButtonElement;
    expect(opt0.disabled).toBe(false);
    expect(input.disabled).toBe(false);
    expect(submit.disabled).toBe(true);
    expect(screen.getByTestId("question-dock-offline")).toBeTruthy();

    fireEvent.click(opt0);
    expect(opt0.getAttribute("aria-checked")).toBe("true");
    expect(submit.disabled).toBe(true);

    rerender(
      <NaraQuestionDock
        payload={payload}
        disabledReason="보기 전용 연결"
        onSubmit={onSubmit}
      />,
    );
    expect((screen.getByTestId("question-dock-option-0") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("question-dock-input") as HTMLTextAreaElement).disabled).toBe(true);
    expect((screen.getByTestId("question-dock-submit") as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("responsive-tier state machine", () => {
  it("maps exact 600 / 860 / 1180 width boundaries and height flags", () => {
    expect(resolveWidthTier(599)).toBe("phone");
    expect(resolveWidthTier(600)).toBe("narrow");
    expect(resolveWidthTier(859)).toBe("narrow");
    expect(resolveWidthTier(860)).toBe("medium");
    expect(resolveWidthTier(1179)).toBe("medium");
    expect(resolveWidthTier(1180)).toBe("wide");

    const shortSnap = resolveResponsiveSnapshot({ width: 667, height: 375, coarse: true });
    expect(shortSnap.isPhone).toBe(true);
    expect(shortSnap.isShortHeight).toBe(true);
    expect(shortSnap.isUltraCompactHeight).toBe(true);
  });

  it("auto-collapses right panel below 1180, keeps savedRightPanel through short landscape, closes drawers, and restores on wide return", () => {
    const wide = resolveResponsiveSnapshot({ width: 1440, height: 900, coarse: false });
    const medium = resolveResponsiveSnapshot({ width: 960, height: 720, coarse: false });
    const narrow = resolveResponsiveSnapshot({ width: 680, height: 720, coarse: false });
    const shortLand = resolveResponsiveSnapshot({ width: 667, height: 375, coarse: true });

    let state: ResponsiveFoldState<"files" | "diff"> = {
      rightOpen: true,
      rightSheetOpen: false,
      rightTab: "files",
      savedRightPanel: null,
      navOpen: true,
    };

    state = stepResponsiveShellFold(wide, medium, state);
    expect(state.rightOpen).toBe(false);
    expect(state.savedRightPanel).toBe("files");
    expect(state.navOpen).toBe(false);

    state = stepResponsiveShellFold(medium, narrow, { ...state, navOpen: true, rightSheetOpen: true });
    expect(state.rightOpen).toBe(false);
    expect(state.rightSheetOpen).toBe(false);
    expect(state.navOpen).toBe(false);
    expect(state.savedRightPanel).toBe("files");

    state = stepResponsiveShellFold(narrow, shortLand, { ...state, navOpen: true, rightSheetOpen: true });
    expect(state.rightOpen).toBe(false);
    expect(state.rightSheetOpen).toBe(false);
    expect(state.navOpen).toBe(false);
    expect(state.savedRightPanel).toBe("files");

    state = stepResponsiveShellFold(shortLand, wide, state);
    expect(state.rightOpen).toBe(true);
    expect(state.rightTab).toBe("files");
    expect(state.savedRightPanel).toBeNull();
  });

  it("closes drawer and right sheet on phone rotations and narrow-to-medium widening", () => {
    const land667 = resolveResponsiveSnapshot({ width: 667, height: 375, coarse: true });
    const port375 = resolveResponsiveSnapshot({ width: 375, height: 667, coarse: true });
    const land590 = resolveResponsiveSnapshot({ width: 590, height: 390, coarse: true });
    const port390 = resolveResponsiveSnapshot({ width: 390, height: 590, coarse: true });
    const narrow = resolveResponsiveSnapshot({ width: 680, height: 720, coarse: false });
    const medium = resolveResponsiveSnapshot({ width: 960, height: 720, coarse: false });

    const base: ResponsiveFoldState<"files" | "diff"> = {
      rightOpen: false,
      rightSheetOpen: true,
      rightTab: "diff",
      savedRightPanel: "files",
      navOpen: true,
    };

    expect(stepResponsiveShellFold(land667, port375, base)).toMatchObject({
      navOpen: false,
      rightSheetOpen: false,
      savedRightPanel: "files",
    });
    expect(stepResponsiveShellFold(land590, port390, base)).toMatchObject({
      navOpen: false,
      rightSheetOpen: false,
      savedRightPanel: "files",
    });
    expect(stepResponsiveShellFold(narrow, medium, base)).toMatchObject({
      navOpen: false,
      rightSheetOpen: false,
      savedRightPanel: "files",
    });
  });

  it("resets savedRightPanel on thread switch and explicit right panel opens", () => {
    useLayoutStore.setState({
      activeRightSessionId: "s1",
      savedRightPanel: "files",
      rightOpen: false,
      rightSheetOpen: false,
    });
    useLayoutStore.getState().setActiveRightSessionId("s2");
    expect(useLayoutStore.getState().savedRightPanel).toBeNull();

    useLayoutStore.setState({ savedRightPanel: "files" });
    useLayoutStore.getState().openRightTab("details");
    expect(useLayoutStore.getState().savedRightPanel).toBeNull();

    useLayoutStore.setState({ savedRightPanel: "files" });
    useLayoutStore.getState().openFileInPanel("s2", "a.ts");
    expect(useLayoutStore.getState().savedRightPanel).toBeNull();
  });

  it("detects virtual keyboard height only on phone or coarse viewports without pinch-zoom", () => {
    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        scale: 1,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 480, keyboardOpen: true });

    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        scale: 1.5,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 844, keyboardOpen: false });

    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        scale: 1,
        isPhoneOrCoarse: false,
      }),
    ).toEqual({ visualViewportHeight: 844, keyboardOpen: false });
  });
});
