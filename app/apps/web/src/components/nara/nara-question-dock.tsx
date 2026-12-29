import {
  Bell,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Minus,
  Square,
  X,
} from "lucide-react";
import {
  type KeyboardEvent,
  useCallback,
  useId,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { toast } from "sonner";
import { hasOpenModalDialog } from "@/lib/focus-safety";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { AskCheckFirstButton } from "./nara-ask";
import {
  buildAllQuestionAnswers,
  effectiveQuestionAnswer,
  findFirstUnansweredIndex,
  formatQuestionCollapsedSummary,
  getQuestionFormatError,
  QUESTION_CHECK_FAILED_NOTICE,
  QUESTION_CHECKING_NOTICE,
  QUESTION_UNKNOWN_OUTCOME_NOTICE,
  type QuestionCheckFirstState,
  type QuestionDockItem,
  type QuestionDockPayload,
  resolveAnswerLabels,
  shouldHandleQuestionShortcut,
} from "./question-dock-model";

function questionGroupProps(question: QuestionDockItem) {
  return {
    role: question.multiSelect ? "group" : "radiogroup",
    "aria-label": question.question,
  };
}

function questionOptionProps(question: QuestionDockItem, checked: boolean) {
  return {
    role: question.multiSelect ? "checkbox" : "radio",
    "aria-checked": checked,
  };
}

function subscribeCoarsePointer(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
  const list = window.matchMedia("(pointer: coarse)");
  list.addEventListener?.("change", onChange);
  return () => list.removeEventListener?.("change", onChange);
}

function readCoarsePointer(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia("(pointer: coarse)").matches;
}

export function useIsCoarsePointer(): boolean {
  return useSyncExternalStore(subscribeCoarsePointer, readCoarsePointer, () => false);
}

export function NaraQuestionClosedNotice({
  text = "질문이 닫혔어요. 이어서 하려면 대화로 답해 주세요.",
  className,
}: {
  text?: string;
  className?: string;
}) {
  return (
    <p
      role="status"
      data-part="ask"
      data-state="closed"
      data-testid="question-dock-closed"
      className={cn(
        "flex min-h-9 items-center gap-3 text-[length:var(--t-body)] text-[var(--fg3)]",
        className,
      )}
    >
      <Bell className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span>{text}</span>
    </p>
  );
}

export function NaraQuestionAnsweredSummary({
  payload,
  answers,
  status = "completed",
  decidedBy,
  className,
}: {
  payload: QuestionDockPayload;
  answers: Readonly<Record<string, readonly string[]>>;
  status?: "completed" | "cancelled" | "declined";
  decidedBy?: string;
  className?: string;
}) {
  const Mark = status === "completed" ? Check : status === "declined" ? X : Minus;
  return (
    <div
      data-part="msg"
      data-state="done"
      data-testid="answered-question-card"
      className={cn(
        "flex min-w-0 max-w-full flex-col gap-3 rounded-[var(--r-xl)] bg-[var(--s2)] px-4 py-2.5 text-[length:var(--t-body)] text-[var(--fg)]",
        className,
      )}
    >
      <dl className="flex min-w-0 max-w-full flex-col gap-3">
        {payload.questions.map((question) => {
          const rawValues = Object.hasOwn(answers, question.id) ? (answers[question.id] ?? []) : [];
          const labels = resolveAnswerLabels(question, rawValues);
          return (
            <div key={question.id} className="flex min-w-0 gap-2">
              <Mark
                aria-hidden="true"
                className={cn(
                  "mt-0.5 size-3.5 shrink-0",
                  status === "completed" ? "text-[var(--done)]" : "text-[var(--fg3)]",
                )}
              />
              <div className="min-w-0 flex-1">
                <dt className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg3)] [overflow-wrap:anywhere]">
                  {question.question}
                </dt>
                <dd className="mt-0.5 min-w-0 max-w-full whitespace-pre-wrap [overflow-wrap:anywhere] text-[length:var(--t-body)] text-[var(--fg)]">
                  {labels.length > 0 ? labels.join(", ") : "—"}
                </dd>
              </div>
            </div>
          );
        })}
      </dl>
      {decidedBy === "pm" && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">프로젝트 매니저가 답했어요</p>
      )}
      {status === "cancelled" && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {payload.mcpServer ? `닫음: ${payload.mcpServer}로 보낸 내용 없음` : "닫음"}
        </p>
      )}
      {status === "declined" && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {payload.mcpServer ? `거절함: ${payload.mcpServer}로 보낸 내용 없음` : "거절함"}
        </p>
      )}
    </div>
  );
}

