import {
  type A2UiActionPayload,
  type A2UiCheckRule,
  type A2UiCompiledBlock,
  type A2UiCompiledTextItem,
  asksForSecret,
  buildA2UiActionEvent,
  evaluateA2UiChecks,
  mimicsAuthorityTitle,
  redactSecrets,
  resolveBoundString,
  setJsonPointer,
  validateAndClassifyA2UiSurface,
} from "@codeden/contracts";
import { cn } from "cn";
import * as React from "react";
import { type A2UiCardView, resolveA2UiCardView } from "@/components/a2ui/card-view";
import { type A2UiCardReply, A2UiComposableCard } from "@/components/a2ui/composable-card";
import { BotProse } from "@/components/ui/authority";
import { BotCharacter } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import {
  type CardEvidence,
  cleanText,
  DecisionCardHeader,
  DecisionGroundingSkipped,
  DecisionOptionClaimsSection,
  DecisionRecommendationBadge,
  DecisionUnverifiedSection,
  EMPTY_OPTION_CLAIMS,
  findGenUiDecisionContainer,
  firstGenUiArray,
  groundingSkippedOf,
  isCardEvidenceEmpty,
  isOptionClaimsEmpty,
  type OptionClaims,
  resolveGenUiChoiceDecision,
  resolveGenUiFormDecision,
  uniqKeys,
} from "@/components/ui/decision-card";
import { DsIcon } from "@/components/ui/ds-icon";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";

export const GENUI_ALLOWED_KINDS = [
  "form",
  "choice_list",
  "progress_group",
  "table",
  "preview_card",
  "toggle_group",
] as const;

export type GenUiAllowedKind = (typeof GENUI_ALLOWED_KINDS)[number];

export const GENUI_FORBIDDEN_KINDS = [
  "approval_button",
  "card_state_badge",
  "cost_metric",
  "gate_result",
  "authority_chrome",
] as const;

export type GenUiForbiddenKind = (typeof GENUI_FORBIDDEN_KINDS)[number];

export interface GenUiFormField {
  name?: string;
  id?: string;
  label: string;
  value?: string;
  defaultValue?: string;
  placeholder?: string;
  required?: boolean;
  control?: "checkbox";
  bindingPath?: string;
  checks?: readonly A2UiCheckRule[];
  labelExpr?: unknown;
  placeholderExpr?: unknown;
}

export interface GenUiFormBlock extends Partial<OptionClaims>, Partial<CardEvidence> {
  kind: "form";
  id?: string;
  blockId?: string;
  title?: string;
  titleExpr?: unknown;
  subtitle?: string;
  subtitleItems?: readonly A2UiCompiledTextItem[];
  fields: readonly GenUiFormField[];
  submitLabel?: string;
  actionName?: string;
  reviewNote?: string;
  a2uiDataModel?: Readonly<Record<string, unknown>>;
  blockClaims?: OptionClaims;
  decisionEvidence?: CardEvidence;
  groundingSkipped?: number;
}

export interface GenUiChoiceItem extends Partial<OptionClaims> {
  id: string;
  label?: string;
  title?: string;
  detail?: string;
  subtitle?: string;
  selected?: boolean;
  bindingPath?: string;
}

export interface GenUiChoiceListBlock extends Partial<CardEvidence> {
  kind: "choice_list";
  id?: string;
  blockId?: string;
  title?: string;
  titleExpr?: unknown;
  subtitle?: string;
  subtitleItems?: readonly A2UiCompiledTextItem[];
  submitLabel?: string;
  actionName?: string;
  items?: readonly GenUiChoiceItem[];
  options?: readonly GenUiChoiceItem[];
  a2uiDataModel?: Readonly<Record<string, unknown>>;
  decisionEvidence?: CardEvidence;
  groundingSkipped?: number;
}

export interface GenUiProgressItem {
  id: string;
  label: string;
  detail?: string;
  percent?: number;
  fraction?: number;
  statusLabel?: string;
  done?: boolean;
  bindingPath?: string;
  textFallback?: boolean;
}

export interface GenUiProgressGroupBlock {
  kind: "progress_group";
  id?: string;
  blockId?: string;
  title?: string;
  timestamp?: string;
  items?: readonly GenUiProgressItem[];
  progress?: readonly GenUiProgressItem[];
  a2uiDataModel?: Readonly<Record<string, unknown>>;
}

export interface GenUiTableBlock {
  kind: "table";
  id?: string;
  blockId?: string;
  title?: string;
  columns: readonly string[];
  rows: readonly (readonly string[])[];
}

export interface GenUiPreviewCardBlock {
  kind: "preview_card";
  id?: string;
  blockId?: string;
  title: string;
  description?: string;
  subtitle?: string;
  url?: string;
  statusText?: string;
  live?: boolean;
  preview?: {
    title?: string;
    subtitle?: string;
    url?: string;
    live?: boolean;
  };
}

export interface GenUiToggleItem {
  id: string;
  label: string;
  detail?: string;
  schedule?: string;
  enabled: boolean;
  bindingPath?: string;
}

export interface GenUiToggleGroupBlock {
  kind: "toggle_group";
  id?: string;
  blockId?: string;
  title?: string;
  titleExpr?: unknown;
  subtitle?: string;
  subtitleItems?: readonly A2UiCompiledTextItem[];
  items?: readonly GenUiToggleItem[];
  toggles?: readonly GenUiToggleItem[];
  a2uiDataModel?: Readonly<Record<string, unknown>>;
}

export interface GenUiUnknownBlock {
  kind: string;
  id?: string;
  blockId?: string;
  title?: string;
  text?: string;
  fallback?: string;
  fallbackText?: string;
}

export type GenUiCardViewBlock = A2UiCardView & {
  readonly id?: string;
  readonly blockId?: string;
  readonly title?: string;
};

type GenUiAllowedBlock =
  | GenUiCardViewBlock
  | GenUiFormBlock
  | GenUiChoiceListBlock
  | GenUiProgressGroupBlock
  | GenUiTableBlock
  | GenUiPreviewCardBlock
  | GenUiToggleGroupBlock;

export type GenUiBlock = GenUiAllowedBlock | GenUiUnknownBlock;

const FORBIDDEN_APPROVAL_LABEL_RE = /(?:승인|허용|확인|approve|allow|confirm)/i;

export function resolveFieldKey(field: Pick<GenUiFormField, "name" | "id">, index: number): string {
  const key = field.name?.trim() || field.id?.trim();
  return key && key.length > 0 ? key : `field_${index}`;
}

function resolveChoiceItems(block: GenUiChoiceListBlock): readonly GenUiChoiceItem[] {
  if (Array.isArray(block.items) && block.items.length > 0) return block.items;
  if (Array.isArray(block.options)) return block.options;
  return block.items ?? [];
}

function resolveProgressItems(block: GenUiProgressGroupBlock): readonly GenUiProgressItem[] {
  if (Array.isArray(block.items) && block.items.length > 0) return block.items;
  if (Array.isArray(block.progress)) return block.progress;
  return block.items ?? [];
}

