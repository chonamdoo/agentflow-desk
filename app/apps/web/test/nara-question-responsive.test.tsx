import {
  type AssistantGenuiBlock,
  type Item,
  type ItemOf,
  type SessionSnapshot,
  type Snapshot,
  UserQuestion,
} from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { A2UiComposableCard } from "@/components/a2ui/composable-card";
import {
  buildAllQuestionAnswers,
  classifyRespondError,
  decisionBlockKey,
  effectiveQuestionAnswer,
  formatA2UiMessagesReply,
  formatQuestionSideChatPrompt,
  fromUserQuestionItem,
  initialSelectionsFromA2Ui,
  matchesA2UiExpressReply,
  NaraQuestionDock,
  parseA2UiExpressQuestionCard,
  shouldHandleQuestionShortcut,
  stripRecommendedLabel,
} from "@/components/nara";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { ThreadView } from "@/components/thread/thread-view";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import {
  type ResponsiveFoldState,
  resolveResponsiveSnapshot,
  resolveWidthTier,
  stepResponsiveShellFold,
} from "@/lib/responsive-tier";
import { computeVirtualViewportState, useVirtualViewport } from "@/lib/viewport";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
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

  it("uses collision-free decisionBlockKey and __proto__-safe initialSelectionsFromA2Ui", () => {
    expect(decisionBlockKey("a:b", "c")).not.toBe(decisionBlockKey("a", "b:c"));

    const protoDataModel: Record<string, unknown> = {};
    Object.defineProperty(protoDataModel, "__proto__", {
      value: ["opt1"],
      enumerable: true,
      configurable: true,
    });
    const protoCard = {
      version: "1.0",
      surfaceId: "proto-s",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["__proto__", "toString", "btn"] },
        {
          id: "__proto__",
          component: "ChoicePicker",
          label: "Proto?",
          options: [{ id: "opt1", label: "One" }],
          value: { "@path": "/__proto__" },
          variant: "multipleSelection",
        },
        {
          id: "toString",
          component: "ChoicePicker",
          label: "Inherited?",
          options: [{ id: "opt2", label: "Two" }],
          value: { "@path": "/toString" },
        },
        {
          id: "btn",
          component: "Button",
          label: "보내기",
          action: { event: { name: "choice.submit", context: {} } },
        },
      ],
      dataModel: protoDataModel,
    };
    const parsed = parseA2UiExpressQuestionCard(protoCard);
    expect(parsed).not.toBeNull();
    const selections = initialSelectionsFromA2Ui(protoCard, parsed!);
    expect(Object.getPrototypeOf(selections)).toBe(Object.prototype);
    expect(Object.hasOwn(selections, "__proto__")).toBe(true);
    expect(selections["__proto__"]).toEqual(["opt1"]);
    expect(Object.hasOwn(selections, "toString")).toBe(false);
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
  });

  it("matches only structured Express replies and ignores unrelated user messages", () => {
    const parsed = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const reply = formatA2UiMessagesReply(parsed, {
      order: ["web"],
      screens: ["chat", "ask"],
      when: ["all"],
    });
    expect(matchesA2UiExpressReply(parsed, reply)).toBe(true);
    expect(
      matchesA2UiExpressReply(
        parsed,
        "앱 화면 맞추기\n어느 앱부터 맞출까요?: 직접\n입력\n어느 화면을 넣을까요?: 대화\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
      ),
    ).toBe(true);
    expect(matchesA2UiExpressReply(parsed, "그냥 먼저 진행해 주세요")).toBe(false);
    expect(
      matchesA2UiExpressReply(
        parsed,
        "앱 화면 맞추기\n어느 앱부터 맞출까요?: \n어느 화면을 넣을까요?: 대화\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
      ),
    ).toBe(false);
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
    expect(shouldHandleQuestionShortcut({ key: "2", target: { tagName: "INPUT" } }, baseCtx)).toBe(
      false,
    );
    expect(
      shouldHandleQuestionShortcut({ key: "1", target: { isContentEditable: true } }, baseCtx),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut(
        {
          key: "2",
          target: { tagName: "SPAN", closest: (s) => (s.includes("contenteditable") ? {} : null) },
        },
        baseCtx,
      ),
    ).toBe(false);
    expect(
      shouldHandleQuestionShortcut(
        { key: "1" },
        { ...baseCtx, activeElement: { tagName: "TEXTAREA" } },
      ),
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
    expect(screen.getByTestId("question-dock-submit").textContent).toBe("답변 보내기");
    fireEvent.click(screen.getByTestId("question-dock-option-1"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    expect(onSubmit).toHaveBeenCalledWith({
      order: ["web"],
      screens: ["chat", "ask"],
      when: ["all"],
    });
  });

  it("renders header number/mode/collapse only, placeholder-only '기타 답변' input inside one card, footer prev hidden on first step, and hides input when free text is disallowed", () => {
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const onSubmit = vi.fn();
    render(<NaraQuestionDock payload={payload} onSubmit={onSubmit} />);

    const card = screen.getByTestId("nara-question-card");
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 1 / 3");
    expect(screen.getByTestId("question-dock-selection-mode").textContent).toBe("하나 선택");
    expect(screen.getByTestId("question-dock-toggle").getAttribute("aria-label")).toBe(
      "질문 1 / 3, 하나 선택, 접기",
    );
    expect(screen.queryByTestId("question-dock-prev")).toBeNull();
    expect(screen.queryByTestId("question-dock-next")).toBeNull();
    expect(screen.queryByTestId("question-dock-other-label")).toBeNull();

    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    expect(card.contains(input)).toBe(true);
    expect(input.getAttribute("placeholder")).toBe("기타 답변");
    expect(input.getAttribute("aria-label")).toBe("기타 답변");

    fireEvent.change(input, { target: { value: "첫째 줄\n둘째 줄" } });
    expect(input.getAttribute("aria-label")).toBe("기타 답변");
    expect(screen.getByTestId("question-dock-other-hint").textContent).toBe("입력한 답만 사용");
    expect(screen.getByTestId("question-dock-option-0").getAttribute("data-dim")).toBe("true");

    fireEvent.click(screen.getByTestId("question-dock-submit"));
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 2 / 3");
    expect(screen.getByTestId("question-dock-selection-mode").textContent).toBe("여러 개 선택");
    expect(screen.getByTestId("question-dock-input")).not.toBe(input);
    const prev = screen.getByTestId("question-dock-prev");
    expect(card.contains(prev)).toBe(true);
    expect(onSubmit).not.toHaveBeenCalled();

    fireEvent.click(prev);
    expect((screen.getByTestId("question-dock-input") as HTMLTextAreaElement).value).toBe(
      "첫째 줄\n둘째 줄",
    );
    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    expect(screen.queryByTestId("question-dock-input")).toBeNull();
    expect(screen.queryByTestId("question-dock-submit")).toBeNull();
    expect(onSubmit).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    expect((screen.getByTestId("question-dock-input") as HTMLTextAreaElement).value).toBe(
      "첫째 줄\n둘째 줄",
    );

    const noFreeTextPayload = {
      ...payload,
      questions: [{ ...payload.questions[0]!, allowFreeText: false }],
    };
    const second = render(<NaraQuestionDock payload={noFreeTextPayload} onSubmit={vi.fn()} />);
    expect(second.container.querySelector('[data-testid="question-dock-input"]')).toBeNull();

    const failedRender = render(
      <NaraQuestionDock payload={payload} errorText="전송 실패" onSubmit={vi.fn()} />,
    );
    const failedToggle = failedRender.getAllByTestId("question-dock-toggle").at(-1)!;
    fireEvent.click(failedToggle);
    expect(failedRender.getByTestId("question-dock-collapsed-status").textContent).toBe("오류");
    expect(
      failedRender.getAllByTestId("question-dock-toggle").at(-1)?.getAttribute("aria-label"),
    ).toContain("오류");
  });

  it("preserves newlines and blocks Enter advance during IME composition, Shift+Enter, or coarse pointer", () => {
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const onSubmit = vi.fn();
    render(<NaraQuestionDock payload={payload} onSubmit={onSubmit} />);

    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    const longSpaceless = "a".repeat(120);
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.change(input, { target: { value: `한글줄1\n${longSpaceless}` } });
    fireEvent.compositionStart(input);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 1 / 3");

    fireEvent.click(screen.getByTestId("question-dock-submit"));
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 2 / 3");
    act(() => {
      fireEvent.keyDown(window, { key: "1" });
    });
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByTestId("question-dock-prev"));

    const restoredInput = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    fireEvent.compositionStart(restoredInput);
    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    const expandedInput = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    fireEvent.keyDown(expandedInput, { key: "Enter", shiftKey: true });
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 1 / 3");

    fireEvent.change(expandedInput, { target: { value: "" } });
    expect(screen.getByTestId("question-dock-option-0").getAttribute("aria-checked")).toBe("true");
    fireEvent.change(expandedInput, { target: { value: `한글줄1\n${longSpaceless}` } });
    fireEvent.keyDown(expandedInput, { key: "Enter" });
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 2 / 3");
    expect(onSubmit).not.toHaveBeenCalled();

    const originalMatchMedia = window.matchMedia;
    window.matchMedia = ((query: string) => ({
      matches: query.includes("pointer: coarse"),
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    })) as typeof window.matchMedia;
    try {
      const mobileRender = render(<NaraQuestionDock payload={payload} onSubmit={vi.fn()} />);
      const mobileInput = mobileRender
        .getAllByTestId("question-dock-input")
        .at(-1) as HTMLTextAreaElement;
      fireEvent.change(mobileInput, { target: { value: "모바일 입력" } });
      fireEvent.keyDown(mobileInput, { key: "Enter" });
      expect(mobileRender.getAllByTestId("question-dock-header").at(-1)?.textContent).toBe(
        "질문 1 / 3",
      );
    } finally {
      window.matchMedia = originalMatchMedia;
    }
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

  it("allows local next-step advance while offline and blocks only final submit and read-only actions", () => {
    const onSubmit = vi.fn();
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const { rerender } = render(<NaraQuestionDock payload={payload} offline onSubmit={onSubmit} />);

    const opt0 = screen.getByTestId("question-dock-option-0") as HTMLButtonElement;
    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    const submit = screen.getByTestId("question-dock-submit") as HTMLButtonElement;
    expect(opt0.disabled).toBe(false);
    expect(input.disabled).toBe(false);
    expect(submit.disabled).toBe(true);
    expect(screen.getByTestId("question-dock-offline")).toBeTruthy();

    fireEvent.click(opt0);
    expect(opt0.getAttribute("aria-checked")).toBe("true");
    expect(submit.textContent).toBe("다음");
    expect(submit.disabled).toBe(false);

    fireEvent.click(submit);
    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 2 / 3");
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    expect(screen.getByTestId("question-dock-header").textContent).toBe("질문 3 / 3");
    expect(screen.getByTestId("question-dock-submit").textContent).toBe("답변 보내기");
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    expect((screen.getByTestId("question-dock-submit") as HTMLButtonElement).disabled).toBe(true);
    expect(onSubmit).not.toHaveBeenCalled();

    rerender(
      <NaraQuestionDock payload={payload} disabledReason="보기 전용 연결" onSubmit={onSubmit} />,
    );
    expect((screen.getByTestId("question-dock-option-0") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("question-dock-input") as HTMLTextAreaElement).disabled).toBe(true);
    expect((screen.getByTestId("question-dock-submit") as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps older unsubmitted Express cards visible after an unrelated message and hides matched replies", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const sessionId = "s-express-visibility";
    const threadId = `th-${sessionId}`;
    const ts = "2026-12-28T05:00:00.000Z";
    const session = makeSession({
      id: sessionId,
      projectId: baseSnap.projects[0]?.id ?? "p-storefront",
      role: "agent",
      status: "idle",
      provider: "codex",
      purpose: "Express inline visibility",
      workKey: `issue:${sessionId}`,
      rootThreadId: threadId,
    });
    const record = (position: number, item: Item): SessionSnapshot["items"][number] => ({
      sessionId,
      threadId,
      turnId: "t-1",
      position,
      createdAt: ts,
      updatedAt: ts,
      item,
    });
    const answeredCard = {
      ...structuredClone(FLAT_MULTI_EXPRESS),
      surfaceId: "express-answered",
    };
    const unansweredCard = {
      ...structuredClone(FLAT_MULTI_EXPRESS),
      surfaceId: "express-open",
      components: [
        { id: "root", component: "Card", child: "c1" },
        { id: "c1", component: "Column", children: ["title", "pick", "send"] },
        { id: "title", component: "Text", text: "보류된 질문", variant: "h3" },
        {
          id: "pick",
          component: "ChoicePicker",
          label: "어떤 방식으로 둘까요?",
          options: [
            { id: "keep", label: "그대로 두기" },
            { id: "later", label: "나중에 결정" },
          ],
          value: { "@path": "/pick" },
        },
        {
          id: "send",
          component: "Button",
          label: "보내기",
          action: { event: { name: "choice.submit", context: { pick: { "@path": "/pick" } } } },
        },
      ],
      dataModel: { pick: "" },
    };
    const client = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
      }),
      getSessionSnapshot: async (): Promise<SessionSnapshot> => ({
        session,
        seq: 4,
        earlierTurns: 0,
        threads: [
          {
            id: threadId,
            sessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: ts,
          },
        ],
        turns: [
          {
            id: "t-1",
            threadId,
            sessionId,
            status: "completed",
            kind: "work",
            startedAt: ts,
            completedAt: ts,
            error: null,
          },
        ],
        items: [
          record(0, {
            id: "a-answered",
            kind: "assistant_message",
            status: "completed",
            text: "첫 질문입니다.",
            genuiBlocks: [
              {
                blockId: "b-answered",
                fenceIndex: 0,
                block: {
                  kind: "choice_list",
                  title: "앱 화면 맞추기",
                  options: [{ id: "web", label: "웹" }],
                },
                a2ui: answeredCard as unknown as AssistantGenuiBlock["a2ui"],
              },
            ],
          }),
          record(1, {
            id: "u-answer",
            kind: "user_message",
            status: "completed",
            input: {
              text: "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
              attachments: [],
            },
          }),
          record(2, {
            id: "a-unanswered",
            kind: "assistant_message",
            status: "completed",
            text: "둘째 질문입니다.",
            genuiBlocks: [
              {
                blockId: "b-open",
                fenceIndex: 0,
                block: {
                  kind: "choice_list",
                  title: "보류된 질문",
                  options: [
                    { id: "keep", label: "그대로 두기" },
                    { id: "later", label: "나중에 결정" },
                  ],
                },
                a2ui: unansweredCard as unknown as AssistantGenuiBlock["a2ui"],
              },
            ],
          }),
          record(3, {
            id: "u-unrelated",
            kind: "user_message",
            status: "completed",
            input: { text: "잠깐 다른 이야기부터 할게요", attachments: [] },
          }),
        ],
      }),
    };

    const origRO = globalThis.ResizeObserver;
    const rect = {
      x: 0,
      y: 0,
      top: 0,
      left: 0,
      right: 800,
      bottom: 900,
      width: 800,
      height: 900,
      toJSON: () => ({}),
    } as DOMRect;
    const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(rect);
    const clientHeightSpy = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockReturnValue(900);
    globalThis.ResizeObserver = class {
      constructor(private readonly cb: ResizeObserverCallback) {}
      observe(target: Element) {
        this.cb(
          [{ target, contentRect: rect } as ResizeObserverEntry],
          this as unknown as ResizeObserver,
        );
      }
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    try {
      renderWithClient(<ThreadView sessionId={sessionId} />, client, { withRouter: true });
      await waitFor(() => {
        expect(screen.getByText("둘째 질문입니다.")).toBeTruthy();
      });
      await waitFor(() => {
        expect(screen.getAllByTestId("session-inline-decision")).toHaveLength(1);
      });
      expect(screen.getByText("보류된 질문")).toBeTruthy();
      expect(screen.queryByText("앱 화면 맞추기")).toBeNull();
    } finally {
      globalThis.ResizeObserver = origRO;
      clientHeightSpy.mockRestore();
      rectSpy.mockRestore();
      useTranscriptsStore.setState({
        byId: {},
        subagentStopStatus: {},
        lruOrder: [],
        activeSessionId: null,
        pinnedIds: {},
        evictedCount: 0,
      });
    }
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

    state = stepResponsiveShellFold(medium, narrow, {
      ...state,
      navOpen: true,
      rightSheetOpen: true,
    });
    expect(state.rightOpen).toBe(false);
    expect(state.rightSheetOpen).toBe(false);
    expect(state.navOpen).toBe(false);
    expect(state.savedRightPanel).toBe("files");

    state = stepResponsiveShellFold(narrow, shortLand, {
      ...state,
      navOpen: true,
      rightSheetOpen: true,
    });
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

  it("detects both iOS Safari and Android resizes-content keyboards and reports visualViewportOffsetTop", () => {
    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        visualOffsetTop: 64,
        scale: 1,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 480, visualViewportOffsetTop: 64, keyboardOpen: true });

    expect(
      computeVirtualViewportState({
        innerHeight: 480,
        visualHeight: 480,
        visualOffsetTop: 0,
        restingHeight: 844,
        editableFocused: true,
        scale: 1,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 480, visualViewportOffsetTop: 0, keyboardOpen: true });

    expect(
      computeVirtualViewportState({
        innerHeight: 480,
        visualHeight: 480,
        restingHeight: 844,
        editableFocused: false,
        scale: 1,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 480, visualViewportOffsetTop: 0, keyboardOpen: false });

    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        visualOffsetTop: 64,
        scale: 1.5,
        isPhoneOrCoarse: true,
      }),
    ).toEqual({ visualViewportHeight: 844, visualViewportOffsetTop: 0, keyboardOpen: false });

    expect(
      computeVirtualViewportState({
        innerHeight: 844,
        visualHeight: 480,
        visualOffsetTop: 32,
        scale: 1,
        isPhoneOrCoarse: false,
      }),
    ).toEqual({ visualViewportHeight: 844, visualViewportOffsetTop: 0, keyboardOpen: false });
  });

  it("tracks restingHeight per width in useVirtualViewport and resets on width change", () => {
    const origWidth = Object.getOwnPropertyDescriptor(window, "innerWidth");
    const origHeight = Object.getOwnPropertyDescriptor(window, "innerHeight");
    const origVv = Object.getOwnPropertyDescriptor(window, "visualViewport");
    const vvTarget = new EventTarget();
    const vv = {
      height: 844,
      width: 390,
      scale: 1,
      offsetTop: 0,
      offsetLeft: 0,
      pageTop: 0,
      pageLeft: 0,
      addEventListener: vvTarget.addEventListener.bind(vvTarget),
      removeEventListener: vvTarget.removeEventListener.bind(vvTarget),
      dispatchEvent: vvTarget.dispatchEvent.bind(vvTarget),
    };
    const setSize = (w: number, h: number) => {
      Object.defineProperty(window, "innerWidth", { configurable: true, get: () => w });
      Object.defineProperty(window, "innerHeight", { configurable: true, get: () => h });
      vv.width = w;
      vv.height = h;
    };
    setSize(390, 844);
    Object.defineProperty(window, "visualViewport", { configurable: true, get: () => vv });

    function Probe() {
      const state = useVirtualViewport();
      return (
        <div>
          <span data-testid="vv-open">{String(state.keyboardOpen)}</span>
          <span data-testid="vv-h">{state.visualViewportHeight}</span>
          <span data-testid="vv-top">{state.visualViewportOffsetTop}</span>
          <textarea data-testid="vv-input" />
          <textarea data-testid="vv-input-2" />
        </div>
      );
    }

    vi.useFakeTimers();
    try {
      render(<Probe />);
      expect(screen.getByTestId("vv-open").textContent).toBe("false");

      const input = screen.getByTestId("vv-input") as HTMLTextAreaElement;
      const input2 = screen.getByTestId("vv-input-2") as HTMLTextAreaElement;
      act(() => {
        input.focus();
        setSize(390, 460);
        vv.dispatchEvent(new Event("resize"));
        window.dispatchEvent(new Event("resize"));
        vi.advanceTimersByTime(150);
      });
      expect(screen.getByTestId("vv-open").textContent).toBe("true");
      expect(screen.getByTestId("vv-h").textContent).toBe("460");

      act(() => {
        input.blur();
        vi.advanceTimersByTime(250);
      });
      expect(screen.getByTestId("vv-open").textContent).toBe("false");

      act(() => {
        input2.focus();
        vi.advanceTimersByTime(250);
      });
      expect(screen.getByTestId("vv-open").textContent).toBe("true");
      expect(screen.getByTestId("vv-h").textContent).toBe("460");

      act(() => {
        setSize(844, 390);
        vv.dispatchEvent(new Event("resize"));
        window.dispatchEvent(new Event("resize"));
        vi.advanceTimersByTime(150);
      });
      expect(screen.getByTestId("vv-open").textContent).toBe("false");
    } finally {
      vi.useRealTimers();
      if (origWidth) Object.defineProperty(window, "innerWidth", origWidth);
      if (origHeight) Object.defineProperty(window, "innerHeight", origHeight);
      if (origVv) Object.defineProperty(window, "visualViewport", origVv);
    }
  });

  it("formats side_chat follow-up with only original question, options, and follow-up text", () => {
    const payload = parseA2UiExpressQuestionCard(FLAT_MULTI_EXPRESS)!;
    const prompt = formatQuestionSideChatPrompt(payload, 0, "장문 추가 질문\n둘째 줄");
    expect(prompt).toContain("[원래 질문]");
    expect(prompt).toContain(payload.questions[0]!.question);
    expect(prompt).toContain("선택지:");
    expect(prompt).toContain("[추가 질문]\n장문 추가 질문\n둘째 줄");
    expect(prompt).not.toContain("기타 답변");
  });
});
