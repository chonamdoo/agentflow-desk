import {
  type A2UiComponentNode,
  type A2UiSurfaceDocument,
  evaluateA2UiChecks,
  resolveA2UiActionContext,
  resolveBoundBoolean,
  resolveBoundNumber,
  resolveBoundString,
  resolveBoundValue,
  setJsonPointer,
} from "@codeden/contracts";
import { cn } from "cn";
import * as React from "react";
import { stripRecommendedLabel } from "@/components/nara/question-dock-model";
import { Button } from "@/components/ui/button";
import { DsIcon, type DsIconName } from "@/components/ui/ds-icon";
import { Input } from "@/components/ui/input";
import { buttonLabelOf, childNodes, componentIndex } from "./card-view";

export interface A2UiCardReply {
  readonly values: Record<string, string>;
  readonly text: string;
}

type Locale = "ko" | "en";
type Model = Readonly<Record<string, unknown>>;

const INPUTS = new Set(["TextField", "CheckBox", "Slider", "ChoicePicker", "DateTimeInput"]);
const ICONS = new Set<string>([
  "board",
  "think",
  "person",
  "ci",
  "search",
  "close",
  "plus",
  "check",
  "download",
  "copy",
  "lock",
  "shield",
  "bell",
  "filter",
  "terminal",
  "files",
  "play",
  "warn",
  "info",
  "branch",
  "layers",
]);
const MEDIA_WORDS = {
  Image: { ko: "그림", en: "image", unit: "개" },
  Video: { ko: "영상", en: "video", unit: "개" },
  AudioPlayer: { ko: "음성", en: "audio", unit: "개" },
} as const;

type MediaKind = keyof typeof MEDIA_WORDS;

const isMedia = (component: string): component is MediaKind => component in MEDIA_WORDS;

const pointerOf = (bound: unknown): string | null => {
  if (!bound || typeof bound !== "object" || !("@path" in bound)) return null;
  const path = (bound as { "@path": unknown })["@path"];
  return typeof path === "string" ? path : null;
};

const display = (value: unknown): string => {
  if (Array.isArray(value)) return value.map(display).filter(Boolean).join(", ");
  if (value === null || value === undefined) return "";
  return typeof value === "object" ? JSON.stringify(value) : String(value);
};

const safeUrl = (raw: string): string | null => {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? raw : null;
  } catch {
    return null;
  }
};

function topBlocks(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  seen: Set<string>,
): A2UiComponentNode[] {
  if (seen.has(node.id)) return [];
  seen.add(node.id);
  if (node.component !== "Card" && node.component !== "Column") return [node];
  return childNodes(node, byId).flatMap((child) => topBlocks(child, byId, seen));
}

function descendants(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  seen: Set<string> = new Set(),
): A2UiComponentNode[] {
  if (seen.has(node.id)) return [];
  seen.add(node.id);
  return [node, ...childNodes(node, byId).flatMap((child) => descendants(child, byId, seen))];
}

function checksPropOf(node: A2UiComponentNode): unknown {
  const direct = node.props.checks;
  const at = node.props["@checks"];
  if (direct === undefined) return at;
  if (at === undefined) return direct;
  if (Array.isArray(direct) && Array.isArray(at)) return [...direct, ...at];
  return direct;
}

function checkFailures(checks: unknown, model: Model): readonly string[] {
  if (checks === undefined) return [];
  const result = evaluateA2UiChecks(checks, model);
  if (!result.ok) return [result.message];
  return result.valid ? [] : Array.from(new Set(result.failures.map((failure) => failure.message)));
}