function resolveToggleItems(block: GenUiToggleGroupBlock): readonly GenUiToggleItem[] {
  if (Array.isArray(block.items) && block.items.length > 0) return block.items;
  if (Array.isArray(block.toggles)) return block.toggles;
  return block.items ?? [];
}

function resolveProgressPercent(item: GenUiProgressItem): number {
  if (typeof item.percent === "number" && Number.isFinite(item.percent)) {
    return Math.max(0, Math.min(100, Math.round(item.percent)));
  }
  if (typeof item.fraction === "number" && Number.isFinite(item.fraction)) {
    const scaled = item.fraction <= 1 ? item.fraction * 100 : item.fraction;
    return Math.max(0, Math.min(100, Math.round(scaled)));
  }
  return 0;
}

const sanitizeLiveText = (raw: string) =>
  redactSecrets(raw)
    .replace(/\p{Cc}/gu, " ")
    .trim();
const resolveLiveBoundText = (
  expr: unknown,
  dm: Readonly<Record<string, unknown>>,
  fallback: string | undefined,
  reject?: (text: string) => boolean,
) => {
  if (expr === undefined) return fallback;
  const next = sanitizeLiveText(resolveBoundString(expr, dm));
  return next && !reject?.(next) ? next : fallback;
};
const liveTitleOf = (e: unknown, dm: Readonly<Record<string, unknown>>, fb?: string) =>
  resolveLiveBoundText(e, dm, fb, mimicsAuthorityTitle);
const liveFieldOf = (e: unknown, dm: Readonly<Record<string, unknown>>, fb?: string) =>
  resolveLiveBoundText(e, dm, fb, asksForSecret);
const resolveLiveSubtitleLines = (
  subtitleItems: readonly A2UiCompiledTextItem[] | undefined,
  subtitle: string | undefined,
  dm: Readonly<Record<string, unknown>>,
): readonly string[] => {
  if (subtitleItems && subtitleItems.length > 0) {
    const resolved: string[] = [];
    for (const item of subtitleItems) {
      const line =
        item.expr !== undefined
          ? resolveLiveBoundText(item.expr, dm, item.text, mimicsAuthorityTitle)
          : sanitizeLiveText(item.text);
      if (line && line.length > 0 && !mimicsAuthorityTitle(line)) {
        resolved.push(line);
      }
    }
    return resolved;
  }
  if (!subtitle) return [];
  return subtitle
    .split("\n")
    .map((line) => sanitizeLiveText(line))
    .filter((line) => line.length > 0 && !mimicsAuthorityTitle(line));
};

function compiledA2UiToBlock(
  compiled: A2UiCompiledBlock,
  id: string | undefined,
  dataModel: Readonly<Record<string, unknown>>,
): GenUiBlock {
  switch (compiled.kind) {
    case "form":
      return {
        kind: "form",
        id,
        title: compiled.title,
        titleExpr: compiled.titleExpr,
        subtitle: compiled.subtitle,
        subtitleItems: compiled.subtitleItems,
        submitLabel: compiled.submitLabel,
        actionName: compiled.actionName,
        fields: compiled.fields.map((f) => ({ ...f })),
        a2uiDataModel: dataModel,
      };
    case "choice_list":
      return {
        kind: "choice_list",
        id,
        title: compiled.title,
        titleExpr: compiled.titleExpr,
        subtitle: compiled.subtitle,
        subtitleItems: compiled.subtitleItems,
        submitLabel: compiled.submitLabel,
        actionName: compiled.actionName,
        items: compiled.options.map((o) => ({
          id: o.id,
          label: o.title,
          detail: o.subtitle || undefined,
          selected: o.selected,
          bindingPath: o.bindingPath,
        })),
        a2uiDataModel: dataModel,
      };
    case "progress_group":
      return {
        kind: "progress_group",
        id,
        title: compiled.title,
        items: compiled.progress.map((p) => ({
          id: p.id,
          label: p.label,
          detail: p.detail || undefined,
          fraction: p.fraction,
          percent: Math.max(0, Math.min(100, Math.round(p.fraction * 100))),
          bindingPath: p.bindingPath,
          textFallback: p.textFallback,
        })),
        a2uiDataModel: dataModel,
      };
    case "table":
      return {
        kind: "table",
        id,
        title: compiled.title,
        columns: [...compiled.columns],
        rows: compiled.rows.map((r) => [...r]),
      };
    case "preview_card":
      return {
        kind: "preview_card",
        id,
        title: compiled.preview?.title ?? compiled.title,
        description: compiled.preview?.subtitle ?? compiled.subtitle,
        url: compiled.preview?.url,
        live: compiled.preview?.live ?? false,
      };
    case "toggle_group":
      return {
        kind: "toggle_group",
        id,
        title: compiled.title,
        titleExpr: compiled.titleExpr,
        subtitle: compiled.subtitle,
        subtitleItems: compiled.subtitleItems,
        items: compiled.toggles.map((t) => ({
          id: t.id,
          label: t.label,
          schedule: t.schedule || undefined,
          enabled: t.enabled,
          bindingPath: t.bindingPath,
        })),
        a2uiDataModel: dataModel,
      };
  }
}

function attachCompiledBlockDecisionMetadata(
  block: GenUiBlock,
  rawRecord: Record<string, unknown>,
): GenUiBlock {
  if (!isRenderableGenUiBlock(block)) return block;
  if (block.kind === "choice_list") {
    const container = findGenUiDecisionContainer(rawRecord, true);
    if (!container) return block;
    const items = resolveChoiceItems(block);
    const { claimsByItemIndex, evidence } = resolveGenUiChoiceDecision(items, container);
    const hasClaims = claimsByItemIndex.some((c) => !isOptionClaimsEmpty(c));
    const hasEv = !isCardEvidenceEmpty(evidence);
    const skipped = groundingSkippedOf(container);
    if (!hasClaims && !hasEv && skipped === 0) return block;
    return {
      ...block,
      ...(skipped > 0 ? { groundingSkipped: skipped } : {}),
      items: items.map((item, idx) => {
        const c = claimsByItemIndex[idx] ?? EMPTY_OPTION_CLAIMS;
        return isOptionClaimsEmpty(c) ? item : { ...item, ...c };
      }),
      ...(hasEv ? { decisionEvidence: evidence } : {}),
    };
  }
  if (block.kind === "form") {
    const container = findGenUiDecisionContainer(rawRecord, false);
    if (!container) return block;
    const { blockClaims, evidence } = resolveGenUiFormDecision(container);
    const hasClaims = !isOptionClaimsEmpty(blockClaims);
    const hasEv = !isCardEvidenceEmpty(evidence);
    const skipped = groundingSkippedOf(container);
    return hasClaims || hasEv || skipped > 0
      ? {
          ...block,
          ...(skipped > 0 ? { groundingSkipped: skipped } : {}),
          ...(hasClaims ? { blockClaims } : {}),
          ...(hasEv ? { decisionEvidence: evidence } : {}),
        }
      : block;
  }
  return block;
}

function fieldText(value: unknown): string | undefined {
  if (typeof value === "string") return value;
  return typeof value === "number" || typeof value === "boolean" ? String(value) : undefined;
}

