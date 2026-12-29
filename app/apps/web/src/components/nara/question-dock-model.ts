import {
  type A2UiComponentNode,
  type AnswerFormat,
  extractA2UiButtonTexts,
  hasA2UiScriptInjection,
  hasForgedA2UiTrustField,
  type ItemOf,
  isBlockedA2UiButtonTexts,
  isForbiddenA2UiComponentName,
  isRejectedA2UiCatalogComponent,
  nodeAsksForSecret,
  parseNumberAnswer,
  type SessionSnapshot,
} from "@codeden/contracts";

export interface QuestionDockOption {
  readonly id: string;
  readonly label: string;
  readonly description?: string;
  readonly recommended: boolean;
}

export interface QuestionDockItem {
  readonly id: string;
  readonly header?: string;
  readonly question: string;
  readonly options: readonly QuestionDockOption[];
  readonly multiSelect: boolean;
  readonly allowFreeText: boolean;
  readonly format?: AnswerFormat;
}

export interface QuestionDockPayload {
  readonly via: "respond" | "messages";
  readonly id: string;
  readonly title?: string;
  readonly submitLabel?: string;
  readonly mcpServer?: string;
  readonly questions: readonly QuestionDockItem[];
}

export type QuestionAnswerMap = Readonly<Record<string, readonly string[]>>;
export type QuestionTextMap = Readonly<Record<string, string>>;

export type RespondErrorKind = "already_settled" | "turn_not_active" | "view_only" | "other";
export type QuestionCheckFirstState = "idle" | "checking" | "error";

export const QUESTION_STILL_OPEN_NOTICE =
  "확인했어요. 아직 답이 반영되지 않았어요. 내용을 확인한 뒤 다시 보내 주세요.";
export const QUESTION_UNKNOWN_OUTCOME_NOTICE =
  "답이 전달됐는지 확인하지 못했어요. 다시 보내지 말고 먼저 확인해 주세요.";
export const QUESTION_CHECKING_NOTICE = "처리 결과를 확인하는 중이에요. 답을 다시 보내지 않아요.";
export const QUESTION_CHECK_FAILED_NOTICE = "처리 결과를 확인하지 못했어요. 다시 확인해 주세요.";

const RECOMMENDED_MARKER_RE = /^\((?:추천|Recommended)\)\s*|\s*\((?:추천|Recommended)\)$/i;
const EDITABLE_SELECTOR = "input, textarea, select, [contenteditable]";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function decisionBlockKey(messageId: string, blockId: string): string {
  return JSON.stringify([messageId, blockId]);
}

function readOwn<T>(record: Readonly<Record<string, T>>, key: string): T | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}

export function stripRecommendedLabel(raw: string): { label: string; recommended: boolean } {
  const recommended = RECOMMENDED_MARKER_RE.test(raw);
  if (!recommended) return { label: raw, recommended: false };
  const stripped = raw.replace(RECOMMENDED_MARKER_RE, "").trim();
  return {
    label: stripped.length > 0 ? stripped : raw.trim(),
    recommended: true,
  };
}

export function fromUserQuestionItem(item: ItemOf<"user_question">): QuestionDockPayload {
  return {
    via: "respond",
    id: item.requestId,
    ...(item.mcpServer ? { mcpServer: item.mcpServer } : {}),
    questions: item.questions.map((q) => ({
      id: q.id,
      ...(q.header ? { header: q.header } : {}),
      question: q.question,
      multiSelect: q.multiSelect === true,
      allowFreeText: q.allowFreeText !== false,
      ...(q.format ? { format: q.format } : {}),
      options: q.options.map((opt) => {
        const record = opt as Record<string, unknown>;
        const explicitId = typeof opt.id === "string" && opt.id.length > 0 ? opt.id : opt.label;
        const { label, recommended: markerRecommended } = stripRecommendedLabel(opt.label);
        const explicitRecommended = record.recommended === true;
        return {
          id: explicitId,
          label,
          ...(opt.description ? { description: opt.description } : {}),
          recommended: explicitRecommended || markerRecommended,
        };
      }),
    })),
  };
}