function paginate(
  blocks: readonly A2UiComponentNode[],
  byId: ReadonlyMap<string, A2UiComponentNode>,
  inputsPerPage: number,
): A2UiComponentNode[][] {
  const contentBlocks: A2UiComponentNode[] = [];
  const buttonBlocks: A2UiComponentNode[] = [];
  for (const block of blocks) {
    const inside = descendants(block, byId);
    const hasButton = inside.some((node) => node.component === "Button");
    const hasInput = inside.some((node) => INPUTS.has(node.component));
    if (hasButton && !hasInput) buttonBlocks.push(block);
    else contentBlocks.push(block);
  }
  const pages: A2UiComponentNode[][] = [[]];
  let inputs = 0;
  let pickers = 0;
  for (const block of contentBlocks) {
    const inside = descendants(block, byId);
    const moreInputs = inside.filter((node) => INPUTS.has(node.component)).length;
    const morePickers = inside.filter((node) => node.component === "ChoicePicker").length;
    const full = inputs + moreInputs > inputsPerPage || (morePickers > 0 && pickers > 0);
    if (moreInputs > 0 && inputs > 0 && full) {
      pages.push([]);
      inputs = 0;
      pickers = 0;
    }
    pages[pages.length - 1]?.push(block);
    inputs += moreInputs;
    pickers += morePickers;
  }
  if (buttonBlocks.length > 0) {
    pages[pages.length - 1]?.push(...buttonBlocks);
  }
  return pages;
}

function preface(
  page: readonly A2UiComponentNode[],
  byId: ReadonlyMap<string, A2UiComponentNode>,
  model: Model,
  asks: boolean,
): { readonly head: number; readonly end: number } | null {
  if (!asks) return null;
  const end = page.findIndex((block) =>
    descendants(block, byId).some(
      (node) => INPUTS.has(node.component) || node.component === "Button",
    ),
  );
  const before = page.slice(0, end < 0 ? page.length : end);
  const lines = before
    .flatMap((block) => descendants(block, byId))
    .reduce((sum, node) => {
      if (node.component === "Text") {
        const length = resolveBoundString(node.props.text, model).length;
        return sum + Math.max(1, Math.ceil(length / 40));
      }
      return isMedia(node.component) || node.component === "ProgressBar" ? sum + 1 : sum;
    }, 0);
  const head = before[0]?.component === "Text" ? 1 : 0;
  return lines > 3 && before.length > head ? { head, end: before.length } : null;
}

function foldedSummary(
  blocks: readonly A2UiComponentNode[],
  byId: ReadonlyMap<string, A2UiComponentNode>,
  locale: Locale,
): string {
  const nodes = blocks.flatMap((block) => descendants(block, byId));
  const counts = (Object.keys(MEDIA_WORDS) as MediaKind[]).flatMap((kind) => {
    const count = nodes.filter((node) => node.component === kind).length;
    if (count === 0) return [];
    const word = MEDIA_WORDS[kind];
    return locale === "en"
      ? [`${count} ${word.en}${count > 1 ? "s" : ""}`]
      : [`${word.ko} ${count}${word.unit}`];
  });
  if (counts.length === 0) return locale === "en" ? "Show the details" : "설명 보기";
  return locale === "en"
    ? `Show ${counts.join(", ")} and details`
    : `${counts.join(", ")}와 설명 보기`;
}