function normalizeFormField(raw: unknown, index: number): GenUiFormField {
  const source = raw as GenUiFormField & { type?: unknown; checked?: unknown };
  const field = {
    ...source,
    label: fieldText(source.label)?.trim() || resolveFieldKey(source, index),
    value: fieldText(source.value),
    defaultValue: fieldText(source.defaultValue),
  };
  const type = typeof field.type === "string" ? field.type.trim().toLowerCase() : "";
  if (type !== "checkbox" && type !== "boolean") return field;
  const checked: unknown = source.checked ?? source.value ?? source.defaultValue;
  return {
    ...field,
    value: checked === true ? "true" : "false",
    required: false,
    control: "checkbox",
  };
}

function cardViewBlock(source: unknown, id: string | undefined): GenUiCardViewBlock | null {
  const view = resolveA2UiCardView(source);
  return view ? { ...view, id } : null;
}

export function normalizeServerGenUiBlock(
  raw: Record<string, unknown> | readonly unknown[],
  fallbackBlockId?: string,
): GenUiBlock {
  if (Array.isArray(raw)) {
    const view = cardViewBlock(raw, fallbackBlockId);
    if (view) return view;
    const validated = validateAndClassifyA2UiSurface(raw);
    if (!validated.ok) {
      return {
        kind: validated.code,
        id: fallbackBlockId,
        fallbackText: validated.fallbackText,
      };
    }
    return compiledA2UiToBlock(
      validated.block,
      validated.surface.surfaceId || fallbackBlockId,
      validated.surface.dataModel,
    );
  }

  const record = raw as Record<string, unknown>;
  const id =
    typeof record.blockId === "string"
      ? record.blockId
      : typeof record.id === "string"
        ? record.id
        : typeof record.surfaceId === "string"
          ? record.surfaceId
          : fallbackBlockId;

  if (record.kind === "fallback" && typeof record.fallbackText === "string") {
    return record.allowComposerReply === false
      ? { kind: "refused_card", id }
      : { kind: "text_only_card", id, text: record.fallbackText };
  }

  const hasDirectA2Ui = Array.isArray(record.components) || Array.isArray(record.messages);
  if (hasDirectA2Ui) {
    const view = cardViewBlock(record, id);
    if (view) return view;
    const validated = validateAndClassifyA2UiSurface(record);
    if (!validated.ok) {
      return {
        kind: validated.code,
        id,
        title: typeof record.title === "string" ? record.title : undefined,
        fallbackText: validated.fallbackText,
      };
    }
    return attachCompiledBlockDecisionMetadata(
      compiledA2UiToBlock(validated.block, id, validated.surface.dataModel),
      record,
    );
  }

  if (record.a2ui !== undefined) {
    if (typeof record.kind !== "string" && typeof record.componentType !== "string") {
      const view = cardViewBlock(record.a2ui, id);
      if (view) return view;
    }
    const validated = validateAndClassifyA2UiSurface(record.a2ui);
    if (!validated.ok) {
      return {
        kind: validated.code,
        id,
        title: typeof record.title === "string" ? record.title : undefined,
        fallbackText:
          (typeof record.fallback === "string" ? record.fallback : undefined) ??
          validated.fallbackText,
      };
    }
    if (typeof record.kind !== "string" && typeof record.componentType !== "string") {
      return attachCompiledBlockDecisionMetadata(
        compiledA2UiToBlock(validated.block, id, validated.surface.dataModel),
        record,
      );
    }
  }

  const kind =
    typeof record.kind === "string"
      ? record.kind
      : typeof record.componentType === "string"
        ? record.componentType
        : "unknown";
  const title = typeof record.title === "string" ? record.title : undefined;
  const subtitle = typeof record.subtitle === "string" ? record.subtitle : undefined;
  const payload =
    record.payload && typeof record.payload === "object"
      ? (record.payload as Record<string, unknown>)
      : null;

  if (kind === "form") {
    const rawFields = firstGenUiArray(record, ["fields"]);
    const block: GenUiFormBlock = {
      kind: "form",
      id,
      title,
      subtitle,
      submitLabel: typeof record.submitLabel === "string" ? record.submitLabel : undefined,
      fields: rawFields.map(normalizeFormField),
    };
    return attachCompiledBlockDecisionMetadata(block, record);
  }
  if (kind === "choice_list") {
    const rawItems = firstGenUiArray(record, ["options", "items"]).filter(
      (entry): entry is Record<string, unknown> =>
        typeof entry === "object" && entry !== null && !Array.isArray(entry),
    );
    const block: GenUiChoiceListBlock = {
      kind: "choice_list",
      id,
      title,
      subtitle,
      items: rawItems.map((entry, index) => ({
        id: typeof entry.id === "string" ? entry.id : `choice_${index}`,
        label:
          typeof entry.label === "string"
            ? entry.label
            : typeof entry.title === "string"
              ? entry.title
              : "",
        detail:
          typeof entry.detail === "string"
            ? entry.detail
            : typeof entry.subtitle === "string"
              ? entry.subtitle
              : undefined,
      })),
    };
    return attachCompiledBlockDecisionMetadata(block, record);
  }
  if (kind === "progress_group") {
    const rawItems = Array.isArray(record.items)
      ? record.items
      : Array.isArray(record.progress)
        ? record.progress
        : Array.isArray(payload?.progressItems)
          ? payload.progressItems
          : [];
    return {
      kind: "progress_group",
      id,
      title,
      items: (rawItems as Array<Record<string, unknown>>).map((entry, index) => {
        const draft: GenUiProgressItem = {
          id: typeof entry.id === "string" ? entry.id : `progress_${index}`,
          label: typeof entry.label === "string" ? entry.label : "",
          detail: typeof entry.detail === "string" ? entry.detail : undefined,
          percent: typeof entry.percent === "number" ? entry.percent : undefined,
          fraction: typeof entry.fraction === "number" ? entry.fraction : undefined,
        };
        return {
          ...draft,
          percent: resolveProgressPercent(draft),
        };
      }),
    };
  }
  if (kind === "table") {
    const columns = Array.isArray(record.columns)
      ? (record.columns as string[])
      : Array.isArray(payload?.tableHeaders)
        ? (payload.tableHeaders as string[])
        : [];
    const rows = Array.isArray(record.rows)
      ? (record.rows as string[][])
      : Array.isArray(payload?.tableRows)
        ? (payload.tableRows as string[][])
        : [];
    return { kind: "table", id, title, columns, rows };
  }
  if (kind === "preview_card") {
    const preview =
      record.preview && typeof record.preview === "object"
        ? (record.preview as Record<string, unknown>)
        : null;
    return {
      kind: "preview_card",
      id,
      title:
        (typeof preview?.title === "string" ? preview.title : undefined) ??
        (typeof payload?.previewTitle === "string" ? payload.previewTitle : undefined) ??
        title ??
        "",
      description:
        (typeof record.description === "string" ? record.description : undefined) ??
        (typeof preview?.subtitle === "string" ? preview.subtitle : undefined) ??
        (typeof payload?.previewSubtitle === "string" ? payload.previewSubtitle : undefined) ??
        subtitle,
      url:
        (typeof record.url === "string" ? record.url : undefined) ??
        (typeof preview?.url === "string" ? preview.url : undefined) ??
        (typeof payload?.previewUrl === "string" ? payload.previewUrl : undefined),
      live:
        typeof record.live === "boolean"
          ? record.live
          : typeof preview?.live === "boolean"
            ? preview.live
            : typeof payload?.previewLive === "boolean"
              ? payload.previewLive
              : false,
    };
  }
  if (kind === "toggle_group") {
    const rawItems = Array.isArray(record.items)
      ? record.items
      : Array.isArray(record.toggles)
        ? record.toggles
        : Array.isArray(payload?.toggles)
          ? payload.toggles
          : [];
    return {
      kind: "toggle_group",
      id,
      title,
      subtitle,
      items: rawItems as GenUiToggleItem[],
    };
  }
  return {
    kind,
    id,
    title,
    fallbackText:
      (typeof record.fallbackText === "string" ? record.fallbackText : undefined) ??
      (typeof record.fallback === "string" ? record.fallback : undefined) ??
      (typeof payload?.fallbackText === "string" ? payload.fallbackText : undefined),
  };
}