function bindQuestionScroll(node: HTMLDivElement | null) {
  if (!node) return;
  const measure = () => {
    const { clientHeight, scrollHeight, scrollTop } = node;
    const travel = scrollHeight - clientHeight;
    const overlay = node.offsetWidth === node.clientWidth && clientHeight > 0 && travel > 1;
    node.style.setProperty(
      "--question-visible",
      overlay ? `${(100 * clientHeight) / scrollHeight}%` : "0%",
    );
    node.style.setProperty("--question-offset", overlay ? `${(100 * scrollTop) / travel}%` : "0%");
  };
  const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
  observer?.observe(node);
  for (const child of node.children) observer?.observe(child);
  node.addEventListener("scroll", measure, { passive: true });
  measure();
  return () => {
    observer?.disconnect();
    node.removeEventListener("scroll", measure);
  };
}

export interface NaraQuestionDockProps {
  readonly payload: QuestionDockPayload;
  readonly initialSelections?: Readonly<Record<string, readonly string[]>>;
  readonly pending?: boolean;
  readonly offline?: boolean;
  readonly disabledReason?: string | null;
  readonly errorText?: string | null;
  readonly unknownOutcome?: boolean;
  readonly checkFirstState?: QuestionCheckFirstState;
  readonly checkFirstMessage?: string | null;
  readonly submitLabelOverride?: string;
  readonly mode?: "docked" | "standalone";
  readonly onSubmit: (answers: Record<string, string[]>) => void;
  readonly onCheckFirst?: () => void;
  readonly onCancel?: () => void;
  readonly onStop?: () => void;
  readonly onExpandedChange?: (expanded: boolean) => void;
  readonly onStepChange?: (stepIndex: number) => void;
  readonly className?: string;
}