export function A2UiComposableCard({
  surface,
  locale,
  readOnly = false,
  pending = false,
  submitted = false,
  submitError = false,
  onReply,
}: {
  surface: A2UiSurfaceDocument;
  locale: Locale;
  readOnly?: boolean;
  pending?: boolean;
  submitted?: boolean;
  submitError?: boolean;
  onReply?: (reply: A2UiCardReply) => void;
}) {
  const id = React.useId();
  const byId = React.useMemo(() => componentIndex(surface), [surface]);
  const [model, setModel] = React.useState<Model>(() => ({ ...surface.dataModel }));
  const [loose, setLoose] = React.useState<Readonly<Record<string, unknown>>>({});
  const [pageIndex, setPageIndex] = React.useState(0);
  const [inputsPerPage] = React.useState(() =>
    typeof window !== "undefined" && window.matchMedia?.("(max-width: 640px)").matches ? 3 : 4,
  );
  const locked = readOnly || pending || submitted;
  const root = byId.get(surface.root);
  const blocks = root ? topBlocks(root, byId, new Set()) : [];
  const pages = paginate(blocks, byId, inputsPerPage);
  const current = Math.min(pageIndex, pages.length - 1);
  const last = current === pages.length - 1;
  const page = pages[current] ?? [];
  const asks = surface.components.some(
    (node) => INPUTS.has(node.component) || node.component === "Button",
  );
  const fold = current === 0 ? preface(page, byId, model, asks) : null;

  const fieldValue = (node: A2UiComponentNode): unknown =>
    node.id in loose ? loose[node.id] : resolveBoundValue(node.props.value, model);
  const change = (node: A2UiComponentNode, value: unknown) => {
    const path = pointerOf(node.props.value);
    if (path) setModel((previous) => setJsonPointer(previous, path, value));
    else setLoose((previous) => ({ ...previous, [node.id]: value }));
  };
  const text = (bound: unknown) => resolveBoundString(bound, model).trim();
  const optionsOf = (node: A2UiComponentNode) =>
    (Array.isArray(node.props.options) ? node.props.options : []).flatMap((option: unknown) => {
      if (!option || typeof option !== "object") return [];
      const record = option as Record<string, unknown>;
      const value = text(record.id ?? record.value);
      if (!value) return [];
      const rawLabel = text(record.label ?? record.title) || value;
      const stripped = stripRecommendedLabel(rawLabel);
      const description = text(record.description ?? record.subtitle ?? record.detail);
      return [
        {
          value,
          label: stripped.label,
          ...(description ? { description } : {}),
          recommended: record.recommended === true || stripped.recommended,
        },
      ];
    });
  const shownValue = (node: A2UiComponentNode): string => {
    const value = fieldValue(node);
    if (node.component === "CheckBox") {
      const checked = value === true || value === "true";
      if (locale === "en") return checked ? "yes" : "no";
      return checked ? "예" : "아니요";
    }
    if (node.component !== "ChoicePicker") return display(value);
    const labels = new Map(optionsOf(node).map((option) => [option.value, option.label]));
    return [value]
      .flat()
      .map((entry) => labels.get(display(entry)) ?? display(entry))
      .filter(Boolean)
      .join(", ");
  };

  const inputErrors = new Map<string, readonly string[]>();
  const requiredMsg = locale === "en" ? "This field is required." : "필수 입력 항목입니다.";
  for (const node of surface.components) {
    if (!INPUTS.has(node.component)) continue;
    const messages: string[] = [];
    const required =
      node.props.required === true ||
      (node.props.required !== undefined && resolveBoundBoolean(node.props.required, model));
    if (required) {
      const value = fieldValue(node);
      const missing =
        node.component === "CheckBox"
          ? !(value === true || value === "true")
          : Array.isArray(value)
            ? value.every((entry) => display(entry).trim().length === 0)
            : display(value).trim().length === 0;
      if (missing) messages.push(requiredMsg);
    }
    messages.push(...checkFailures(checksPropOf(node), model));
    if (messages.length > 0) inputErrors.set(node.id, Array.from(new Set(messages)));
  }
  const hasInputErrors = inputErrors.size > 0;
  const buttonCount = surface.components.filter((node) => node.component === "Button").length;

  const reply = (button: A2UiComponentNode) => {
    const action = button.props.action;
    if (locked || hasInputErrors || !action || typeof action !== "object") return;
    const buttonFailures = checkFailures(checksPropOf(button), model);
    if (buttonFailures.length > 0) return;
    const label = buttonLabelOf(button, byId, model);
    const entries = Object.entries(resolveA2UiActionContext(action)).map(
      ([key, bound]) => [key, display(resolveBoundValue(bound, model))] as const,
    );
    const inputValues: Record<string, string> = {};
    const answers: string[] = [];
    for (const node of surface.components) {
      if (!INPUTS.has(node.component)) continue;
      const rawValue = display(fieldValue(node));
      const key = pointerOf(node.props.value)?.slice(1) || text(node.props.name) || node.id;
      if (rawValue !== "") inputValues[key] = rawValue;
      const name = text(node.props.label) || text(node.props.name);
      const answer = shownValue(node);
      if (answer) answers.push(name ? `${name}: ${answer}` : answer);
    }
    const values =
      entries.length > 0
        ? Object.fromEntries(entries)
        : Object.keys(inputValues).length > 0
          ? { ...inputValues, ...(label && !("reply" in inputValues) ? { reply: label } : {}) }
          : { reply: label };
    const title = blocks.find((node) => node.component === "Text");
    onReply?.({
      values,
      text:
        answers.length > 0
          ? [
              title ? text(title.props.text) : "",
              ...answers,
              ...(buttonCount >= 2 && label ? [label] : []),
            ]
              .filter(Boolean)
              .join("\n")
          : label,
    });
  };

  const render = (node: A2UiComponentNode, path: ReadonlySet<string>): React.ReactNode => {
    if (path.has(node.id)) return null;
    const next = new Set(path).add(node.id);
    const children = () => childNodes(node, byId).map((child) => render(child, next));
    const fieldId = `${id}-${node.id}`;
    const label = text(node.props.label);
    const nodeErrors = inputErrors.get(node.id) ?? [];
    const errorNodes = nodeErrors.map((message) => (
      <p key={message} role="alert" className="t-3xs text-status-failed">
        {message}
      </p>
    ));
    const common = { key: node.id, "data-a2ui": node.component };

    switch (node.component) {
      case "Card":
        return (
          <div {...common} className="flex min-w-0 flex-col gap-2 rounded-lg border p-2.5">
            {children()}
          </div>
        );
      case "Column":
        return (
          <div {...common} className="flex min-w-0 flex-1 flex-col gap-2">
            {children()}
          </div>
        );
      case "Row":
        return (
          <div {...common} className="flex min-w-0 flex-wrap items-center gap-2">
            {children()}
          </div>
        );
      case "List":
        return (
          <ul
            {...common}
            className={cn(
              "flex min-w-0 gap-1.5",
              node.props.direction === "horizontal" ? "flex-wrap" : "flex-col",
            )}
          >
            {childNodes(node, byId).map((child) => (
              <li key={child.id} className="min-w-0">
                {render(child, next)}
              </li>
            ))}
          </ul>
        );
      case "Text": {
        const variant = typeof node.props.variant === "string" ? node.props.variant : "";
        return (
          <p
            {...common}
            className={cn(
              "min-w-0 whitespace-pre-wrap break-words",
              /^h[1-5]$/.test(variant)
                ? "t-ui font-medium text-fg"
                : variant === "caption"
                  ? "t-2xs text-fg3"
                  : "t-ui text-fg2",
            )}
          >
            {text(node.props.text)}
          </p>
        );
      }
      case "Divider":
        return node.props.axis === "vertical" ? (
          <span {...common} aria-hidden="true" className="self-stretch border-l" />
        ) : (
          <hr {...common} className="border-t" />
        );
      case "Icon": {
        const name = text(node.props.name);
        return (
          <span {...common} aria-hidden="true" className="inline-flex shrink-0 text-fg3">
            {ICONS.has(name) ? <DsIcon name={name as DsIconName} size={14} /> : "•"}
          </span>
        );
      }
      case "Image":
      case "Video":
      case "AudioPlayer": {
        const word = MEDIA_WORDS[node.component];
        const name =
          text(node.props.alt ?? node.props.title ?? node.props.description) ||
          (locale === "en" ? word.en : word.ko);
        const href = safeUrl(text(node.props.url));
        const row = (
          <>
            <DsIcon name={node.component === "Image" ? "files" : "play"} size={14} />
            <span className="min-w-0 flex-1 truncate">{name}</span>
            <span className="shrink-0 t-3xs text-fg3">
              {locale === "en" ? word.en : word.ko}
              {href ? (locale === "en" ? " · open" : " · 열기") : ""}
            </span>
          </>
        );
        const rowClass =
          "flex w-full min-w-0 items-center gap-2 rounded-lg border px-2.5 py-2 t-2xs";
        return href ? (
          <a {...common} href={href} target="_blank" rel="noopener noreferrer" className={rowClass}>
            {row}
          </a>
        ) : (
          <div {...common} className={rowClass}>
            {row}
          </div>
        );
      }
      case "ProgressBar": {
        const max = resolveBoundNumber(node.props.max, model) || 1;
        const raw = resolveBoundNumber(node.props.value, model) ?? 0;
        const percent = Math.round(Math.max(0, Math.min(1, raw / max)) * 100);
        return (
          <div {...common} className="flex min-w-0 flex-col gap-1">
            <div className="flex items-center justify-between gap-2 t-2xs text-fg3">
              <span className="min-w-0 truncate">{label}</span>
              <span>{percent}%</span>
            </div>
            <progress
              aria-label={label || (locale === "en" ? "Progress" : "진행률")}
              max={100}
              value={percent}
              className="h-1.5 w-full accent-current"
            />
          </div>
        );
      }
      case "TextField": {
        const long = node.props.variant === "longText";
        const shared = {
          id: fieldId,
          name: pointerOf(node.props.value)?.slice(1) ?? node.id,
          disabled: locked,
          placeholder: text(node.props.placeholder),
          value: display(fieldValue(node)),
          onChange: (event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
            change(node, event.target.value),
        };
        return (
          <div {...common} className="flex min-w-0 flex-col gap-1">
            <label htmlFor={fieldId} className="t-2xs text-fg3">
              {label}
            </label>
            {long ? (
              <textarea {...shared} rows={3} className="w-full rounded-lg border p-2 t-ui" />
            ) : (
              <Input {...shared} inputMode={node.props.variant === "number" ? "decimal" : "text"} />
            )}
            {errorNodes}
          </div>
        );
      }
      case "CheckBox":
        return (
          <div {...common} className="flex min-w-0 flex-col gap-1">
            <label htmlFor={fieldId} className="flex min-w-0 items-center gap-2 t-ui">
              <input
                id={fieldId}
                type="checkbox"
                disabled={locked}
                checked={resolveBoundBoolean(fieldValue(node), model)}
                onChange={(event) => change(node, event.target.checked)}
              />
              <span className="min-w-0 break-words">{label}</span>
            </label>
            {errorNodes}
          </div>
        );
      case "Slider": {
        const value = fieldValue(node);
        return (
          <div {...common} className="flex min-w-0 flex-col gap-1">
            <label htmlFor={fieldId} className="flex justify-between gap-2 t-2xs text-fg3">
              <span className="min-w-0 truncate">{label}</span>
              <span>{display(value)}</span>
            </label>
            <input
              id={fieldId}
              type="range"
              disabled={locked}
              min={resolveBoundNumber(node.props.min, model) ?? 0}
              max={resolveBoundNumber(node.props.max, model) ?? 100}
              step={resolveBoundNumber(node.props.step, model) ?? 1}
              value={Number(value) || 0}
              onChange={(event) => change(node, Number(event.target.value))}
              className="w-full accent-current"
            />
            {errorNodes}
          </div>
        );
      }
      case "DateTimeInput": {
        const time = node.props.enableTime === true;
        const date = node.props.enableDate !== false;
        return (
          <div {...common} className="flex min-w-0 flex-col gap-1">
            <label htmlFor={fieldId} className="t-2xs text-fg3">
              {label}
            </label>
            <Input
              id={fieldId}
              type={time ? (date ? "datetime-local" : "time") : "date"}
              disabled={locked}
              value={display(fieldValue(node))}
              onChange={(event) => change(node, event.target.value)}
            />
            {errorNodes}
          </div>
        );
      }
      case "ChoicePicker": {
        const value = fieldValue(node);
        const multiple = node.props.variant === "multipleSelection" || Array.isArray(value);
        const picked = [value].flat().map(display);
        return (
          <fieldset {...common} disabled={locked} className="flex min-w-0 flex-col gap-1.5">
            <legend className="t-2xs text-fg3">{label}</legend>
            {optionsOf(node).map((option) => (
              <label
                key={option.value}
                className="flex min-w-0 items-start gap-2 rounded-lg border px-2.5 py-2 t-ui pointer-coarse:min-h-11 max-[599.98px]:min-h-11"
              >
                <input
                  type={multiple ? "checkbox" : "radio"}
                  name={fieldId}
                  value={option.value}
                  checked={picked.includes(option.value)}
                  onChange={(event) => {
                    if (!multiple) return change(node, option.value);
                    const rest = picked.filter((entry) => entry && entry !== option.value);
                    change(node, event.target.checked ? [...rest, option.value] : rest);
                  }}
                  className="mt-0.5 shrink-0"
                />
                <span className="min-w-0 flex-1">
                  <span className="flex flex-wrap items-center gap-1.5">
                    <span className="min-w-0 break-words">{option.label}</span>
                    {option.recommended && (
                      <em className="nara-rcm">{locale === "en" ? "Recommended" : "추천"}</em>
                    )}
                  </span>
                  {option.description && (
                    <small className="mt-0.5 block truncate text-[length:var(--t-2xs)] text-fg3">
                      {option.description}
                    </small>
                  )}
                </span>
              </label>
            ))}
            {errorNodes}
          </fieldset>
        );
      }
      case "Button": {
        const failures = checkFailures(checksPropOf(node), model);
        const enabled =
          node.props.enabled === undefined || resolveBoundBoolean(node.props.enabled, model);
        return (
          <div {...common} className="flex min-w-0 flex-col items-start gap-1">
            {failures.map((message) => (
              <p key={message} className="t-3xs text-fg3">
                {message}
              </p>
            ))}
            <Button
              type="button"
              variant="action"
              size="sm"
              disabled={
                locked || !enabled || failures.length > 0 || hasInputErrors || !node.props.action
              }
              onClick={() => reply(node)}
              className="h-auto max-w-full whitespace-normal"
            >
              {buttonLabelOf(node, byId, model)}
            </Button>
          </div>
        );
      }
      default:
        return null;
    }
  };

  const visible = (nodes: readonly A2UiComponentNode[]) =>
    nodes.map((node) => render(node, new Set()));

  return (
    <div
      data-slot="a2ui-composable"
      data-a2ui={root?.component}
      className="flex min-w-0 flex-col gap-2.5"
    >
      {fold ? (
        <>
          {visible(page.slice(0, fold.head))}
          <details data-slot="a2ui-fold" className="min-w-0">
            <summary className="cursor-pointer t-2xs text-fg3">
              {foldedSummary(page.slice(fold.head, fold.end), byId, locale)}
            </summary>
            <div className="mt-2 flex min-w-0 flex-col gap-2.5">
              {visible(page.slice(fold.head, fold.end))}
            </div>
          </details>
          {visible(page.slice(fold.end))}
        </>
      ) : (
        visible(page)
      )}
      {pages.length > 1 && (
        <nav className="flex items-center justify-between gap-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={current === 0}
            onClick={() => setPageIndex(current - 1)}
          >
            {locale === "en" ? "Back" : "이전"}
          </Button>
          <span data-slot="a2ui-page" className="t-2xs text-fg3">
            {current + 1}/{pages.length}
          </span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={last}
            onClick={() => setPageIndex(current + 1)}
          >
            {locale === "en" ? "Next" : "다음"}
          </Button>
        </nav>
      )}
      {submitted && (
        <p role="status" className="t-2xs text-fg3">
          {locale === "en" ? "Sent." : "보냈어요."}
        </p>
      )}
      {submitError && (
        <p role="alert" className="t-2xs text-status-failed">
          {locale === "en"
            ? "Failed to send. Please try again."
            : "전송하지 못했습니다. 다시 시도해 주세요."}
        </p>
      )}
    </div>
  );
}