export function isRenderableGenUiBlock(block: GenUiBlock): block is GenUiAllowedBlock {
  switch (block.kind) {
    case "composable_card":
      return "surface" in block;
    case "refused_card":
      return true;
    case "text_only_card":
      return "text" in block;
    case "form":
      return "fields" in block && Array.isArray(block.fields);
    case "choice_list":
      return (
        ("items" in block && Array.isArray(block.items)) ||
        ("options" in block && Array.isArray(block.options))
      );
    case "progress_group":
      return (
        ("items" in block && Array.isArray(block.items)) ||
        ("progress" in block && Array.isArray(block.progress))
      );
    case "toggle_group":
      return (
        ("items" in block && Array.isArray(block.items)) ||
        ("toggles" in block && Array.isArray(block.toggles))
      );
    case "table":
      return (
        "columns" in block &&
        Array.isArray(block.columns) &&
        "rows" in block &&
        Array.isArray(block.rows)
      );
    case "preview_card":
      return "title" in block && typeof block.title === "string";
    default:
      return false;
  }
}

function safeSubmitLabel(
  requested: string | undefined,
  locale: "ko" | "en",
  defaultLabel?: string,
): string {
  const fallback = defaultLabel ?? (locale === "en" ? "Send to review" : "보내기");
  const trimmed = requested?.trim();
  if (!trimmed || FORBIDDEN_APPROVAL_LABEL_RE.test(trimmed)) {
    return fallback;
  }
  return trimmed;
}