export function NaraQuestionDock({
  payload,
  initialSelections,
  pending = false,
  offline = false,
  disabledReason = null,
  errorText = null,
  unknownOutcome = false,
  checkFirstState = "idle",
  checkFirstMessage = null,
  submitLabelOverride,
  mode = "docked",
  onSubmit,
  onCheckFirst,
  onCancel,
  onStop,
  onExpandedChange,
  onStepChange,
  className,
}: NaraQuestionDockProps) {
  const viewport = useViewport();
  const coarsePointer = useIsCoarsePointer();
  const errorId = useId();
  const isPhone = viewport.phone;
  const showNumericBadges = !isPhone && !coarsePointer;
  const isMultiQuestion = payload.questions.length > 1;

  const [stepIndex, setStepIndex] = useState(0);
  const [collapsed, setCollapsed] = useState(false);
  const [composing, setComposing] = useState(false);
  const [singleSelectNotice, setSingleSelectNotice] = useState<string | null>(null);
  const [selectedByQuestion, setSelectedByQuestion] = useState<ReadonlyMap<string, string[]>>(
    () => {
      const seeded = new Map<string, string[]>();
      if (initialSelections) {
        for (const [key, values] of Object.entries(initialSelections)) {
          seeded.set(key, [...values]);
        }
      }
      return seeded;
    },
  );
  const [freeTextByQuestion, setFreeTextByQuestion] = useState<ReadonlyMap<string, string>>(
    () => new Map(),
  );

  const selectedRecord = useMemo(
    () => Object.fromEntries(selectedByQuestion),
    [selectedByQuestion],
  );
  const freeTextRecord = useMemo(
    () => Object.fromEntries(freeTextByQuestion),
    [freeTextByQuestion],
  );

  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const shortcutHandlerRef = useRef<(event: globalThis.KeyboardEvent) => void>(() => {});

  const safeStep = Math.min(Math.max(stepIndex, 0), Math.max(payload.questions.length - 1, 0));
  const currentQuestion: QuestionDockItem | undefined = payload.questions[safeStep];
  const isLastStep = safeStep === payload.questions.length - 1;
  const locked = pending || Boolean(disabledReason);
  const inputLocked = locked || unknownOutcome;
  const submitBlocked = inputLocked || offline;
  const primaryBlocked = inputLocked || (isLastStep && offline);

  const currentSelected = currentQuestion ? (selectedByQuestion.get(currentQuestion.id) ?? []) : [];
  const currentFreeText = currentQuestion ? (freeTextByQuestion.get(currentQuestion.id) ?? "") : "";

  const syncTextareaHeight = useCallback((el: HTMLTextAreaElement | null) => {
    if (!el) return;
    if (
      typeof CSS !== "undefined" &&
      typeof CSS.supports === "function" &&
      CSS.supports("field-sizing", "content")
    ) {
      return;
    }
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, []);

  const bindTextareaRef = useCallback(
    (node: HTMLTextAreaElement | null) => {
      textareaRef.current = node;
      if (!node) {
        setComposing(false);
        return;
      }
      syncTextareaHeight(node);
      if (
        typeof CSS !== "undefined" &&
        typeof CSS.supports === "function" &&
        CSS.supports("field-sizing", "content")
      ) {
        return;
      }
      if (typeof ResizeObserver === "undefined") return;
      let lastWidth = node.getBoundingClientRect().width;
      let rafId = 0;
      const observer = new ResizeObserver(() => {
        const nextWidth = node.getBoundingClientRect().width;
        if (nextWidth === lastWidth) return;
        lastWidth = nextWidth;
        if (rafId) cancelAnimationFrame(rafId);
        rafId = requestAnimationFrame(() => {
          rafId = 0;
          syncTextareaHeight(node);
        });
      });
      observer.observe(node);
      return () => {
        if (rafId) cancelAnimationFrame(rafId);
        observer.disconnect();
        textareaRef.current = null;
        setComposing(false);
      };
    },
    [syncTextareaHeight],
  );
  const currentEffective = currentQuestion
    ? effectiveQuestionAnswer(currentQuestion, currentSelected, currentFreeText)
    : [];
  const singleTextOverride =
    currentQuestion?.allowFreeText === true &&
    !currentQuestion.multiSelect &&
    currentFreeText.trim().length > 0;
  const currentFormatError = currentQuestion
    ? getQuestionFormatError(currentQuestion, currentFreeText)
    : undefined;
  const anyFormatError = payload.questions.some(
    (q) => getQuestionFormatError(q, freeTextByQuestion.get(q.id)) !== undefined,
  );
  const canAdvance =
    currentEffective.length > 0 && !currentFormatError && !(isLastStep && anyFormatError);

  const collapsedSummary = useMemo(
    () => formatQuestionCollapsedSummary(payload, selectedRecord, freeTextRecord),
    [payload, selectedRecord, freeTextRecord],
  );

  const goToStep = useCallback(
    (nextStep: number) => {
      const clamped = Math.min(Math.max(nextStep, 0), Math.max(payload.questions.length - 1, 0));
      setStepIndex(clamped);
      onStepChange?.(clamped);
      setComposing(false);
      setSingleSelectNotice(null);
      optionRefs.current = [];
    },
    [onStepChange, payload.questions.length],
  );

  const toggleCollapsed = useCallback(() => {
    setComposing(false);
    setSingleSelectNotice(null);
    setCollapsed((prev) => {
      const next = !prev;
      onExpandedChange?.(!next);
      return next;
    });
  }, [onExpandedChange]);

  const toggleOption = useCallback(
    (question: QuestionDockItem, optionId: string) => {
      if (inputLocked) return;
      const typed = (freeTextByQuestion.get(question.id) ?? "").trim();
      if (!question.multiSelect && question.allowFreeText && typed.length > 0) {
        setSingleSelectNotice("적은 글을 지우면 고를 수 있어요");
        toast("적은 글을 지우면 고를 수 있어요");
        return;
      }
      setSingleSelectNotice(null);
      setSelectedByQuestion((prev) => {
        const current = prev.get(question.id) ?? [];
        const nextValues = question.multiSelect
          ? current.includes(optionId)
            ? current.filter((id) => id !== optionId)
            : [...current, optionId]
          : [optionId];
        const next = new Map(prev);
        next.set(question.id, nextValues);
        return next;
      });
    },
    [freeTextByQuestion, inputLocked],
  );

  const handleAdvanceOrSubmit = useCallback(() => {
    if (inputLocked || !currentQuestion) return;
    if (currentEffective.length === 0 || currentFormatError) return;
    if (!isLastStep) {
      goToStep(safeStep + 1);
      requestAnimationFrame(() => {
        const nextTarget = optionRefs.current[0] ?? textareaRef.current;
        nextTarget?.focus({ preventScroll: true });
      });
      return;
    }
    if (offline) return;
    const missingIndex = findFirstUnansweredIndex(payload, selectedRecord, freeTextRecord);
    if (missingIndex >= 0) {
      goToStep(missingIndex);
      setCollapsed(false);
      onExpandedChange?.(true);
      toast(`${missingIndex + 1}번 질문에 아직 답하지 않았어요`);
      return;
    }
    if (anyFormatError) return;
    onSubmit(buildAllQuestionAnswers(payload, selectedRecord, freeTextRecord));
  }, [
    anyFormatError,
    currentEffective.length,
    currentFormatError,
    currentQuestion,
    freeTextRecord,
    goToStep,
    inputLocked,
    isLastStep,
    offline,
    onExpandedChange,
    onSubmit,
    payload,
    safeStep,
    selectedRecord,
  ]);

  shortcutHandlerRef.current = (event: globalThis.KeyboardEvent) => {
    if (!currentQuestion) return;
    const target = event.target instanceof Element ? event.target : null;
    const activeEl =
      typeof document !== "undefined" && document.activeElement instanceof Element
        ? document.activeElement
        : null;
    const shouldSelect = shouldHandleQuestionShortcut(
      {
        key: event.key,
        keyCode: event.keyCode,
        isComposing: event.isComposing || composing,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        altKey: event.altKey,
        shiftKey: event.shiftKey,
        target: target
          ? {
              tagName: target.tagName,
              isContentEditable: (target as HTMLElement).isContentEditable,
              matches: (sel) => target.matches(sel),
              closest: (sel) => target.closest(sel),
            }
          : null,
      },
      {
        collapsed,
        disabled: inputLocked,
        modalOpen: hasOpenModalDialog(),
        isCoarsePointer: coarsePointer,
        isPhone,
        activeElement: activeEl
          ? {
              tagName: activeEl.tagName,
              isContentEditable: (activeEl as HTMLElement).isContentEditable,
              matches: (sel) => activeEl.matches(sel),
              closest: (sel) => activeEl.closest(sel),
            }
          : null,
      },
    );
    if (!shouldSelect) return;
    const index = Number(event.key) - 1;
    const option = currentQuestion.options[index];
    if (!option) return;
    event.preventDefault();
    toggleOption(currentQuestion, option.id);
    optionRefs.current[index]?.focus({ preventScroll: true });
  };

  const bindDockRef = useCallback((node: HTMLDivElement | null) => {
    if (!node) return;
    const onWindowKeyDown = (event: globalThis.KeyboardEvent) => {
      shortcutHandlerRef.current(event);
    };
    window.addEventListener("keydown", onWindowKeyDown);
    return () => window.removeEventListener("keydown", onWindowKeyDown);
  }, []);

  const handleOptionKeyDown = (event: KeyboardEvent<HTMLButtonElement>, optionIndex: number) => {
    if (!currentQuestion || event.nativeEvent.isComposing || composing) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const count = currentQuestion.options.length;
      if (count === 0) return;
      const delta = event.key === "ArrowDown" ? 1 : count - 1;
      const nextIndex = (optionIndex + delta) % count;
      optionRefs.current[nextIndex]?.focus({ preventScroll: true });
      return;
    }
    if (
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      const option = currentQuestion.options[optionIndex];
      if (option && currentEffective.includes(option.id)) {
        event.preventDefault();
        handleAdvanceOrSubmit();
      }
    }
  };

  const handleTextareaKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || composing || event.keyCode === 229) return;
    if (isPhone || coarsePointer) return;
    if (
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      event.preventDefault();
      handleAdvanceOrSubmit();
    }
  };

  if (!currentQuestion) return null;

  const primaryLabel = isLastStep ? (submitLabelOverride ?? "답변 보내기") : "다음";
  const headerText = isMultiQuestion
    ? `질문 ${safeStep + 1} / ${payload.questions.length}`
    : "질문";
  const selectionModeText = currentQuestion.multiSelect ? "여러 개 선택" : "하나 선택";
  const otherAnswerHint =
    currentQuestion.allowFreeText && currentFreeText.trim().length > 0
      ? currentQuestion.multiSelect
        ? "선택에 추가"
        : "입력한 답만 사용"
      : null;

  return (
    <div
      ref={bindDockRef}
      data-testid="nara-question-dock"
      data-question-via={payload.via}
      data-question-dock-expanded={!collapsed ? "true" : "false"}
      data-mode={mode}
      className={cn(
        "nara-qdk",
        mode === "docked" && "mx-auto w-full max-w-[var(--sz-composer-max-width)]",
        className,
      )}
    >
      <section
        aria-label="질문"
        data-part="ask"
        data-state={
          pending
            ? "sending"
            : unknownOutcome
              ? checkFirstState === "checking"
                ? "loading"
                : checkFirstState === "error"
                  ? "failed"
                  : "waiting"
              : offline
                ? "offline"
                : "waiting"
        }
        data-unknown={unknownOutcome ? "true" : undefined}
        data-testid="nara-question-card"
        data-collapsed={collapsed ? "true" : "false"}
        className={cn("nara-qsq", collapsed && "nara-qsq-cl")}
      >
        {collapsed ? (
          <button
            type="button"
            onClick={toggleCollapsed}
            aria-expanded="false"
            aria-label={
              unknownOutcome
                ? `${collapsedSummary}, 확인 필요, 펼치기`
                : errorText
                  ? `${collapsedSummary}, 오류, 펼치기`
                  : `${collapsedSummary}, 펼치기`
            }
            data-testid="question-dock-toggle"
            className="nara-qsr nara-focus-inset"
          >
            <b className="shrink-0 font-medium text-[var(--fg)] tabular-nums">{collapsedSummary}</b>
            <span title={currentQuestion.question} className="min-w-0 flex-1 truncate">
              {currentQuestion.question}
            </span>
            {unknownOutcome && (
              <span
                data-testid="question-dock-collapsed-status"
                className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
              >
                확인 필요
              </span>
            )}
            {!unknownOutcome && errorText && (
              <span
                data-testid="question-dock-collapsed-status"
                className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--failed)]"
              >
                오류
              </span>
            )}
            <ChevronDown className="size-4 shrink-0 rotate-180" aria-hidden="true" />
          </button>
        ) : (
          <>
            <div className="nara-qsh">
              <button
                type="button"
                aria-label={`${headerText}, ${selectionModeText}, 접기`}
                aria-expanded="true"
                data-testid="question-dock-toggle"
                onClick={toggleCollapsed}
                className="nara-qsh-toggle nara-focus-inset"
              >
                <span
                  role="status"
                  data-testid="question-dock-header"
                  className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] tabular-nums"
                >
                  {headerText}
                </span>
                <span
                  data-testid="question-dock-selection-mode"
                  className="min-w-0 truncate text-[length:var(--t-2xs)] text-[var(--fg3)]"
                >
                  {selectionModeText}
                </span>
                <span className="flex-1" />
                <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              </button>
            </div>
            <div className="nara-qs-fields" key={currentQuestion.id} ref={bindQuestionScroll}>
              <div
                ref={bindQuestionScroll}
                tabIndex={-1}
                data-testid="question-dock-body"
                className="nara-qsb"
              >
                {payload.title && safeStep === 0 && (
                  <p
                    data-testid="nara-question-title"
                    className="mb-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]"
                  >
                    {payload.title}
                  </p>
                )}
                <h2 className="text-[length:var(--t-message)] font-semibold leading-snug text-[var(--fg)]">
                  {currentQuestion.header && (
                    <span className="mr-2 inline-block max-w-full rounded-[var(--r-sm)] bg-[var(--s2)] px-1.5 py-0.5 text-[length:var(--t-3xs)] font-medium text-[var(--fg3)] uppercase">
                      {currentQuestion.header}
                    </span>
                  )}
                  {currentQuestion.question}
                </h2>
                {currentQuestion.options.length > 0 && (
                  <div {...questionGroupProps(currentQuestion)} className="nara-qsl">
                    {currentQuestion.options.map((option, optionIdx) => {
                      const checked = currentEffective.includes(option.id);
                      return (
                        <button
                          key={option.id}
                          ref={(el) => {
                            optionRefs.current[optionIdx] = el;
                          }}
                          type="button"
                          {...questionOptionProps(currentQuestion, checked)}
                          aria-disabled={singleTextOverride ? "true" : undefined}
                          data-dim={singleTextOverride ? "true" : undefined}
                          disabled={inputLocked}
                          data-testid={`question-dock-option-${optionIdx}`}
                          onClick={() => toggleOption(currentQuestion, option.id)}
                          onKeyDown={(event) => handleOptionKeyDown(event, optionIdx)}
                          className={cn(
                            "nara-qso nara-focus-inset",
                            checked && "text-[var(--fg)]",
                            singleTextOverride && "cursor-default text-[var(--fg3)]",
                          )}
                        >
                          <span
                            aria-hidden="true"
                            className={cn(
                              "nara-qso-mark",
                              currentQuestion.multiSelect && "sq",
                              checked && "on",
                            )}
                          >
                            {checked && <Check className="size-3.5" aria-hidden="true" />}
                          </span>
                          <span className="min-w-0 flex-1 text-left">
                            <span className="flex flex-wrap items-center gap-1.5">
                              <span className="break-words">{option.label}</span>
                              {option.recommended && (
                                <em
                                  data-testid={`question-dock-recommended-${optionIdx}`}
                                  className="nara-rcm"
                                >
                                  추천
                                </em>
                              )}
                            </span>
                            {option.description && (
                              <small className="mt-0.5 block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                {option.description}
                              </small>
                            )}
                          </span>
                          {showNumericBadges && optionIdx < 9 && (
                            <span
                              aria-hidden="true"
                              data-testid={`question-dock-keycap-${optionIdx}`}
                              className="nara-qk tabular-nums"
                            >
                              {optionIdx + 1}
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>

              <div className="nara-qs-response">
                {singleSelectNotice && (
                  <p
                    role="status"
                    data-testid="question-dock-single-notice"
                    className="px-1 pt-1.5 text-[length:var(--t-2xs)] text-[var(--fg3)]"
                  >
                    {singleSelectNotice}
                  </p>
                )}

                {currentQuestion.allowFreeText && (
                  <label data-testid="question-dock-composer" className="nara-qsi">
                    <textarea
                      ref={bindTextareaRef}
                      rows={1}
                      value={currentFreeText}
                      disabled={inputLocked}
                      aria-label="기타 답변"
                      aria-invalid={currentFormatError !== undefined}
                      aria-describedby={currentFormatError ? errorId : undefined}
                      data-testid="question-dock-input"
                      placeholder="기타 답변"
                      onChange={(event) => {
                        const nextValue = event.target.value;
                        syncTextareaHeight(event.currentTarget);
                        setSingleSelectNotice(null);
                        setFreeTextByQuestion((prev) => {
                          const next = new Map(prev);
                          next.set(currentQuestion.id, nextValue);
                          return next;
                        });
                      }}
                      onCompositionStart={() => setComposing(true)}
                      onCompositionEnd={() => setComposing(false)}
                      onKeyDown={handleTextareaKeyDown}
                      className="nara-qsi-field"
                    />
                  </label>
                )}

                {currentFormatError && (
                  <p
                    id={errorId}
                    role="alert"
                    className="px-1 pt-1.5 text-[length:var(--t-2xs)] text-[var(--failed)]"
                  >
                    {currentFormatError}
                  </p>
                )}
                {disabledReason && (
                  <p
                    role="alert"
                    className="px-1 pt-1.5 text-[length:var(--t-2xs)] text-[var(--failed)]"
                  >
                    {disabledReason}
                  </p>
                )}
                {!disabledReason && unknownOutcome && (
                  <p
                    role={checkFirstState === "error" ? "alert" : "status"}
                    data-testid="question-dock-outcome-notice"
                    className={cn(
                      "px-[var(--s1u)] pt-[var(--s1_5u)] text-[length:var(--t-2xs)]",
                      checkFirstState === "error" ? "text-[var(--failed)]" : "text-[var(--fg2)]",
                    )}
                  >
                    {checkFirstState === "checking"
                      ? QUESTION_CHECKING_NOTICE
                      : checkFirstState === "error"
                        ? (checkFirstMessage ?? QUESTION_CHECK_FAILED_NOTICE)
                        : (checkFirstMessage ?? QUESTION_UNKNOWN_OUTCOME_NOTICE)}
                  </p>
                )}
                {!disabledReason && !unknownOutcome && !errorText && checkFirstMessage && (
                  <p
                    role="status"
                    data-testid="question-dock-outcome-notice"
                    className="px-[var(--s1u)] pt-[var(--s1_5u)] text-[length:var(--t-2xs)] text-[var(--fg2)]"
                  >
                    {checkFirstMessage}
                  </p>
                )}
                {!disabledReason && !unknownOutcome && errorText && (
                  <p
                    role="alert"
                    className="px-1 pt-1.5 text-[length:var(--t-2xs)] text-[var(--failed)]"
                  >
                    {errorText}
                  </p>
                )}
                {offline && !disabledReason && (
                  <p
                    role="status"
                    data-testid="question-dock-offline"
                    className="px-1 pt-1.5 text-[length:var(--t-2xs)] text-[var(--fg3)]"
                  >
                    연결이 끊겨 답을 보낼 수 없어요.
                  </p>
                )}
              </div>
            </div>
            <footer data-testid="question-dock-footer" className="nara-qsi-bar">
              {safeStep > 0 && (
                <button
                  type="button"
                  data-testid="question-dock-prev"
                  onClick={() => goToStep(safeStep - 1)}
                  className="nara-qsp nara-focus-inset"
                >
                  <ChevronLeft className="size-4 shrink-0" aria-hidden="true" />
                  <span>이전</span>
                </button>
              )}
              {payload.mcpServer && (
                <span className="min-w-0 truncate px-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  답변은 {payload.mcpServer}로 전달돼요.
                </span>
              )}
              {!payload.mcpServer && otherAnswerHint && (
                <span
                  role="status"
                  data-testid="question-dock-other-hint"
                  className="min-w-0 truncate text-[length:var(--t-2xs)] text-[var(--fg3)]"
                >
                  {otherAnswerHint}
                </span>
              )}
              <span className="flex-1" />
              {unknownOutcome ? (
                <AskCheckFirstButton
                  variant="dock"
                  loading={checkFirstState === "checking"}
                  disabled={!onCheckFirst}
                  onClick={onCheckFirst}
                />
              ) : (
                <>
                  {payload.mcpServer && onCancel && (
                    <button
                      type="button"
                      disabled={submitBlocked}
                      onClick={onCancel}
                      data-testid="question-dock-cancel"
                      className="nara-focus-inset inline-flex min-h-9 shrink-0 items-center justify-center rounded-[var(--r-pill)] px-3 text-[length:var(--t-body)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-default disabled:opacity-45 pointer-coarse:min-h-11 max-[599.98px]:min-h-11"
                    >
                      닫기
                    </button>
                  )}
                  {payload.via === "respond" && onStop && (
                    <button
                      type="button"
                      disabled={submitBlocked}
                      onClick={onStop}
                      aria-label="멈추기"
                      data-testid="question-dock-stop"
                      className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--action)] text-[var(--action-ink)] disabled:cursor-default disabled:bg-[var(--s3)] disabled:text-[var(--fg3)] pointer-coarse:size-11 max-[599.98px]:size-11"
                    >
                      <Square className="size-3.5 fill-current" aria-hidden="true" />
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={primaryBlocked || !canAdvance}
                    onClick={handleAdvanceOrSubmit}
                    data-testid="question-dock-submit"
                    className="nara-qsn nara-focus-inset"
                  >
                    <span>{primaryLabel}</span>
                    {!isLastStep && <ChevronRight className="size-4 shrink-0" aria-hidden="true" />}
                  </button>
                </>
              )}
            </footer>
          </>
        )}
      </section>
    </div>
  );
}