function toComponentNode(raw: Record<string, unknown>): A2UiComponentNode | null {
  if (typeof raw.id !== "string" || typeof raw.component !== "string") return null;
  const { id, component, child, children, ...rest } = raw;
  return {
    id,
    component,
    ...(typeof child === "string" ? { child } : {}),
    ...(Array.isArray(children) && children.every((c) => typeof c === "string")
      ? { children }
      : {}),
    props: rest,
  };
}

export function parseA2UiExpressQuestionCard(raw: unknown): QuestionDockPayload | null {
  if (!isRecord(raw)) return null;
  if ("createSurface" in raw) return null;
  if (raw.version !== "1.0") return null;
  if (typeof raw.root !== "string" || !Array.isArray(raw.components)) return null;
  if (hasForgedA2UiTrustField(raw) || hasA2UiScriptInjection(raw)) return null;

  const dataModel = isRecord(raw.dataModel) ? raw.dataModel : {};
  const byRawId = new Map<string, Record<string, unknown>>();
  const byNodeId = new Map<string, A2UiComponentNode>();

  for (const entry of raw.components) {
    if (!isRecord(entry)) return null;
    const node = toComponentNode(entry);
    if (!node) return null;
    if (
      isRejectedA2UiCatalogComponent(node.component) ||
      isForbiddenA2UiComponentName(node.component) ||
      nodeAsksForSecret(node, dataModel)
    ) {
      return null;
    }
    byRawId.set(node.id, entry);
    byNodeId.set(node.id, node);
  }

  const root = byRawId.get(raw.root);
  if (!root || root.component !== "Card" || typeof root.child !== "string") return null;
  const column = byRawId.get(root.child);
  if (!column || column.component !== "Column" || !Array.isArray(column.children)) return null;

  const children: Record<string, unknown>[] = [];
  for (const childId of column.children) {
    if (typeof childId !== "string") return null;
    const child = byRawId.get(childId);
    if (!child) return null;
    children.push(child);
  }

  const pickers = children.filter((c) => c.component === "ChoicePicker");
  const buttons = children.filter((c) => c.component === "Button");
  const texts = children.filter((c) => c.component === "Text");

  if (pickers.length === 0) return null;
  if (buttons.length !== 1 || children.at(-1) !== buttons[0]) return null;
  if (texts.length > 1 || (texts[0] && children[0] !== texts[0])) return null;
  if (pickers.length + buttons.length + texts.length !== children.length) return null;

  const button = buttons[0];
  const action = isRecord(button?.action) ? button.action : null;
  const event = action && isRecord(action.event) ? action.event : null;
  if (event?.name !== "choice.submit") return null;

  const buttonNode = typeof button?.id === "string" ? byNodeId.get(button.id) : undefined;
  if (!buttonNode) return null;
  const { direct, nested } = extractA2UiButtonTexts(buttonNode, byNodeId, dataModel);
  if (isBlockedA2UiButtonTexts(direct, nested)) return null;
  const submitLabel = direct || nested.join(" ").trim() || undefined;

  const questions: QuestionDockItem[] = [];
  for (const picker of pickers) {
    const pickerId = picker.id;
    if (typeof pickerId !== "string" || pickerId.length === 0) return null;
    const valueBinding = isRecord(picker.value) ? picker.value : null;
    const path = typeof valueBinding?.["@path"] === "string" ? valueBinding["@path"] : null;
    const dmKey = path ? path.replace(/^\//, "") : pickerId;
    const dmValue = readOwn(dataModel, dmKey);
    const multiSelect = Array.isArray(dmValue) || picker.variant === "multipleSelection";
    if (!Array.isArray(picker.options) || picker.options.length === 0) return null;

    const seenIds = new Set<string>();
    const options: QuestionDockOption[] = [];
    for (const rawOpt of picker.options) {
      if (!isRecord(rawOpt)) return null;
      if (typeof rawOpt.id !== "string" || rawOpt.id.length === 0) return null;
      if (typeof rawOpt.label !== "string" || rawOpt.label.length === 0) return null;
      if (seenIds.has(rawOpt.id)) return null;
      seenIds.add(rawOpt.id);
      const { label, recommended: markerRecommended } = stripRecommendedLabel(rawOpt.label);
      const description =
        typeof rawOpt.description === "string" && rawOpt.description.trim().length > 0
          ? rawOpt.description.trim()
          : typeof rawOpt.subtitle === "string" && rawOpt.subtitle.trim().length > 0
            ? rawOpt.subtitle.trim()
            : typeof rawOpt.detail === "string" && rawOpt.detail.trim().length > 0
              ? rawOpt.detail.trim()
              : undefined;
      options.push({
        id: rawOpt.id,
        label,
        ...(description ? { description } : {}),
        recommended: rawOpt.recommended === true || markerRecommended,
      });
    }

    const questionText = typeof picker.label === "string" ? picker.label.trim() : "";
    if (!questionText) return null;

    questions.push({
      id: pickerId,
      question: questionText,
      options,
      multiSelect,
      allowFreeText: true,
    });
  }

  const title =
    texts[0] && typeof texts[0].text === "string" && texts[0].text.trim().length > 0
      ? texts[0].text.trim()
      : undefined;
  const surfaceId =
    typeof raw.surfaceId === "string" && raw.surfaceId.length > 0 ? raw.surfaceId : "express-0";

  return {
    via: "messages",
    id: surfaceId,
    ...(title ? { title } : {}),
    ...(submitLabel ? { submitLabel } : {}),
    questions,
  };
}

export function initialSelectionsFromA2Ui(
  raw: unknown,
  payload: QuestionDockPayload,
): Record<string, string[]> {
  if (!isRecord(raw) || !Array.isArray(raw.components)) return {};
  const dataModel = isRecord(raw.dataModel) ? raw.dataModel : {};
  const byId = new Map<string, Record<string, unknown>>();
  for (const entry of raw.components) {
    if (isRecord(entry) && typeof entry.id === "string") {
      byId.set(entry.id, entry);
    }
  }
  const entries: Array<[string, string[]]> = [];
  for (const q of payload.questions) {
    const picker = byId.get(q.id);
    const valueBinding = picker && isRecord(picker.value) ? picker.value : null;
    const path = typeof valueBinding?.["@path"] === "string" ? valueBinding["@path"] : null;
    const key = path ? path.replace(/^\//, "") : q.id;
    const dmValue = readOwn(dataModel, key);
    const items = Array.isArray(dmValue)
      ? dmValue.filter((v): v is string => typeof v === "string" && v.length > 0)
      : typeof dmValue === "string" && dmValue.length > 0
        ? [dmValue]
        : [];
    if (items.length > 0) {
      entries.push([q.id, items]);
    }
  }
  return Object.fromEntries(entries);
}

export function effectiveQuestionAnswer(
  question: QuestionDockItem,
  selectedIds: readonly string[] | undefined,
  freeText: string | undefined,
): string[] {
  const selected = selectedIds ? [...selectedIds] : [];
  const trimmed = (freeText ?? "").trim();
  if (!trimmed) return selected;
  const matched = question.options.find((opt) => opt.label === trimmed);
  const token = matched ? matched.id : trimmed;
  if (question.multiSelect) {
    return Array.from(new Set([...selected, token]));
  }
  return [token];
}

export function buildAllQuestionAnswers(
  payload: QuestionDockPayload,
  selectedMap: QuestionAnswerMap,
  freeTextMap: QuestionTextMap,
): Record<string, string[]> {
  return Object.fromEntries(
    payload.questions.map((q) => [
      q.id,
      effectiveQuestionAnswer(q, readOwn(selectedMap, q.id), readOwn(freeTextMap, q.id)),
    ]),
  );
}

export function getQuestionFormatError(
  question: QuestionDockItem,
  freeText: string | undefined,
): string | undefined {
  const trimmed = (freeText ?? "").trim();
  if (!question.format || !trimmed) return undefined;
  if (parseNumberAnswer(trimmed, question.format) !== undefined) return undefined;
  const formatLabel = question.format === "integer" ? "정수" : "숫자";
  const example = question.format === "integer" ? "3 또는 1,000" : "2.5 또는 1,000";
  return `${formatLabel} 형식으로 입력하세요 (예: ${example})`;
}

export function countUnansweredQuestions(
  payload: QuestionDockPayload,
  selectedMap: QuestionAnswerMap,
  freeTextMap: QuestionTextMap,
): number {
  return payload.questions.filter(
    (q) =>
      effectiveQuestionAnswer(q, readOwn(selectedMap, q.id), readOwn(freeTextMap, q.id)).length ===
      0,
  ).length;
}

export function findFirstUnansweredIndex(
  payload: QuestionDockPayload,
  selectedMap: QuestionAnswerMap,
  freeTextMap: QuestionTextMap,
): number {
  return payload.questions.findIndex(
    (q) =>
      effectiveQuestionAnswer(q, readOwn(selectedMap, q.id), readOwn(freeTextMap, q.id)).length ===
      0,
  );
}

export function formatQuestionCollapsedSummary(
  payload: QuestionDockPayload,
  selectedMap: QuestionAnswerMap,
  freeTextMap: QuestionTextMap,
): string {
  const remaining = countUnansweredQuestions(payload, selectedMap, freeTextMap);
  return remaining > 0 ? `질문 ${remaining}개 남음` : `답 ${payload.questions.length}개 고름`;
}

export function resolveAnswerLabels(
  question: QuestionDockItem,
  values: readonly string[],
): string[] {
  const labelsById = new Map(question.options.map((opt) => [opt.id, opt.label]));
  return values.map((value) => labelsById.get(value) ?? value);
}

export function formatA2UiMessagesReply(
  payload: QuestionDockPayload,
  answers: QuestionAnswerMap,
): string {
  const lines = payload.questions.map((q) => {
    const labels = resolveAnswerLabels(q, readOwn(answers, q.id) ?? []);
    return `${q.question}: ${labels.join(", ")}`;
  });
  return [payload.title, ...lines].filter(Boolean).join("\n");
}

export function formatQuestionSideChatPrompt(
  payload: QuestionDockPayload,
  questionIndex: number,
  followUpText: string,
): string {
  const safeIndex = Math.min(Math.max(questionIndex, 0), Math.max(payload.questions.length - 1, 0));
  const question = payload.questions[safeIndex];
  const lines: string[] = ["[원래 질문]"];
  if (payload.title?.trim()) {
    lines.push(payload.title.trim());
  }
  if (question) {
    lines.push(question.question);
    if (question.options.length > 0) {
      lines.push(`선택지: ${question.options.map((opt) => opt.label).join(", ")}`);
    }
  }
  lines.push("", "[추가 질문]", followUpText.trim());
  return lines.join("\n");
}

export function matchesA2UiExpressReply(payload: QuestionDockPayload, userText: string): boolean {
  const normalized = userText.replace(/\r\n/g, "\n").trim();
  if (!normalized || payload.questions.length === 0) return false;
  const lines = normalized.split("\n");
  let startLine = 0;
  if (payload.title) {
    if (lines[0]?.trim() !== payload.title.trim()) return false;
    startLine = 1;
  }
  const body = lines.slice(startLine).join("\n");
  if (!body) return false;
  let valueStart = 0;
  for (let i = 0; i < payload.questions.length; i += 1) {
    const prefix = `${payload.questions[i]!.question}: `;
    if (i === 0) {
      if (!body.startsWith(prefix)) return false;
      valueStart = prefix.length;
    } else {
      const markerIdx = body.indexOf(`\n${prefix}`, valueStart);
      if (markerIdx < 0) return false;
      if (body.slice(valueStart, markerIdx).trim().length === 0) return false;
      valueStart = markerIdx + 1 + prefix.length;
    }
  }
  return body.slice(valueStart).trim().length > 0;
}

export interface ShortcutTargetLike {
  readonly tagName?: string;
  readonly isContentEditable?: boolean;
  readonly matches?: (selector: string) => boolean;
  readonly closest?: (selector: string) => unknown;
}

export interface QuestionShortcutEventLike {
  readonly key: string;
  readonly keyCode?: number;
  readonly isComposing?: boolean;
  readonly ctrlKey?: boolean;
  readonly metaKey?: boolean;
  readonly altKey?: boolean;
  readonly shiftKey?: boolean;
  readonly target?: ShortcutTargetLike | null;
}

export interface QuestionShortcutContext {
  readonly collapsed: boolean;
  readonly disabled: boolean;
  readonly modalOpen: boolean;
  readonly isCoarsePointer: boolean;
  readonly isPhone: boolean;
  readonly activeElement?: ShortcutTargetLike | null;
}

function isEditableElement(el: ShortcutTargetLike | null | undefined): boolean {
  if (!el) return false;
  if (el.isContentEditable) return true;
  const tag = el.tagName?.toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  if (typeof el.matches === "function" && el.matches(EDITABLE_SELECTOR)) return true;
  if (typeof el.closest === "function" && el.closest(EDITABLE_SELECTOR)) return true;
  return false;
}

export function shouldHandleQuestionShortcut(
  event: QuestionShortcutEventLike,
  context: QuestionShortcutContext,
): boolean {
  if (context.collapsed || context.disabled || context.modalOpen) return false;
  if (context.isCoarsePointer || context.isPhone) return false;
  if (event.isComposing || event.keyCode === 229) return false;
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return false;
  if (!/^[1-9]$/.test(event.key)) return false;
  if (isEditableElement(event.target) || isEditableElement(context.activeElement)) return false;
  return true;
}

export function classifyRespondError(error: unknown): RespondErrorKind {
  if (!error || typeof error !== "object") return "other";
  const record = error as { status?: unknown; code?: unknown; message?: unknown };
  const code = typeof record.code === "string" ? record.code : "";
  const status = typeof record.status === "number" ? record.status : undefined;
  const message = typeof record.message === "string" ? record.message : "";
  if (code === "request_already_settled" || message.includes("request_already_settled")) {
    return "already_settled";
  }
  if (code === "turn_not_active" || message.includes("turn_not_active")) {
    return "turn_not_active";
  }
  if (
    status === 403 ||
    code === "readonly_forbidden" ||
    code === "readonly_scope" ||
    message.includes("readonly_forbidden")
  ) {
    return "view_only";
  }
  return "other";
}

export function isUncertainQuestionOutcomeError(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const record = error as {
    status?: unknown;
    code?: unknown;
    timedOut?: unknown;
  };
  const code = typeof record.code === "string" ? record.code : "";
  if (code === "offline") return false;
  const kind = classifyRespondError(error);
  if (kind === "already_settled" || kind === "turn_not_active" || kind === "view_only") {
    return false;
  }
  if (
    record.timedOut === true ||
    code === "af_timeout" ||
    code === "timeout" ||
    code === "network"
  ) {
    return true;
  }
  if (typeof record.status !== "number") return true;
  return record.status === 0 || record.status === 408 || record.status >= 500;
}

export type QuestionOutcomeCheckResult =
  | { readonly kind: "settled"; readonly item?: ItemOf<"user_question"> }
  | { readonly kind: "open" }
  | { readonly kind: "missing" }
  | { readonly kind: "error"; readonly message: string };

export function findUserQuestionInSnapshots(
  snapshots: readonly SessionSnapshot[],
  itemId: string,
  requestId: string,
): ItemOf<"user_question"> | undefined {
  for (const snapshot of snapshots) {
    const pools = snapshot.focused ? [snapshot.items, snapshot.focused.items] : [snapshot.items];
    for (const pool of pools) {
      for (const entry of pool) {
        if (
          entry.item.kind === "user_question" &&
          (entry.item.id === itemId || entry.item.requestId === requestId)
        ) {
          return entry.item;
        }
      }
    }
  }
  return undefined;
}

export function evaluateExpressReplyInSnapshots(
  snapshots: readonly SessionSnapshot[],
  messageId: string,
  payload: QuestionDockPayload,
): "settled" | "open" | "missing" {
  let sawCard = false;
  for (const snapshot of snapshots) {
    const pools = snapshot.focused ? [snapshot.items, snapshot.focused.items] : [snapshot.items];
    for (const pool of pools) {
      const cardIndex = pool.findIndex((entry) => entry.item.id === messageId);
      if (cardIndex < 0) continue;
      sawCard = true;
      for (let i = cardIndex + 1; i < pool.length; i += 1) {
        const entry = pool[i]?.item;
        if (
          entry?.kind === "user_message" &&
          entry.input.text &&
          matchesA2UiExpressReply(payload, entry.input.text)
        ) {
          return "settled";
        }
      }
    }
  }
  return sawCard ? "open" : "missing";
}