function isSafeHttpUrl(url: string | undefined): url is string {
  if (!url) return false;
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

function buildFallbackText(block: GenUiUnknownBlock, locale: "ko" | "en"): string {
  const body = block.fallbackText ?? block.fallback ?? block.text ?? block.title;
  if (body && body.trim().length > 0) {
    return body;
  }
  return locale === "en"
    ? `Unsupported agent UI block (${block.kind}) rendered as plain text.`
    : `허용 목록 밖의 에이전트 UI(${block.kind})를 일반 텍스트로 표시했습니다.`;
}

export interface GenUiFrameProps extends React.ComponentProps<"section"> {
  agentName: string;
  hue?: string;
  live?: boolean;
  locale?: "ko" | "en";
}

export function GenUiFrame({
  agentName,
  hue,
  live = false,
  locale = "ko",
  className,
  style,
  children,
  ...props
}: GenUiFrameProps) {
  const resolvedStyle = hue ? ({ "--genui-hue": hue, ...style } as React.CSSProperties) : style;

  return (
    <section
      data-slot="genui-frame"
      data-authority="agent-rendered"
      data-agent-name={agentName}
      className={cn("genui", className)}
      style={resolvedStyle}
      {...props}
    >
      <p data-slot="genui-provenance" className="genui-head">
        <DsIcon name="layers" size={13} />
        {locale === "en" ? (
          <span>
            Rendered by <span className="by">{agentName}</span>
          </span>
        ) : (
          <span>
            이 영역은 <span className="by">{agentName}</span>가 그렸습니다
          </span>
        )}
        {live && (
          <span className="live">
            <i aria-hidden="true" />
            <span>{locale === "en" ? "Live" : "실시간"}</span>
          </span>
        )}
      </p>
      {children}
    </section>
  );
}

function GenUiFormRenderer({
  block,
  locale,
  readOnly = false,
  pending = false,
  submitted = false,
  submitError = false,
  submitNote,
  onSubmitReview,
  onA2UiAction,
}: {
  block: GenUiFormBlock;
  locale: "ko" | "en";
  readOnly?: boolean;
  pending?: boolean;
  submitted?: boolean;
  submitError?: boolean;
  submitNote?: string;
  onSubmitReview?: (submission: { blockId?: string; values: Record<string, string> }) => void;
  onA2UiAction?: (event: { readonly action: A2UiActionPayload }) => void;
}) {
  const formInstanceId = React.useId();
  const resolvedBlockId = block.id ?? block.blockId;
  const blockRecord = block as unknown as Record<string, unknown>;
  const decisionContainer = findGenUiDecisionContainer(blockRecord, false);
  const skipped = block.groundingSkipped ?? groundingSkippedOf(decisionContainer);
  const { blockClaims, evidence } = resolveGenUiFormDecision(
    decisionContainer,
    block.blockClaims,
    block.decisionEvidence,
  );
  const hasDecisionData =
    !isOptionClaimsEmpty(blockClaims) || !isCardEvidenceEmpty(evidence) || skipped > 0;
  const emptyOptionLabels = new Map<string, string>();
  const [values, setValues] = React.useState<Record<string, string>>(() =>
    Object.fromEntries(
      block.fields.map((field, index) => [
        resolveFieldKey(field, index),
        field.value ?? field.defaultValue ?? "",
      ]),
    ),
  );
  const [dataModel, setDataModel] = React.useState<Record<string, unknown>>(() => ({
    ...(block.a2uiDataModel ?? {}),
  }));
  const [touchedFields, setTouchedFields] = React.useState<Record<string, boolean>>({});
  const [submitAttempted, setSubmitAttempted] = React.useState(false);

  const hasFieldChecks = block.fields.some((f) => f.checks && f.checks.length > 0);
  const fieldErrorsByKey = new Map<string, readonly string[]>();
  const requiredMsg = locale === "en" ? "This field is required." : "필수 입력 항목입니다.";
  for (const [index, field] of block.fields.entries()) {
    const key = resolveFieldKey(field, index);
    const msgs: string[] = [];
    if (field.required && (values[key] ?? "").trim().length === 0) msgs.push(requiredMsg);
    if (field.checks?.length) {
      const res = evaluateA2UiChecks(field.checks, dataModel, sanitizeLiveText);
      if (!res.ok) msgs.push(res.message);
      else if (!res.valid) msgs.push(...res.failures.map((f) => f.message));
    }
    if (msgs.length > 0) fieldErrorsByKey.set(key, msgs);
  }
  const hasValidationErrors = fieldErrorsByKey.size > 0;
  const liveTitle = liveTitleOf(block.titleExpr, dataModel, block.title);
  const liveSubtitles = resolveLiveSubtitleLines(block.subtitleItems, block.subtitle, dataModel);
  const liveSubtitleKeys = uniqueKeys(liveSubtitles);
  const controlsLocked = readOnly || pending || submitted;

  const handleSubmit = (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (controlsLocked) return;
    if (hasValidationErrors) {
      setSubmitAttempted(true);
      return;
    }
    const snapshotValues = { ...values };
    onSubmitReview?.({ blockId: resolvedBlockId, values: snapshotValues });
    if (onA2UiAction) {
      onA2UiAction(
        buildA2UiActionEvent({
          name: block.actionName ?? "genui.submit",
          surfaceId: resolvedBlockId ?? "default",
          sourceComponentId: "submit_btn",
          context: { values: snapshotValues, dataModel },
        }),
      );
    }
  };

  return (
    <form
      data-slot="genui-form"
      noValidate={hasFieldChecks || undefined}
      onSubmit={handleSubmit}
      className="flex flex-col gap-[var(--s3u)]"
    >
      {liveTitle && <p className="t-ui text-fg">{liveTitle}</p>}
      {liveSubtitles.length > 0 && (
        <div data-slot="genui-form-subtitles" className="flex flex-col gap-[var(--s1u)]">
          {liveSubtitles.map((line, idx) => (
            <p key={liveSubtitleKeys[idx]} className="t-2xs text-fg3">
              {line}
            </p>
          ))}
        </div>
      )}
      {hasDecisionData && (
        <div data-slot="genui-decision-evidence" className="flex flex-col gap-[var(--s2u)]">
          <DecisionCardHeader
            evidence={evidence}
            optionLabelsById={emptyOptionLabels}
            showProvenance
          />
          <DecisionOptionClaimsSection claims={blockClaims} className="pl-0" />
          <DecisionUnverifiedSection
            items={evidence.unverified}
            overflow={evidence.unverifiedOverflow}
            optionLabelsById={emptyOptionLabels}
          />
          <DecisionGroundingSkipped count={skipped} />
        </div>
      )}
      {block.fields.map((field, index) => {
        const key = resolveFieldKey(field, index);
        const liveLabel = liveFieldOf(field.labelExpr, dataModel, field.label) ?? field.label;
        const livePlaceholder =
          liveFieldOf(field.placeholderExpr, dataModel, field.placeholder) ?? field.placeholder;
        const errors = fieldErrorsByKey.get(key) ?? [];
        const showError = (touchedFields[key] || submitAttempted) && errors.length > 0;
        const fieldId = `genui-field-${formInstanceId}-${resolvedBlockId ?? "form"}-${key}`;
        const errorNote = showError && (
          <span role="alert" data-slot="genui-field-error" className="t-3xs text-failed">
            {errors[0]}
          </span>
        );
        const change = (nextValue: string, modelValue: unknown) => {
          if (controlsLocked) return;
          setTouchedFields((prev) => (prev[key] ? prev : { ...prev, [key]: true }));
          setValues((prev) => ({ ...prev, [key]: nextValue }));
          const path = field.bindingPath;
          if (path) setDataModel((prev) => setJsonPointer(prev, path, modelValue));
        };
        if (field.control === "checkbox") {
          return (
            <div key={key} className="grid gap-[var(--s1_5u)]">
              <label
                htmlFor={fieldId}
                className="flex min-h-[var(--sz-control-sm)] items-center gap-[var(--s2u)] t-2xs text-fg"
              >
                <input
                  id={fieldId}
                  type="checkbox"
                  name={key}
                  disabled={controlsLocked}
                  aria-invalid={showError ? true : undefined}
                  checked={values[key] === "true"}
                  onChange={(event) =>
                    change(event.target.checked ? "true" : "false", event.target.checked)
                  }
                />
                <span className="min-w-0 break-words">{liveLabel}</span>
              </label>
              {errorNote}
            </div>
          );
        }
        return (
          <div key={key} className="grid gap-[var(--s1_5u)]">
            <label htmlFor={fieldId} className="t-3xs text-fg4">
              {liveLabel}
            </label>
            <Input
              id={fieldId}
              type="text"
              name={key}
              disabled={controlsLocked}
              required={field.required}
              placeholder={livePlaceholder}
              aria-invalid={showError ? true : undefined}
              value={values[key] ?? ""}
              onChange={(event) => change(event.target.value, event.target.value)}
              className="h-auto"
            />
            {errorNote}
          </div>
        );
      })}
      <div className="mt-[var(--s1u)] flex flex-wrap items-center gap-[var(--s3u)]">
        <span className="flex-1 t-3xs text-fg4">
          {submitNote ??
            block.reviewNote ??
            (locale === "en"
              ? "Submits to an approval card before executing"
              : "보내면 승인 카드로 올라갑니다")}
        </span>
        {pending && (
          <span className="t-3xs text-fg3">{locale === "en" ? "Sending…" : "전송 중…"}</span>
        )}
        {submitted && <span className="t-3xs text-fg3">{locale === "en" ? "Sent" : "전송됨"}</span>}
        {submitError && !pending && !submitted && (
          <span role="alert" className="t-3xs text-status-failed">
            {locale === "en"
              ? "Failed to send. Please try again."
              : "전송하지 못했습니다. 다시 시도해 주세요."}
          </span>
        )}
        <Button type="submit" variant="action" size="sm" disabled={controlsLocked}>
          {safeSubmitLabel(block.submitLabel, locale)}
        </Button>
      </div>
    </form>
  );
}

function GenUiChoiceListRenderer({
  block,
  locale,
  readOnly = false,
  confirmChoice = false,
  pending = false,
  submitted = false,
  submitError = false,
  onSelectChoice,
  onConfirmChoice,
  onWriteOwn,
  onA2UiAction,
}: {
  block: GenUiChoiceListBlock;
  locale: "ko" | "en";
  readOnly?: boolean;
  confirmChoice?: boolean;
  pending?: boolean;
  submitted?: boolean;
  submitError?: boolean;
  onSelectChoice?: (choiceId: string, blockId?: string) => void;
  onConfirmChoice?: (selection: {
    readonly blockId?: string;
    readonly choiceId: string;
    readonly label: string;
  }) => void;
  onWriteOwn?: () => void;
  onA2UiAction?: (event: { readonly action: A2UiActionPayload }) => void;
}) {
  const items = resolveChoiceItems(block);
  const resolvedBlockId = block.id ?? block.blockId;
  const blockRecord = block as unknown as Record<string, unknown>;
  const skipped =
    block.groundingSkipped ?? groundingSkippedOf(findGenUiDecisionContainer(blockRecord));
  const { claimsByItemIndex, evidence } = resolveGenUiChoiceDecision(
    items,
    blockRecord,
    block.decisionEvidence,
  );
  const optionLabelsById = new Map(
    items.map((item) => [item.id, item.label || item.title || cleanText(item.id)]),
  );
  const hasDecisionData =
    claimsByItemIndex.some((claims) => !isOptionClaimsEmpty(claims)) ||
    !isCardEvidenceEmpty(evidence) ||
    skipped > 0;
  const itemKeys = uniqKeys(items.map((item) => item.id));
  const [selectedId, setSelectedId] = React.useState<string | undefined>(
    () => items.find((item) => item.selected)?.id,
  );
  const [localModelOverrides, setLocalModelOverrides] = React.useState<
    readonly { readonly path: string; readonly value: unknown }[]
  >([]);
  const dataModel = React.useMemo(() => {
    let model: Record<string, unknown> = { ...(block.a2uiDataModel ?? {}) };
    for (const override of localModelOverrides) {
      model = setJsonPointer(model, override.path, override.value);
    }
    return model;
  }, [block.a2uiDataModel, localModelOverrides]);
  const liveTitle = liveTitleOf(block.titleExpr, dataModel, block.title);
  const liveSubtitles = resolveLiveSubtitleLines(block.subtitleItems, block.subtitle, dataModel);
  const liveSubtitleKeys = uniqueKeys(liveSubtitles);
  const controlsLocked = readOnly || pending || submitted;
  const selectedItem = items.find((item) => item.id === selectedId);
  const selectedLabel = selectedItem
    ? selectedItem.label || selectedItem.title || cleanText(selectedItem.id)
    : "";
  const confirmLabel = safeSubmitLabel(
    block.submitLabel,
    locale,
    locale === "en" ? "Select" : "선택",
  );

  return (
    <div data-slot="genui-choice-list" className="flex flex-col gap-1.5">
      {liveTitle && <p className="mb-1.5 t-ui text-fg">{liveTitle}</p>}
      {liveSubtitles.length > 0 && (
        <div
          data-slot="genui-choice-subtitles"
          className="mb-[var(--s1_5u)] flex flex-col gap-[var(--s1u)]"
        >
          {liveSubtitles.map((line, idx) => (
            <p key={liveSubtitleKeys[idx]} className="t-2xs text-fg3">
              {line}
            </p>
          ))}
        </div>
      )}
      <DecisionCardHeader
        evidence={evidence}
        optionLabelsById={optionLabelsById}
        showProvenance={hasDecisionData}
      />
      {items.map((item, idx) => {
        const active = selectedId === item.id;
        const primaryLabel = item.label || item.title || cleanText(item.id);
        const detailText = item.detail ?? item.subtitle;
        const itemClaims = claimsByItemIndex[idx] ?? EMPTY_OPTION_CLAIMS;
        const hasItemClaims = !isOptionClaimsEmpty(itemClaims);
        const isRecommended = evidence.recommendation?.optionId === item.id;
        const choiceButton = (
          <Button
            key={hasItemClaims ? undefined : itemKeys[idx]}
            type="button"
            variant="ghost"
            disabled={controlsLocked}
            aria-pressed={active}
            onClick={() => {
              if (controlsLocked) return;
              setSelectedId(item.id);
              const nextModel = item.bindingPath
                ? setJsonPointer(dataModel, item.bindingPath, item.id)
                : dataModel;
              if (item.bindingPath) {
                const bindingPath = item.bindingPath;
                setLocalModelOverrides((prev) => [
                  ...prev.filter((entry) => entry.path !== bindingPath),
                  { path: bindingPath, value: item.id },
                ]);
              }
              if (confirmChoice) return;
              onSelectChoice?.(item.id, resolvedBlockId);
              if (onA2UiAction) {
                onA2UiAction(
                  buildA2UiActionEvent({
                    name: "genui.select_choice",
                    surfaceId: resolvedBlockId ?? "default",
                    sourceComponentId: item.id,
                    context: { choiceId: item.id, dataModel: nextModel },
                  }),
                );
              }
            }}
            className={cn(
              "h-auto w-full cursor-pointer justify-start gap-[var(--s2_5u)] rounded-[var(--r-md)] border-0 px-[var(--s3u)] py-[var(--s2u)] text-left font-normal whitespace-normal transition-colors disabled:cursor-default",
              active
                ? "bg-s2 shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--genui-hue,var(--agent-2))_50%,transparent)]"
                : "bg-transparent hover:bg-s2/60",
            )}
          >
            <span
              className="shrink-0"
              style={{ color: active ? "var(--genui-hue, var(--agent-2))" : "var(--fg4)" }}
            >
              <DsIcon name={active ? "check" : "idle"} size={15} />
            </span>
            <span className="grid min-w-0 flex-1 gap-[var(--s0_5u)]">
              <span className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                <span className="t-2xs text-fg">{primaryLabel}</span>
                {isRecommended && <DecisionRecommendationBadge />}
              </span>
              {detailText && <span className="t-3xs text-fg4">{detailText}</span>}
            </span>
          </Button>
        );
        if (!hasItemClaims) {
          return choiceButton;
        }
        return (
          <div
            key={itemKeys[idx]}
            data-slot="genui-choice-option-wrapper"
            data-option-id={item.id}
            className="flex flex-col gap-1.5"
          >
            {choiceButton}
            <DecisionOptionClaimsSection claims={itemClaims} />
          </div>
        );
      })}
      <DecisionUnverifiedSection
        items={evidence.unverified}
        overflow={evidence.unverifiedOverflow}
        optionLabelsById={optionLabelsById}
      />
      <DecisionGroundingSkipped count={skipped} />
      {confirmChoice && items.length > 0 && (
        <div className="flex min-w-0 flex-wrap items-center gap-[var(--s2u)] pt-[var(--s1u)]">
          <Button
            type="button"
            variant="action"
            size="sm"
            data-slot="genui-choice-confirm"
            disabled={controlsLocked || !selectedItem || !selectedLabel}
            onClick={() => {
              if (controlsLocked || !selectedItem || !selectedLabel) return;
              onConfirmChoice?.({
                blockId: resolvedBlockId,
                choiceId: selectedItem.id,
                label: selectedLabel,
              });
              if (onA2UiAction) {
                onA2UiAction(
                  buildA2UiActionEvent({
                    name: block.actionName ?? "genui.select_choice",
                    surfaceId: resolvedBlockId ?? "default",
                    sourceComponentId: selectedItem.id,
                    context: { choiceId: selectedItem.id, dataModel },
                  }),
                );
              }
            }}
          >
            {confirmLabel}
          </Button>
          {onWriteOwn && !controlsLocked && (
            <Button type="button" variant="ghost" size="sm" onClick={onWriteOwn}>
              {locale === "en" ? "Write my own" : "직접 쓸게요"}
            </Button>
          )}
          {pending && (
            <span className="t-3xs text-fg3">{locale === "en" ? "Sending…" : "전송 중…"}</span>
          )}
          {submitted && (
            <span className="t-3xs text-fg3">{locale === "en" ? "Sent" : "전송됨"}</span>
          )}
          {submitError && !pending && !submitted && (
            <span role="alert" className="t-3xs text-status-failed">
              {locale === "en"
                ? "Failed to send. Please select again."
                : "전송하지 못했습니다. 다시 선택해 주세요."}
            </span>
          )}
        </div>
      )}
    </div>
  );
}

function GenUiProgressGroupRenderer({
  block,
  agentName,
  locale,
}: {
  block: GenUiProgressGroupBlock;
  agentName: string;
  locale: "ko" | "en";
}) {
  const items = resolveProgressItems(block);
  return (
    <div data-slot="genui-progress-group">
      {(block.title || block.timestamp) && (
        <div className="mb-2.5 flex items-center gap-[var(--s2u)]">
          {block.title && <p className="flex-1 t-ui text-fg">{block.title}</p>}
          {block.timestamp && <span className="t-3xs text-fg4">{block.timestamp}</span>}
        </div>
      )}
      {items.map((item) => {
        const pct = resolveProgressPercent(item);
        const done = item.done ?? pct >= 100;
        const pctText =
          item.statusLabel ?? (done ? (locale === "en" ? "Done" : "완료") : `${pct}%`);
        return (
          <div key={item.id} className="genui-progress">
            <span className="justify-self-center">
              <BotCharacter
                seed={`${agentName}:${item.id}`}
                size={20}
                ground="s1"
                showPip={false}
                state={done ? "READY_TO_MERGE" : "WORKING"}
              />
            </span>
            <span className="grid min-w-0 gap-0.5">
              <span className="t-2xs text-fg2">{item.label}</span>
              {item.detail && <span className="t-3xs text-fg4">{item.detail}</span>}
            </span>
            <span className="mono t-2xs text-fg3">{pctText}</span>
            <span
              className="genui-bar"
              role="progressbar"
              aria-valuenow={pct}
              aria-valuemin={0}
              aria-valuemax={100}
            >
              <i style={{ inlineSize: `${pct}%` }} data-done={done ? "true" : undefined} />
            </span>
          </div>
        );
      })}
    </div>
  );
}

function uniqueKeys(items: readonly string[]): string[] {
  const seen = new Map<string, number>();
  return items.map((raw) => {
    const count = (seen.get(raw) ?? 0) + 1;
    seen.set(raw, count);
    return count === 1 ? raw : `${raw}#${count}`;
  });
}

function GenUiTableRenderer({ block }: { block: GenUiTableBlock }) {
  const columnKeys = uniqueKeys(block.columns);
  const rowKeys = uniqueKeys(block.rows.map((row) => row.join("\u001f")));

  return (
    <div data-slot="genui-table">
      {block.title && <p className="mb-2.5 t-ui text-fg">{block.title}</p>}
      <div className="overflow-x-auto">
        <table className="dt">
          <thead>
            <tr>
              {block.columns.map((column, colIdx) => (
                <th key={columnKeys[colIdx]}>{column}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {block.rows.map((row, rowIdx) => {
              const cellKeys = uniqueKeys(row);
              return (
                <tr key={rowKeys[rowIdx]}>
                  {row.map((cell, cellIdx) => (
                    <td key={`${rowKeys[rowIdx]}:${cellKeys[cellIdx]}`}>{cell}</td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function GenUiPreviewCardRenderer({ block }: { block: GenUiPreviewCardBlock }) {
  const title = block.preview?.title ?? block.title;
  const description = block.description ?? block.preview?.subtitle ?? block.subtitle;
  const rawUrl = block.url ?? block.preview?.url;
  const safeHref = isSafeHttpUrl(rawUrl) ? rawUrl : undefined;
  return (
    <div data-slot="genui-preview-card" className="genui-preview">
      <div className="genui-preview-media">
        <DsIcon name="files" size={20} />
      </div>
      <div className="p-[var(--s3u)]">
        <div className="flex items-center gap-[var(--s2u)]">
          <span className="flex-1 t-ui text-fg">{title}</span>
          {block.statusText && <span className="t-3xs text-fg3">{block.statusText}</span>}
        </div>
        {description && <p className="mt-1.5 t-2xs text-fg3">{description}</p>}
        {rawUrl && (
          <p
            className="mt-[var(--s2u)] t-2xs"
            style={{ color: "var(--genui-hue, var(--agent-2))" }}
          >
            {safeHref ? (
              <a href={safeHref} target="_blank" rel="noopener noreferrer" className="underline">
                {rawUrl}
              </a>
            ) : (
              rawUrl
            )}
          </p>
        )}
      </div>
    </div>
  );
}

function GenUiToggleGroupRenderer({
  block,
  locale,
  readOnly = false,
  onToggle,
  onA2UiAction,
  toggleStates,
  toggleDisabled = false,
  togglePendingItemId = null,
  toggleStatusNote,
  toggleError,
  toggleMeta,
}: {
  block: GenUiToggleGroupBlock;
  locale: "ko" | "en";
  readOnly?: boolean;
  onToggle?: (toggleId: string, enabled: boolean, blockId?: string) => void;
  onA2UiAction?: (event: { readonly action: A2UiActionPayload }) => void;
  toggleStates?: Readonly<Record<string, boolean>>;
  toggleDisabled?: boolean;
  togglePendingItemId?: string | null;
  toggleStatusNote?: string;
  toggleError?: { readonly code?: string; readonly message: string } | null;
  toggleMeta?: { readonly isRunDoneTruth: false; readonly createsApproval: false };
}) {
  const items = resolveToggleItems(block);
  const resolvedBlockId = block.id ?? block.blockId;
  const [localStates, setLocalStates] = React.useState<Record<string, boolean>>(() =>
    Object.fromEntries(items.map((item) => [item.id, item.enabled])),
  );
  const states = toggleStates ?? localStates;
  const [dataModel, setDataModel] = React.useState<Record<string, unknown>>(() => ({
    ...(block.a2uiDataModel ?? {}),
  }));
  const enabledCount = items.filter((item) => states[item.id] ?? item.enabled).length;
  const liveTitle = liveTitleOf(block.titleExpr, dataModel, block.title);
  const liveSubtitles = resolveLiveSubtitleLines(block.subtitleItems, block.subtitle, dataModel);
  const liveSubtitleKeys = uniqueKeys(liveSubtitles);

  return (
    <div
      data-slot="genui-toggle-group"
      data-block-id={resolvedBlockId}
      data-is-run-done-truth={toggleMeta ? String(toggleMeta.isRunDoneTruth) : undefined}
      data-creates-approval={toggleMeta ? String(toggleMeta.createsApproval) : undefined}
    >
      {liveTitle && (
        <div className="mb-1.5 flex items-center gap-[var(--s2u)]">
          <span className="flex-1 t-ui text-fg">{liveTitle}</span>
          <span className="t-3xs text-fg4">
            {locale === "en" ? `${enabledCount} on` : `${enabledCount}개 켜짐`}
          </span>
        </div>
      )}
      {liveSubtitles.length > 0 && (
        <div
          data-slot="genui-toggle-subtitles"
          className="mb-[var(--s1_5u)] flex flex-col gap-[var(--s1u)]"
        >
          {liveSubtitles.map((line, idx) => (
            <p key={liveSubtitleKeys[idx]} className="t-2xs text-fg3">
              {line}
            </p>
          ))}
        </div>
      )}
      {items.map((item) => {
        const checked = states[item.id] ?? item.enabled;
        const detailText = item.detail ?? item.schedule;
        const itemDisabled = readOnly || toggleDisabled || togglePendingItemId === item.id;
        return (
          <div key={item.id} className="genui-toggle-row">
            <span className="grid min-w-0 flex-1 gap-[var(--s0_5u)]">
              <span className="t-2xs text-fg">{item.label}</span>
              {detailText && <span className="t-3xs text-fg4">{detailText}</span>}
            </span>
            <Switch
              size="sm"
              disabled={itemDisabled}
              checked={checked}
              aria-label={item.label}
              data-checklist-item-id={item.id}
              onCheckedChange={(next) => {
                if (itemDisabled) return;
                if (!toggleStates) {
                  setLocalStates((prev) => ({ ...prev, [item.id]: next }));
                }
                const nextModel = item.bindingPath
                  ? setJsonPointer(dataModel, item.bindingPath, next)
                  : dataModel;
                setDataModel(nextModel);
                onToggle?.(item.id, next, resolvedBlockId);
                if (onA2UiAction) {
                  onA2UiAction(
                    buildA2UiActionEvent({
                      name: "genui.toggle",
                      surfaceId: resolvedBlockId ?? "default",
                      sourceComponentId: item.id,
                      context: { toggleId: item.id, enabled: next, dataModel: nextModel },
                    }),
                  );
                }
              }}
            />
          </div>
        );
      })}
      {toggleStatusNote && (
        <p
          data-testid="bot-checklist-non-truth-note"
          className="mt-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s1_5u)] t-3xs text-fg4"
        >
          {toggleStatusNote}
        </p>
      )}
      {toggleError && (
        <p
          role="alert"
          data-testid="bot-checklist-error"
          data-error-code={toggleError.code}
          className="mt-[var(--s1_5u)] t-3xs text-failed"
        >
          {toggleError.message}
        </p>
      )}
    </div>
  );
}

export interface GenUiSurfaceProps
  extends Omit<React.ComponentProps<"section">, "children" | "onSubmit" | "onToggle"> {
  agentName: string;
  block: GenUiBlock;
  hue?: string;
  locale?: "ko" | "en";
  readOnly?: boolean;
  confirmChoice?: boolean;
  pending?: boolean;
  submitted?: boolean;
  submitError?: boolean;
  submitNote?: string;
  onSubmitReview?: (submission: { blockId?: string; values: Record<string, string> }) => void;
  onSelectChoice?: (choiceId: string, blockId?: string) => void;
  onConfirmChoice?: (selection: {
    readonly blockId?: string;
    readonly choiceId: string;
    readonly label: string;
  }) => void;
  onWriteOwn?: () => void;
  onToggle?: (toggleId: string, enabled: boolean, blockId?: string) => void;
  onA2UiAction?: (event: { readonly action: A2UiActionPayload }) => void;
  onCardReply?: (reply: A2UiCardReply & { readonly blockId?: string }) => void;
  toggleStates?: Readonly<Record<string, boolean>>;
  toggleDisabled?: boolean;
  togglePendingItemId?: string | null;
  toggleStatusNote?: string;
  toggleError?: { readonly code?: string; readonly message: string } | null;
  toggleMeta?: { readonly isRunDoneTruth: false; readonly createsApproval: false };
}

export function GenUiSurface({
  agentName,
  block,
  hue,
  locale = "ko",
  readOnly = false,
  confirmChoice = false,
  pending = false,
  submitted = false,
  submitError = false,
  submitNote,
  onSubmitReview,
  onSelectChoice,
  onConfirmChoice,
  onWriteOwn,
  onToggle,
  onA2UiAction,
  onCardReply,
  toggleStates,
  toggleDisabled,
  togglePendingItemId,
  toggleStatusNote,
  toggleError,
  toggleMeta,
  ...props
}: GenUiSurfaceProps) {
  if (!isRenderableGenUiBlock(block)) {
    const unknownBlock = block as GenUiUnknownBlock;
    const heading =
      locale === "en"
        ? `Plain text fallback (${unknownBlock.kind})`
        : `일반 텍스트로 전환됨 (${unknownBlock.kind})`;
    return (
      <GenUiFrame
        agentName={agentName}
        hue={hue}
        locale={locale}
        data-genui-kind={unknownBlock.kind}
        data-genui-fallback="true"
        data-readonly={readOnly ? "true" : undefined}
        {...props}
      >
        <BotProse heading={heading} text={buildFallbackText(unknownBlock, locale)} />
      </GenUiFrame>
    );
  }

  const live = block.kind === "preview_card" && Boolean(block.live ?? block.preview?.live);

  return (
    <GenUiFrame
      agentName={agentName}
      hue={hue}
      live={live}
      locale={locale}
      data-genui-kind={block.kind}
      data-readonly={readOnly ? "true" : undefined}
      {...props}
    >
      {block.kind === "composable_card" && (
        <A2UiComposableCard
          surface={block.surface}
          locale={locale}
          readOnly={readOnly}
          pending={pending}
          submitted={submitted}
          submitError={submitError}
          onReply={
            onCardReply ? (reply) => onCardReply({ ...reply, blockId: block.id }) : undefined
          }
        />
      )}
      {block.kind === "refused_card" && (
        <p data-slot="a2ui-refused" className="t-ui text-fg2">
          {locale === "en" ? "This card cannot be shown" : "보여 줄 수 없는 카드예요"}
        </p>
      )}
      {block.kind === "text_only_card" && (
        <p data-slot="a2ui-text-only" className="whitespace-pre-wrap break-words t-ui text-fg2">
          {block.text}
        </p>
      )}
      {block.kind === "form" && (
        <GenUiFormRenderer
          block={block}
          locale={locale}
          readOnly={readOnly}
          pending={pending}
          submitted={submitted}
          submitError={submitError}
          submitNote={submitNote}
          onSubmitReview={onSubmitReview}
          onA2UiAction={onA2UiAction}
        />
      )}
      {block.kind === "choice_list" && (
        <GenUiChoiceListRenderer
          block={block}
          locale={locale}
          readOnly={readOnly}
          confirmChoice={confirmChoice}
          pending={pending}
          submitted={submitted}
          submitError={submitError}
          onSelectChoice={onSelectChoice}
          onConfirmChoice={onConfirmChoice}
          onWriteOwn={onWriteOwn}
          onA2UiAction={onA2UiAction}
        />
      )}
      {block.kind === "progress_group" && (
        <GenUiProgressGroupRenderer block={block} agentName={agentName} locale={locale} />
      )}
      {block.kind === "table" && <GenUiTableRenderer block={block} />}
      {block.kind === "preview_card" && <GenUiPreviewCardRenderer block={block} />}
      {block.kind === "toggle_group" && (
        <GenUiToggleGroupRenderer
          block={block}
          locale={locale}
          readOnly={readOnly}
          onToggle={onToggle}
          onA2UiAction={onA2UiAction}
          toggleStates={toggleStates}
          toggleDisabled={toggleDisabled}
          togglePendingItemId={togglePendingItemId}
          toggleStatusNote={toggleStatusNote}
          toggleError={toggleError}
          toggleMeta={toggleMeta}
        />
      )}
    </GenUiFrame>
  );
}
