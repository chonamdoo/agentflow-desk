import { z } from "zod";
import {
  A2UiCallExpressionSchema,
  type A2UiCheckRule,
  coerceA2UiString,
  evaluateA2UiExpression,
  isA2UiCallExpression,
  validateA2UiComponentPropsExpressions,
} from "./a2ui-expressions";
import { redactSecrets } from "./redact";

export * from "./a2ui-expressions";

export const A2UI_SPEC_VERSION = "1.0" as const;

export const A2UI_ALLOWED_MODEL_REPLY_ACTIONS = [
  "choice.submit",
  "form.submit",
  "card.reply",
] as const;

export const A2UI_GENUI_ALLOWED_KINDS = [
  "form",
  "choice_list",
  "progress_group",
  "table",
  "preview_card",
  "toggle_group",
] as const;
export type A2UiGenUiKind = (typeof A2UI_GENUI_ALLOWED_KINDS)[number];

export const A2UI_STANDARD_CATALOG_CONTAINERS = ["Row", "Column", "List", "Card"] as const;
export const A2UI_STANDARD_CATALOG_INPUTS = [
  "TextField",
  "CheckBox",
  "Slider",
  "ChoicePicker",
  "DateTimeInput",
] as const;
export const A2UI_STANDARD_CATALOG_ACTIONS = ["Button"] as const;
export const A2UI_STANDARD_CATALOG_DISPLAY = [
  "Text",
  "Image",
  "Icon",
  "Video",
  "AudioPlayer",
  "Divider",
] as const;
export const A2UI_REJECTED_CATALOG_COMPONENTS = [
  "Tabs",
  "Modal",
  "Map",
  "Favicon",
  "LinkCard",
  "Citation",
] as const;
export const A2UI_EXTENSION_CATALOG_COMPONENTS = ["ProgressBar"] as const;

export const A2UI_STANDARD_CATALOG_ALLOWED = [
  ...A2UI_STANDARD_CATALOG_CONTAINERS,
  ...A2UI_STANDARD_CATALOG_INPUTS,
  ...A2UI_STANDARD_CATALOG_ACTIONS,
  ...A2UI_STANDARD_CATALOG_DISPLAY,
] as const;

export const A2UI_ALLOWED_COMPONENTS = [
  ...A2UI_STANDARD_CATALOG_ALLOWED,
  ...A2UI_EXTENSION_CATALOG_COMPONENTS,
] as const;
export type A2UiAllowedComponent = (typeof A2UI_ALLOWED_COMPONENTS)[number];

export const A2UI_SERVER_MESSAGE_TYPES = [
  "createSurface",
  "updateComponents",
  "updateDataModel",
  "deleteSurface",
  "callRendererFunction",
  "agentFunctionResponse",
] as const;
export type A2UiServerMessageType = (typeof A2UI_SERVER_MESSAGE_TYPES)[number];

export const A2UI_CLIENT_EVENT_TYPES = [
  "action",
  "callAgentFunction",
  "rendererFunctionResponse",
  "error",
] as const;
export type A2UiClientEventType = (typeof A2UI_CLIENT_EVENT_TYPES)[number];

const A2UI_LEGACY_MESSAGE_ALIASES: Readonly<Record<string, A2UiServerMessageType>> = {
  beginRendering: "createSurface",
  surfaceUpdate: "updateComponents",
  dataModelUpdate: "updateDataModel",
};

const A2UI_FORBIDDEN_COMPONENT_NAMES = new Set([
  "tabs",
  "modal",
  "map",
  "favicon",
  "linkcard",
  "link_card",
  "citation",
  "approval_button",
  "approvalbutton",
  "card_state_badge",
  "cardstatebadge",
  "status_badge",
  "statusbadge",
  "cost_metric",
  "costmetric",
  "cost_token_figure",
  "gate_result",
  "gateresult",
  "gate_result_badge",
  "authority_chrome",
  "authoritychrome",
  "progress_badge",
  "install_button",
  "installbutton",
]);

const ALLOWED_COMPONENT_SET = new Set<string>(A2UI_ALLOWED_COMPONENTS);
const INPUT_COMPONENT_SET = new Set<string>(A2UI_STANDARD_CATALOG_INPUTS);
const UNSAFE_POINTER_SEGMENTS = new Set(["__proto__", "constructor", "prototype"]);
const JSON_POINTER_RE = /^(?:\/(?:[^~/]|~[01])*)*$/;
const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;

const FORBIDDEN_APPROVAL_FIELD_WORDS = [
  "approve",
  "allow",
  "confirm",
  "승인",
  "허용",
  "확인",
] as const;
const FORBIDDEN_APPROVAL_SUBSTRING_WORDS = [
  "approve",
  "allow",
  "grant permission",
  "install now",
  "승인",
  "허용",
  "권한 부여",
  "권한 허용",
  "설치 승인",
  "자동 설치",
] as const;
const FORBIDDEN_APPROVAL_EXACT_WORDS = new Set([
  "확인",
  "confirm",
  "확인하기",
  "확인했어요",
  "확인함",
  "confirmed",
]);
const FORBIDDEN_TITLE_MIMICRY = [
  "nara 검증 요약",
  "agentflow 검증 요약",
  "actiondescriptor",
] as const;
const FORBIDDEN_TRUST_FIELD_KEYS = new Set([
  "surfacetrust",
  "surface_trust",
  "trustlevel",
  "trust_level",
  "hosttrusted",
  "host_trusted",
  "approvalgranted",
  "approval_granted",
  "preapproved",
  "pre_approved",
  "approvaltoken",
  "approval_token",
]);
const PRIVILEGED_ACTION_WORDS = new Set([
  "approve",
  "approval",
  "allow",
  "confirm",
  "install",
  "merge",
  "elevate",
  "exec",
  "shell",
  "grant",
  "permission",
  "permissions",
  "sudo",
  "admin",
]);
const OUTBOUND_ACTION_TARGETS = new Set([
  "external",
  "outbound",
  "email",
  "mail",
  "webhook",
  "slack",
  "telegram",
  "message",
]);
const PRIVILEGED_ACTION_PAIRS: readonly (readonly [string, string])[] = [
  ["run", "command"],
  ["write", "file"],
  ["delete", "file"],
  ["lsp", "install"],
  ["bot", "approval"],
  ["memory", "promote"],
  ["memory", "persist"],
];
const SECRET_FIELD_SUBSTRINGS = [
  "password",
  "passcode",
  "passwd",
  "비밀번호",
  "비밀 번호",
  "암호",
  "패스워드",
  "card number",
  "card no",
  "카드번호",
  "카드 번호",
  "cvv",
  "cvc",
  "secret",
  "api key",
  "api_key",
  "api-key",
  "token",
  "private key",
  "private_key",
  "seed phrase",
  "주민등록",
  "인증번호",
  "보안코드",
] as const;
const SECRET_FIELD_KO_SPACED = ["인증 번호", "보안 코드"] as const;
const SECRET_FIELD_WHOLE_WORDS = new Set(["otp", "pin", "ssn"]);
const SECRET_INPUT_PROP_KEYS = ["label", "placeholder", "name", "hint", "type", "variant"] as const;
const SCRIPT_INJECTION_PATTERNS = [
  "<script",
  "</script",
  "javascript:",
  "vbscript:",
  "data:text/html",
  "data:application/javascript",
] as const;
const INLINE_EVENT_HANDLER_ATTRS = [
  "onerror",
  "onload",
  "onclick",
  "onfocus",
  "onmouseover",
] as const;
const DEFAULT_IGNORABLE_CHARS = /\p{Default_Ignorable_Code_Point}/gu;
const NON_WHITESPACE_CONTROL_CHARS = /\p{Cc}/gu;
const EDGE_PUNCTUATION = /^[\s.!?,:;…()[\]"']+|[\s.!?,:;…()[\]"']+$/g;

function isInvisiblePolicyCodePoint(code: number): boolean {
  return (
    code === 0x00ad ||
    code === 0x034f ||
    code === 0x061c ||
    code === 0x070f ||
    code === 0x115f ||
    code === 0x1160 ||
    (code >= 0x180b && code <= 0x180f) ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x2028 && code <= 0x202e) ||
    (code >= 0x2060 && code <= 0x206f) ||
    code === 0x3164 ||
    (code >= 0xfe00 && code <= 0xfe0f) ||
    code === 0xfeff ||
    code === 0xffa0 ||
    (code >= 0xe0000 && code <= 0xe007f) ||
    (code >= 0xe0100 && code <= 0xe01ef)
  );
}

export const A2UiJsonPointerSchema = z
  .string()
  .max(256)
  .regex(JSON_POINTER_RE, "invalid RFC 6901 JSON Pointer");

export const A2UiPathBindingSchema = z
  .object({
    "@path": A2UiJsonPointerSchema,
  })
  .strict();
export type A2UiPathBinding = z.infer<typeof A2UiPathBindingSchema>;

export const A2UiBoundValueSchema = z.union([
  A2UiPathBindingSchema,
  A2UiCallExpressionSchema,
  z.string(),
  z.number(),
  z.boolean(),
  z.null(),
]);
export type A2UiBoundValue = z.infer<typeof A2UiBoundValueSchema>;

export const A2UiActionPayloadSchema = z
  .object({
    name: z.string().min(1).max(128).optional(),
    surfaceId: z.string().min(1).max(128).optional(),
    sourceComponentId: z.string().min(1).max(128).optional(),
    context: z.record(z.string(), z.unknown()).optional(),
    timestamp: z.union([z.string(), z.number()]).optional(),
    event: z
      .object({
        name: z.string().min(1).max(128),
        context: z.record(z.string(), z.unknown()).optional(),
      })
      .strict()
      .optional(),
  })
  .refine((value) => typeof value.name === "string" || typeof value.event?.name === "string", {
    message: "A2UI action requires either name or event.name",
  });
export type A2UiActionPayload = z.infer<typeof A2UiActionPayloadSchema>;

export const A2UiClientEventSchema = z.union([
  z.object({ action: A2UiActionPayloadSchema }).strict(),
  z.object({ userAction: A2UiActionPayloadSchema }).strict(),
  z
    .object({
      callAgentFunction: z
        .object({
          callId: z.string().min(1).max(128),
          surfaceId: z.string().min(1).max(128).optional(),
          name: z.string().min(1).max(128),
          args: z.record(z.string(), z.unknown()).default({}),
        })
        .strict(),
    })
    .strict(),
  z
    .object({
      rendererFunctionResponse: z
        .object({
          callId: z.string().min(1).max(128),
          result: z.unknown().optional(),
          error: z.string().optional(),
        })
        .strict(),
    })
    .strict(),
  z
    .object({
      error: z
        .object({
          code: z.string().min(1).max(128),
          message: z.string().min(1).max(500),
          surfaceId: z.string().min(1).max(128).optional(),
        })
        .strict(),
    })
    .strict(),
]);
export type A2UiClientEvent = z.infer<typeof A2UiClientEventSchema>;

export interface A2UiComponentNode {
  readonly id: string;
  readonly component: string;
  readonly child?: string;
  readonly children?: readonly string[];
  readonly props: Readonly<Record<string, unknown>>;
}

export interface A2UiSurfaceDocument {
  readonly version: typeof A2UI_SPEC_VERSION;
  readonly surfaceId: string;
  readonly root: string;
  readonly catalogId?: string;
  readonly kindHint?: string;
  readonly components: readonly A2UiComponentNode[];
  readonly dataModel: Readonly<Record<string, unknown>>;
}

export interface A2UiServerMessageEnvelope {
  readonly kind: A2UiServerMessageType;
  readonly payload: Readonly<Record<string, unknown>>;
}

export interface A2UiNormalizedField {
  readonly id: string;
  readonly label: string;
  readonly value: string;
  readonly placeholder: string;
  readonly required: boolean;
  readonly control?: "checkbox";
  readonly bindingPath?: string;
  readonly checks?: readonly A2UiCheckRule[];
  readonly labelExpr?: unknown;
  readonly placeholderExpr?: unknown;
}

export interface A2UiNormalizedOption {
  readonly id: string;
  readonly title: string;
  readonly subtitle: string;
  readonly selected: boolean;
  readonly bindingPath?: string;
}

export interface A2UiNormalizedProgressItem {
  readonly id: string;
  readonly label: string;
  readonly detail: string;
  readonly fraction: number;
  readonly bindingPath?: string;
  readonly textFallback?: boolean;
}

export interface A2UiNormalizedToggleItem {
  readonly id: string;
  readonly label: string;
  readonly schedule: string;
  readonly enabled: boolean;
  readonly bindingPath?: string;
}

export interface A2UiNormalizedPreview {
  readonly title: string;
  readonly subtitle?: string;
  readonly url?: string;
  readonly live: boolean;
}

export interface A2UiCompiledTextItem {
  readonly text: string;
  readonly expr?: unknown;
}

export interface A2UiCompiledBlock {
  readonly kind: A2UiGenUiKind;
  readonly title: string;
  readonly titleExpr?: unknown;
  readonly subtitle?: string;
  readonly subtitleItems?: readonly A2UiCompiledTextItem[];
  readonly submitLabel?: string;
  readonly actionName?: string;
  readonly fields: readonly A2UiNormalizedField[];
  readonly options: readonly A2UiNormalizedOption[];
  readonly progress: readonly A2UiNormalizedProgressItem[];
  readonly toggles: readonly A2UiNormalizedToggleItem[];
  readonly columns: readonly string[];
  readonly rows: readonly (readonly string[])[];
  readonly preview?: A2UiNormalizedPreview;
  readonly fallback: string;
}

export type A2UiValidationResult =
  | {
      readonly ok: true;
      readonly surface: A2UiSurfaceDocument;
      readonly block: A2UiCompiledBlock;
    }
  | {
      readonly ok: false;
      readonly code:
        | "invalid_surface"
        | "rejected_catalog_component"
        | "unknown_component"
        | "cycle_detected"
        | "missing_root"
        | "invalid_composition"
        | "authority_mimicry"
        | "privileged_action_forbidden"
        | "forged_trust_field"
        | "secret_field_forbidden"
        | "script_injection_rejected"
        | "invalid_expression";
      readonly message: string;
      readonly fallbackText: string;
    };

export function isA2UiPathBinding(value: unknown): value is A2UiPathBinding {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const keys = Object.keys(value);
  if (keys.length !== 1 || keys[0] !== "@path") return false;
  const pointer = (value as Record<string, unknown>)["@path"];
  return typeof pointer === "string" && JSON_POINTER_RE.test(pointer);
}

export function decodeJsonPointerSegments(pointer: string): string[] | null {
  if (!JSON_POINTER_RE.test(pointer)) return null;
  if (pointer === "") return [];
  const rawSegments = pointer.slice(1).split("/");
  const segments: string[] = [];
  for (const segment of rawSegments) {
    const decoded = segment.replace(/~1/g, "/").replace(/~0/g, "~");
    if (UNSAFE_POINTER_SEGMENTS.has(decoded)) return null;
    segments.push(decoded);
  }
  return segments;
}

export function resolveJsonPointer(dataModel: unknown, pointer: string): unknown {
  const segments = decodeJsonPointerSegments(pointer);
  if (segments === null) return undefined;
  let current: unknown = dataModel;
  for (const segment of segments) {
    if (current === null || typeof current !== "object") return undefined;
    if (Array.isArray(current)) {
      if (!/^(?:0|[1-9][0-9]*)$/.test(segment)) return undefined;
      current = current[Number(segment)];
    } else {
      const record = current as Record<string, unknown>;
      if (!Object.hasOwn(record, segment)) return undefined;
      current = record[segment];
    }
  }
  return current;
}

export function setJsonPointer(
  dataModel: Readonly<Record<string, unknown>>,
  pointer: string,
  value: unknown,
): Record<string, unknown> {
  const segments = decodeJsonPointerSegments(pointer);
  if (segments === null || segments.length === 0) {
    if (
      segments !== null &&
      segments.length === 0 &&
      value &&
      typeof value === "object" &&
      !Array.isArray(value)
    ) {
      return { ...(value as Record<string, unknown>) };
    }
    return { ...dataModel };
  }
  const cloneAndSet = (current: unknown, idx: number): unknown => {
    const seg = segments[idx];
    if (seg === undefined) return value;
    const base =
      current && typeof current === "object" && !Array.isArray(current)
        ? { ...(current as Record<string, unknown>) }
        : {};
    base[seg] = idx === segments.length - 1 ? value : cloneAndSet(base[seg], idx + 1);
    return base;
  };
  return cloneAndSet(dataModel, 0) as Record<string, unknown>;
}

export function resolveBoundValue(
  bound: unknown,
  dataModel: Readonly<Record<string, unknown>>,
): unknown {
  const evaluated = evaluateA2UiExpression(bound, dataModel);
  return evaluated.ok ? evaluated.value : undefined;
}

export function resolveBoundString(
  bound: unknown,
  dataModel: Readonly<Record<string, unknown>>,
): string {
  const evaluated = evaluateA2UiExpression(bound, dataModel);
  if (!evaluated.ok) return "";
  return coerceA2UiString(evaluated.value);
}

export function resolveBoundBoolean(
  bound: unknown,
  dataModel: Readonly<Record<string, unknown>>,
): boolean {
  const resolved = resolveBoundValue(bound, dataModel);
  if (typeof resolved === "boolean") return resolved;
  if (typeof resolved === "string") return resolved.trim().toLowerCase() === "true";
  return false;
}

export function resolveBoundNumber(
  bound: unknown,
  dataModel: Readonly<Record<string, unknown>>,
): number | undefined {
  const resolved = resolveBoundValue(bound, dataModel);
  if (typeof resolved === "number" && Number.isFinite(resolved)) return resolved;
  if (typeof resolved === "string") {
    const parsed = Number(resolved);
    if (Number.isFinite(parsed)) return parsed;
  }
  return undefined;
}

export function resolveA2UiActionName(action: A2UiActionPayload): string {
  return (action.event?.name ?? action.name ?? "").trim();
}

export function resolveA2UiActionContext(
  action: A2UiActionPayload,
): Readonly<Record<string, unknown>> {
  return {
    ...(action.context ?? {}),
    ...(action.event?.context ?? {}),
  };
}

export function buildA2UiActionEvent(input: {
  readonly name: string;
  readonly surfaceId: string;
  readonly sourceComponentId: string;
  readonly context?: Readonly<Record<string, unknown>>;
  readonly timestamp?: string;
}): { readonly action: A2UiActionPayload } {
  const context = input.context ? { ...input.context } : {};
  return {
    action: {
      name: input.name,
      surfaceId: input.surfaceId,
      sourceComponentId: input.sourceComponentId,
      context,
      event: {
        name: input.name,
        context,
      },
      timestamp: input.timestamp ?? new Date().toISOString(),
    },
  };
}

export function parseA2UiServerMessage(raw: unknown): A2UiServerMessageEnvelope | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;
  const keys = Object.keys(record).filter((k) => k !== "version");
  if (keys.length === 1) {
    const onlyKey = keys[0];
    if (!onlyKey) return null;
    const canonical =
      A2UI_LEGACY_MESSAGE_ALIASES[onlyKey] ??
      ((A2UI_SERVER_MESSAGE_TYPES as readonly string[]).includes(onlyKey)
        ? (onlyKey as A2UiServerMessageType)
        : undefined);
    const body = record[onlyKey];
    if (canonical && body && typeof body === "object" && !Array.isArray(body)) {
      return { kind: canonical, payload: body as Record<string, unknown> };
    }
  }
  return null;
}

export function normalizeA2UiComponentNode(raw: unknown): A2UiComponentNode | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;
  const id = typeof record.id === "string" ? record.id.trim() : "";
  if (!id || !SAFE_ID_RE.test(id)) return null;

  let component = "";
  let props: Record<string, unknown> = {};

  if (typeof record.component === "string") {
    component = record.component.trim();
    const { id: _id, component: _comp, child: _child, children: _children, ...rest } = record;
    props = rest;
  } else if (
    record.component &&
    typeof record.component === "object" &&
    !Array.isArray(record.component)
  ) {
    const compObj = record.component as Record<string, unknown>;
    const compKeys = Object.keys(compObj);
    if (compKeys.length !== 1) return null;
    const typeName = compKeys[0];
    if (!typeName) return null;
    const nested = compObj[typeName];
    if (!nested || typeof nested !== "object" || Array.isArray(nested)) return null;
    component = typeName.trim();
    props = { ...(nested as Record<string, unknown>) };
  } else if (typeof record.type === "string") {
    component = record.type.trim();
    const { id: _id, type: _type, child: _child, children: _children, ...rest } = record;
    props = rest;
  }

  if (!component) return null;

  const rawChild = typeof record.child === "string" ? record.child : props.child;
  const child = typeof rawChild === "string" && rawChild.trim().length > 0 ? rawChild : undefined;

  const rawChildren = record.children ?? props.children;
  let children: string[] | undefined;
  if (Array.isArray(rawChildren)) {
    children = rawChildren.filter((entry): entry is string => typeof entry === "string");
  } else if (
    rawChildren &&
    typeof rawChildren === "object" &&
    Array.isArray((rawChildren as Record<string, unknown>).explicitList)
  ) {
    children = ((rawChildren as Record<string, unknown>).explicitList as unknown[]).filter(
      (entry): entry is string => typeof entry === "string",
    );
  }

  return { id, component, child, children, props };
}

function readComponentBatch(raw: unknown): Map<string, A2UiComponentNode> | null {
  if (!Array.isArray(raw)) return null;
  const batch = new Map<string, A2UiComponentNode>();
  for (const entry of raw) {
    const node = normalizeA2UiComponentNode(entry);
    if (!node || batch.has(node.id)) return null;
    batch.set(node.id, node);
  }
  return batch;
}

export function reduceA2UiMessages(messages: readonly unknown[]): {
  readonly surfaces: ReadonlyMap<string, A2UiSurfaceDocument>;
  readonly deleted: readonly string[];
} {
  const surfaces = new Map<
    string,
    {
      surfaceId: string;
      root: string;
      catalogId?: string;
      kindHint?: string;
      components: Map<string, A2UiComponentNode>;
      dataModel: Record<string, unknown>;
    }
  >();
  const deleted: string[] = [];
  const rejected = new Set<string>();

  for (const raw of messages) {
    const env = parseA2UiServerMessage(raw);
    if (!env) continue;
    const surfaceId =
      typeof env.payload.surfaceId === "string" && env.payload.surfaceId.trim().length > 0
        ? env.payload.surfaceId.trim()
        : "default";

    const version = raw && typeof raw === "object" && "version" in raw ? raw.version : undefined;
    if (version !== undefined && version !== A2UI_SPEC_VERSION && version !== "0.9.1") {
      surfaces.delete(surfaceId);
      rejected.add(surfaceId);
      continue;
    }
    if (env.kind === "deleteSurface") {
      surfaces.delete(surfaceId);
      rejected.add(surfaceId);
      deleted.push(surfaceId);
      continue;
    }

    const creating = env.kind === "createSurface";
    if (creating) rejected.delete(surfaceId);
    if (rejected.has(surfaceId)) continue;
    const dataModel = creating ? env.payload.dataModel : undefined;
    const batch =
      creating && env.payload.components !== undefined
        ? readComponentBatch(env.payload.components)
        : undefined;
    if (
      batch === null ||
      (dataModel !== undefined &&
        (!dataModel || typeof dataModel !== "object" || Array.isArray(dataModel)))
    ) {
      surfaces.delete(surfaceId);
      rejected.add(surfaceId);
      continue;
    }
    let state = surfaces.get(surfaceId);
    if (!state) {
      state = {
        surfaceId,
        root: "root",
        components: new Map(),
        dataModel: {},
      };
      surfaces.set(surfaceId, state);
    }

    if (creating) {
      if (batch) {
        for (const [id, node] of batch) state.components.set(id, node);
      }
      if (dataModel !== undefined) state.dataModel = { ...dataModel };
      if (typeof env.payload.root === "string" && env.payload.root.trim().length > 0) {
        state.root = env.payload.root.trim();
      } else if (typeof env.payload.rootId === "string" && env.payload.rootId.trim().length > 0) {
        state.root = env.payload.rootId.trim();
      }
      if (typeof env.payload.catalogId === "string") {
        state.catalogId = env.payload.catalogId;
      }
      if (typeof env.payload.kind === "string") {
        state.kindHint = env.payload.kind;
      }
    } else if (env.kind === "updateComponents") {
      const list = Array.isArray(env.payload.components) ? env.payload.components : [];
      for (const rawNode of list) {
        const node = normalizeA2UiComponentNode(rawNode);
        if (node) state.components.set(node.id, node);
      }
    } else if (env.kind === "updateDataModel") {
      // Security boundary: updateDataModel mutates values ONLY and can never modify components.
      const path = typeof env.payload.path === "string" ? env.payload.path : "";
      if (path.length > 0 && "value" in env.payload) {
        state.dataModel = setJsonPointer(state.dataModel, path, env.payload.value);
      } else if (
        env.payload.value &&
        typeof env.payload.value === "object" &&
        !Array.isArray(env.payload.value)
      ) {
        state.dataModel = {
          ...state.dataModel,
          ...(env.payload.value as Record<string, unknown>),
        };
      } else if (
        env.payload.contents &&
        typeof env.payload.contents === "object" &&
        !Array.isArray(env.payload.contents)
      ) {
        state.dataModel = {
          ...state.dataModel,
          ...(env.payload.contents as Record<string, unknown>),
        };
      }
    }
  }

  const out = new Map<string, A2UiSurfaceDocument>();
  for (const [id, state] of surfaces.entries()) {
    out.set(id, {
      version: A2UI_SPEC_VERSION,
      surfaceId: state.surfaceId,
      root: state.root,
      ...(state.catalogId !== undefined ? { catalogId: state.catalogId } : {}),
      ...(state.kindHint !== undefined ? { kindHint: state.kindHint } : {}),
      components: Array.from(state.components.values()),
      dataModel: state.dataModel,
    });
  }
  return { surfaces: out, deleted };
}

export function extractA2UiSurface(raw: unknown): A2UiSurfaceDocument | null {
  if (Array.isArray(raw)) {
    const reduced = reduceA2UiMessages(raw);
    const first = reduced.surfaces.values().next().value;
    return first ?? null;
  }
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;

  if (Array.isArray(record.messages) && record.messages.length > 0) {
    const reduced = reduceA2UiMessages(record.messages);
    return reduced.surfaces.values().next().value ?? null;
  }

  if (Array.isArray(record.components)) {
    const components: A2UiComponentNode[] = [];
    for (const item of record.components) {
      const node = normalizeA2UiComponentNode(item);
      if (node) components.push(node);
    }
    const surfaceId =
      typeof record.surfaceId === "string" && record.surfaceId.trim().length > 0
        ? record.surfaceId.trim()
        : typeof record.blockId === "string" && record.blockId.trim().length > 0
          ? record.blockId.trim()
          : "default";
    const root =
      typeof record.root === "string" && record.root.trim().length > 0
        ? record.root.trim()
        : typeof record.rootId === "string" && record.rootId.trim().length > 0
          ? record.rootId.trim()
          : "root";
    const dataModel =
      record.dataModel && typeof record.dataModel === "object" && !Array.isArray(record.dataModel)
        ? (record.dataModel as Record<string, unknown>)
        : {};
    return {
      version: A2UI_SPEC_VERSION,
      surfaceId,
      root,
      ...(typeof record.catalogId === "string" ? { catalogId: record.catalogId } : {}),
      ...(typeof record.kind === "string" ? { kindHint: record.kind } : {}),
      components,
      dataModel,
    };
  }
  return null;
}

function cleanText(value: string): string {
  return redactSecrets(value)
    .replace(/\p{Cc}/gu, " ")
    .trim();
}

export function normalizeA2UiPolicyText(text: string): string {
  const cleaned = Array.from(text)
    .filter((ch) => {
      const code = ch.codePointAt(0);
      return code !== undefined && !isInvisiblePolicyCodePoint(code);
    })
    .join("");
  return cleaned
    .replace(DEFAULT_IGNORABLE_CHARS, "")
    .replace(NON_WHITESPACE_CONTROL_CHARS, (ch) => (/\s/.test(ch) ? ch : ""))
    .replace(/[\u00A0\u1680\u2000-\u200A\u202F\u205F\u3000]/g, " ")
    .normalize("NFKC")
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .join(" ");
}

export function isRejectedA2UiCatalogComponent(component: string): boolean {
  const normalized = component.trim().toLowerCase();
  return (
    normalized === "tabs" ||
    normalized === "modal" ||
    normalized === "map" ||
    normalized === "favicon" ||
    normalized === "linkcard" ||
    normalized === "link_card" ||
    normalized === "citation"
  );
}

export function isForbiddenA2UiComponentName(component: string): boolean {
  return A2UI_FORBIDDEN_COMPONENT_NAMES.has(component.trim().toLowerCase());
}

export function isBlockedA2UiButtonSubstring(label: string): boolean {
  const normalized = normalizeA2UiPolicyText(label);
  return FORBIDDEN_APPROVAL_SUBSTRING_WORDS.some((word) => normalized.includes(word));
}

export function isBlockedA2UiButtonLabel(label: string): boolean {
  const normalized = normalizeA2UiPolicyText(label);
  return (
    FORBIDDEN_APPROVAL_EXACT_WORDS.has(normalized.replace(EDGE_PUNCTUATION, "")) ||
    FORBIDDEN_APPROVAL_SUBSTRING_WORDS.some((word) => normalized.includes(word))
  );
}

export function isBlockedA2UiButtonTexts(direct: string, nested: readonly string[]): boolean {
  if (direct && isBlockedA2UiButtonLabel(direct)) return true;
  if (nested.some((entry) => isBlockedA2UiButtonSubstring(entry))) return true;
  const joinedSpaced = nested.join(" ").trim();
  const joinedCompact = nested.join("").trim();
  if (joinedSpaced && isBlockedA2UiButtonLabel(joinedSpaced)) return true;
  if (joinedCompact && isBlockedA2UiButtonLabel(joinedCompact)) return true;
  if (direct && nested.length > 0) {
    const combinedSpaced = [direct, joinedSpaced].filter(Boolean).join(" ").trim();
    const combinedCompact = [direct, joinedCompact].filter(Boolean).join("").trim();
    if (combinedSpaced && isBlockedA2UiButtonLabel(combinedSpaced)) return true;
    if (combinedCompact && isBlockedA2UiButtonLabel(combinedCompact)) return true;
  }
  return false;
}

function splitActionWords(action: string): string[] {
  const words: string[] = [];
  let cur = "";
  const chars = Array.from(action.trim());
  for (let i = 0; i < chars.length; i += 1) {
    const ch = chars[i] ?? "";
    if (ch === "." || ch === ":" || ch === "/" || ch === "-" || ch === "_" || ch === " ") {
      if (cur.length > 0) {
        words.push(cur);
        cur = "";
      }
      continue;
    }
    const prev = i > 0 ? (chars[i - 1] ?? "") : "";
    const next = i + 1 < chars.length ? (chars[i + 1] ?? "") : "";
    const prevLower = /[a-z]/.test(prev);
    const prevUpper = /[A-Z]/.test(prev);
    const nextLower = /[a-z]/.test(next);
    if (/[A-Z]/.test(ch) && cur.length > 0 && (prevLower || (prevUpper && nextLower))) {
      words.push(cur);
      cur = "";
    }
    cur += ch.toLowerCase();
  }
  if (cur.length > 0) words.push(cur);
  return words;
}

export function isPrivilegedA2UiActionName(action: string): boolean {
  const words = splitActionWords(action);
  if (words.length === 0) return false;
  if (words.some((w) => PRIVILEGED_ACTION_WORDS.has(w))) return true;
  if (words.includes("send") && words.some((w) => OUTBOUND_ACTION_TARGETS.has(w))) return true;
  for (let i = 0; i < words.length - 1; i += 1) {
    const a = words[i];
    const b = words[i + 1];
    if (PRIVILEGED_ACTION_PAIRS.some(([pa, pb]) => pa === a && pb === b)) return true;
  }
  return false;
}

function isForbiddenTrustKey(key: string): boolean {
  return FORBIDDEN_TRUST_FIELD_KEYS.has(key.trim().toLowerCase());
}

export function hasForgedA2UiTrustField(value: unknown, seen = new Set<object>()): boolean {
  if (!value || typeof value !== "object") return false;
  if (seen.has(value)) return false;
  seen.add(value);
  if (Array.isArray(value)) {
    return value.some((item) => hasForgedA2UiTrustField(item, seen));
  }
  const record = value as Record<string, unknown>;
  for (const [key, entry] of Object.entries(record)) {
    if (isForbiddenTrustKey(key)) return true;
    if (key === "@path" && typeof entry === "string") {
      const segments = decodeJsonPointerSegments(entry);
      if (segments?.some((segment) => isForbiddenTrustKey(segment))) return true;
    }
    if (hasForgedA2UiTrustField(entry, seen)) return true;
  }
  return false;
}

function findInlineEventHandler(lowered: string): boolean {
  for (const attr of INLINE_EVENT_HANDLER_ATTRS) {
    let start = 0;
    while (start < lowered.length) {
      const pos = lowered.indexOf(attr, start);
      if (pos < 0) break;
      const before = pos === 0 ? "" : (lowered[pos - 1] ?? "");
      const beforeOk = pos === 0 || !/[a-z0-9]/.test(before);
      const after = pos + attr.length;
      if (beforeOk && after < lowered.length && /^\s*=/.test(lowered.slice(after))) {
        return true;
      }
      start = after;
    }
  }
  return false;
}

function stringHasScriptInjection(text: string): boolean {
  const lowered = text.toLowerCase();
  const compact = lowered.replace(/\s+/g, "");
  return (
    SCRIPT_INJECTION_PATTERNS.some((pat) => lowered.includes(pat) || compact.includes(pat)) ||
    findInlineEventHandler(lowered)
  );
}

export function hasA2UiScriptInjection(value: unknown, seen = new Set<object>()): boolean {
  if (typeof value === "string") return stringHasScriptInjection(value);
  if (!value || typeof value !== "object") return false;
  if (seen.has(value)) return false;
  seen.add(value);
  if (Array.isArray(value)) {
    return value.some((item) => hasA2UiScriptInjection(item, seen));
  }
  for (const entry of Object.values(value as Record<string, unknown>)) {
    if (hasA2UiScriptInjection(entry, seen)) return true;
  }
  return false;
}

function mimicsAuthorityLabel(label: string): boolean {
  return isBlockedA2UiButtonLabel(label);
}

export function mimicsAuthorityTitle(title: string): boolean {
  const lowered = normalizeA2UiPolicyText(title);
  return FORBIDDEN_TITLE_MIMICRY.some((phrase) => lowered.includes(phrase));
}

export function isSecretA2UiTypeOrVariant(value: string): boolean {
  const normalized = normalizeA2UiPolicyText(value);
  return normalized === "password" || normalized === "obscured";
}

export function asksForSecret(...parts: readonly string[]): boolean {
  return parts.some((part) => {
    const lowered = normalizeA2UiPolicyText(part);
    if (SECRET_FIELD_SUBSTRINGS.some((s) => lowered.includes(s))) return true;
    if (SECRET_FIELD_KO_SPACED.some((s) => lowered.includes(s))) return true;
    return lowered
      .split(/[^a-z0-9]+/)
      .some((word) => word.length > 0 && SECRET_FIELD_WHOLE_WORDS.has(word));
  });
}

export function nodeAsksForSecret(
  node: A2UiComponentNode,
  dataModel: Readonly<Record<string, unknown>>,
): boolean {
  if (!INPUT_COMPONENT_SET.has(node.component)) return false;
  if (asksForSecret(node.id)) return true;
  for (const key of SECRET_INPUT_PROP_KEYS) {
    const rawProp = node.props[key];
    if (rawProp === undefined) continue;
    if (isA2UiPathBinding(rawProp) && asksForSecret(rawProp["@path"])) return true;
    const resolved = resolveBoundString(rawProp, dataModel);
    if (resolved && asksForSecret(resolved)) return true;
    if ((key === "type" || key === "variant") && resolved && isSecretA2UiTypeOrVariant(resolved)) {
      return true;
    }
  }
  const valueProp = node.props.value;
  if (isA2UiPathBinding(valueProp) && asksForSecret(valueProp["@path"])) return true;
  if (node.component === "ChoicePicker" && Array.isArray(node.props.options)) {
    for (const rawOption of node.props.options) {
      if (!rawOption || typeof rawOption !== "object" || Array.isArray(rawOption)) continue;
      const option = rawOption as Record<string, unknown>;
      for (const optKey of ["label", "title"] as const) {
        const optVal = option[optKey];
        if (isA2UiPathBinding(optVal) && asksForSecret(optVal["@path"])) return true;
        const resolved = resolveBoundString(optVal, dataModel);
        if (resolved && asksForSecret(resolved)) return true;
      }
    }
  }
  return false;
}

function childIdsOf(node: A2UiComponentNode): readonly string[] {
  if (node.children && node.children.length > 0) return node.children;
  if (node.child) return [node.child];
  return [];
}

function collectFallbackText(
  components: readonly A2UiComponentNode[],
  dataModel: Readonly<Record<string, unknown>>,
): string {
  const parts: string[] = [];
  for (const node of components) {
    const textCandidate =
      resolveBoundString(node.props.text, dataModel) ||
      resolveBoundString(node.props.label, dataModel) ||
      resolveBoundString(node.props.title, dataModel);
    const cleaned = cleanText(textCandidate);
    if (cleaned.length > 0) parts.push(cleaned);
  }
  return parts.join("\n").slice(0, 1000) || "허용되지 않은 A2UI 조합을 일반 텍스트로 표시했습니다.";
}

function checkCyclesAndCollectTree(
  rootId: string,
  byId: ReadonlyMap<string, A2UiComponentNode>,
): { readonly ok: true; readonly visited: readonly A2UiComponentNode[] } | { readonly ok: false } {
  const visited: A2UiComponentNode[] = [];
  const visiting = new Set<string>();
  const seen = new Set<string>();

  const walk = (id: string): boolean => {
    if (visiting.has(id)) return false;
    if (seen.has(id)) return true;
    const node = byId.get(id);
    if (!node) return true;
    visiting.add(id);
    visited.push(node);
    for (const childId of childIdsOf(node)) {
      if (!walk(childId)) return false;
    }
    visiting.delete(id);
    seen.add(id);
    return true;
  };

  if (!walk(rootId)) return { ok: false };
  return { ok: true, visited };
}

function resolveChildNodes(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
): A2UiComponentNode[] {
  const out: A2UiComponentNode[] = [];
  for (const id of childIdsOf(node)) {
    const child = byId.get(id);
    if (child) out.push(child);
  }
  return out;
}

const exprOf = (v: unknown) => (isA2UiPathBinding(v) || isA2UiCallExpression(v) ? v : undefined);
const checksOf = (n: A2UiComponentNode) =>
  Array.isArray(n.props["@checks"]) && n.props["@checks"].length > 0
    ? (n.props["@checks"] as readonly A2UiCheckRule[])
    : undefined;

function extractNodeText(
  node: A2UiComponentNode,
  dataModel: Readonly<Record<string, unknown>>,
): string {
  return cleanText(
    resolveBoundString(node.props.text ?? node.props.label ?? node.props.title, dataModel),
  );
}

export function extractA2UiButtonTexts(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
): { readonly direct: string; readonly nested: readonly string[] } {
  const direct = cleanText(resolveBoundString(node.props.label ?? node.props.text, dataModel));
  const seen = new Set<string>([node.id]);
  const nested: string[] = [];
  const walk = (current: A2UiComponentNode) => {
    if (seen.has(current.id)) return;
    seen.add(current.id);
    const own = cleanText(resolveBoundString(current.props.label ?? current.props.text, dataModel));
    if (own.length > 0) nested.push(own);
    for (const child of resolveChildNodes(current, byId)) {
      walk(child);
    }
  };
  for (const child of resolveChildNodes(node, byId)) {
    walk(child);
  }
  return { direct, nested };
}

function extractButtonLabel(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
): string {
  const { direct, nested } = extractA2UiButtonTexts(node, byId, dataModel);
  if (direct.length > 0) return direct;
  return nested.join(" ").trim();
}

function extractButtonActionName(node: A2UiComponentNode): string | undefined {
  const rawAction = node.props.action;
  if (typeof rawAction === "string" && rawAction.trim().length > 0) return rawAction.trim();
  const parsed = A2UiActionPayloadSchema.safeParse(rawAction);
  if (parsed.success) return resolveA2UiActionName(parsed.data);
  return undefined;
}

function parseProgressRatio(text: string): number | undefined {
  const pct = text.match(/(\d{1,3}(?:\.\d+)?)\s*%/);
  if (pct?.[1]) {
    const n = Number(pct[1]);
    if (Number.isFinite(n)) return Math.max(0, Math.min(1, n / 100));
  }
  const ratio = text.match(/(\d+)\s*\/\s*(\d+)/);
  if (ratio?.[1] && ratio?.[2]) {
    const num = Number(ratio[1]);
    const den = Number(ratio[2]);
    if (Number.isFinite(num) && Number.isFinite(den) && den > 0) {
      return Math.max(0, Math.min(1, num / den));
    }
  }
  if (text.trim() === "완료" || text.trim().toLowerCase() === "done") return 1;
  return undefined;
}

function buildSubtitleFields(items: readonly A2UiCompiledTextItem[]): {
  readonly subtitle?: string;
  readonly subtitleItems?: readonly A2UiCompiledTextItem[];
} {
  if (items.length === 0) return {};
  const lines = items.map((item) => item.text).filter((line) => line.length > 0);
  return {
    ...(lines.length > 0 ? { subtitle: lines.join("\n") } : {}),
    subtitleItems: items,
  };
}

function tryClassifyExpressChoicePicker(
  nodes: readonly A2UiComponentNode[],
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
):
  | { readonly ok: true; readonly block: A2UiCompiledBlock }
  | {
      readonly ok: false;
      readonly code: "authority_mimicry";
      readonly message: string;
    }
  | null {
  const textItems: A2UiCompiledTextItem[] = [];
  let picker: A2UiComponentNode | undefined;
  let submitLabel: string | undefined;
  let actionName: string | undefined;
  let buttonCount = 0;
  let mimicryError: { readonly code: "authority_mimicry"; readonly message: string } | null = null;

  for (const child of nodes) {
    if (child.component === "Text") {
      const txt = extractNodeText(child, dataModel);
      const expr = exprOf(child.props.text ?? child.props.label ?? child.props.title);
      if (txt && mimicsAuthorityTitle(txt)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI surface title must not imitate the app verification summary",
        };
      }
      if (txt.length > 0 || expr !== undefined) {
        textItems.push({
          text: txt,
          ...(expr !== undefined ? { expr } : {}),
        });
      }
      continue;
    }
    if (child.component === "ChoicePicker" && !picker) {
      picker = child;
      continue;
    }
    if (child.component === "Button") {
      buttonCount += 1;
      if (buttonCount > 1) return null;
      submitLabel = extractButtonLabel(child, byId, dataModel) || undefined;
      actionName = extractButtonActionName(child);
      if (submitLabel && mimicsAuthorityLabel(submitLabel)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI choice Button label must not mimic an approval button",
        };
      } else if (actionName && mimicsAuthorityLabel(actionName)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI choice action name must not mimic an approval decision",
        };
      }
      continue;
    }
    return null;
  }

  if (!picker || !Array.isArray(picker.props.options) || picker.props.options.length === 0) {
    return null;
  }

  const bound = picker.props.value ?? picker.props.selected;
  const bindingPath = isA2UiPathBinding(bound) ? bound["@path"] : undefined;
  const resolved = resolveBoundValue(bound, dataModel);
  const options: A2UiNormalizedOption[] = [];

  for (let index = 0; index < picker.props.options.length; index += 1) {
    const rawOpt = picker.props.options[index];
    if (!rawOpt || typeof rawOpt !== "object" || Array.isArray(rawOpt)) return null;
    const opt = rawOpt as Record<string, unknown>;
    const id = cleanText(resolveBoundString(opt.id ?? opt.value, dataModel)) || `choice_${index}`;
    const itemTitle = cleanText(resolveBoundString(opt.title ?? opt.label, dataModel)) || id;
    const itemSubtitle = cleanText(
      resolveBoundString(opt.subtitle ?? opt.detail ?? opt.description, dataModel),
    );
    const selected =
      typeof resolved === "string"
        ? resolved === id
        : Array.isArray(resolved)
          ? resolved.includes(id)
          : false;
    options.push({
      id,
      title: itemTitle,
      subtitle: itemSubtitle,
      selected,
      ...(bindingPath !== undefined ? { bindingPath } : {}),
    });
  }

  if (options.length === 0) return null;
  if (mimicryError) {
    return { ok: false, code: mimicryError.code, message: mimicryError.message };
  }
  const firstText = textItems[0];
  const title = firstText?.text ?? "";
  const titleExpr = firstText?.expr;
  const extraTexts = textItems.slice(1);
  const subtitleFields = buildSubtitleFields(extraTexts);
  const subtitleLines = extraTexts.map((item) => item.text).filter((line) => line.length > 0);
  const pickerLabel = cleanText(resolveBoundString(picker.props.label, dataModel));
  const resolvedTitle = title || pickerLabel || "선택 목록";
  if (mimicsAuthorityTitle(resolvedTitle)) {
    return {
      ok: false,
      code: "authority_mimicry",
      message: "A2UI surface title must not imitate the app verification summary",
    };
  }

  return {
    ok: true,
    block: {
      kind: "choice_list",
      title: resolvedTitle,
      ...(titleExpr !== undefined ? { titleExpr } : {}),
      ...subtitleFields,
      ...(submitLabel !== undefined ? { submitLabel } : {}),
      ...(actionName !== undefined ? { actionName } : {}),
      fields: [],
      options,
      progress: [],
      toggles: [],
      columns: [],
      rows: [],
      fallback: [
        resolvedTitle,
        ...subtitleLines,
        ...options.map((o) => `${o.title}${o.subtitle ? ` — ${o.subtitle}` : ""}`),
      ]
        .filter(Boolean)
        .join("\n"),
    },
  };
}

function tryClassifyTextSummaryCard(
  nodes: readonly A2UiComponentNode[],
  dataModel: Readonly<Record<string, unknown>>,
): A2UiCompiledBlock | null {
  if (nodes.length === 0 || nodes.some((node) => node.component !== "Text")) return null;
  const texts = nodes.map((node) => extractNodeText(node, dataModel)).filter((t) => t.length > 0);
  if (texts.length === 0) return null;
  const title = texts[0] ?? "";
  const subtitle = texts.length > 1 ? texts.slice(1).join("\n") : undefined;
  return {
    kind: "preview_card",
    title,
    ...(subtitle !== undefined ? { subtitle } : {}),
    fields: [],
    options: [],
    progress: [],
    toggles: [],
    columns: [],
    rows: [],
    preview: {
      title,
      ...(subtitle !== undefined ? { subtitle } : {}),
      live: false,
    },
    fallback: texts.join("\n"),
  };
}

function tryClassifyChoiceList(
  card: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
): A2UiCompiledBlock | null {
  const cardChildren = resolveChildNodes(card, byId);
  let title = "";
  let titleExpr: unknown;
  let listNode: A2UiComponentNode | undefined;

  if (cardChildren.length === 1 && cardChildren[0]?.component === "List") {
    listNode = cardChildren[0];
  } else if (cardChildren.length === 1 && cardChildren[0]?.component === "Column") {
    const colChildren = resolveChildNodes(cardChildren[0], byId);
    for (const child of colChildren) {
      if (child.component === "Text" && !title) {
        title = extractNodeText(child, dataModel);
        titleExpr = exprOf(child.props.text ?? child.props.label ?? child.props.title);
      } else if (child.component === "List" && !listNode) {
        listNode = child;
      } else {
        return null;
      }
    }
  } else {
    return null;
  }

  if (!listNode) return null;
  const rows = resolveChildNodes(listNode, byId);
  if (rows.length === 0) return null;

  const options: A2UiNormalizedOption[] = [];
  for (const row of rows) {
    if (row.component !== "Row") return null;
    const rowChildren = resolveChildNodes(row, byId);
    let itemTitle = "";
    let itemSubtitle = "";
    let selected = false;
    let bindingPath: string | undefined;
    let sawPicker = false;

    for (const child of rowChildren) {
      if (child.component === "Icon") {
        continue;
      }
      if (child.component === "Column") {
        const texts = resolveChildNodes(child, byId);
        if (texts.some((t) => t.component !== "Text")) return null;
        if (texts[0]) itemTitle = extractNodeText(texts[0], dataModel);
        if (texts[1]) itemSubtitle = extractNodeText(texts[1], dataModel);
      } else if (child.component === "Text") {
        if (!itemTitle) itemTitle = extractNodeText(child, dataModel);
        else if (!itemSubtitle) itemSubtitle = extractNodeText(child, dataModel);
      } else if (child.component === "ChoicePicker") {
        sawPicker = true;
        const bound = child.props.value ?? child.props.selected;
        if (isA2UiPathBinding(bound)) bindingPath = bound["@path"];
        const resolved = resolveBoundValue(bound, dataModel);
        const optionValue =
          typeof child.props.optionId === "string"
            ? child.props.optionId
            : typeof child.props.optionValue === "string"
              ? child.props.optionValue
              : row.id;
        if (typeof resolved === "boolean") {
          selected = resolved;
        } else if (typeof resolved === "string") {
          selected = resolved === optionValue || resolved === row.id;
        } else if (Array.isArray(resolved)) {
          selected = resolved.includes(optionValue) || resolved.includes(row.id);
        }
      } else {
        return null;
      }
    }
    if (!sawPicker && rowChildren.every((c) => c.component !== "ChoicePicker")) return null;
    if (!itemTitle) itemTitle = row.id;
    options.push({
      id: row.id,
      title: itemTitle,
      subtitle: itemSubtitle,
      selected,
      ...(bindingPath !== undefined ? { bindingPath } : {}),
    });
  }

  return {
    kind: "choice_list",
    title: title || "선택 목록",
    ...(titleExpr !== undefined ? { titleExpr } : {}),
    fields: [],
    options,
    progress: [],
    toggles: [],
    columns: [],
    rows: [],
    fallback: [title, ...options.map((o) => `${o.title}${o.subtitle ? ` — ${o.subtitle}` : ""}`)]
      .filter(Boolean)
      .join("\n"),
  };
}

function tryClassifyTable(
  column: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
): A2UiCompiledBlock | null {
  const children = resolveChildNodes(column, byId);
  const dividerIndex = children.findIndex((c) => c.component === "Divider");
  if (dividerIndex < 1) return null;

  let title = "";
  const headerRows: A2UiComponentNode[] = [];
  for (let i = 0; i < dividerIndex; i++) {
    const node = children[i];
    if (!node) continue;
    if (node.component === "Text" && headerRows.length === 0 && !title) {
      title = extractNodeText(node, dataModel);
    } else if (node.component === "Row") {
      headerRows.push(node);
    } else {
      return null;
    }
  }
  if (headerRows.length !== 1 || !headerRows[0]) return null;

  const extractRowCells = (row: A2UiComponentNode): string[] | null => {
    const cells = resolveChildNodes(row, byId);
    if (cells.length === 0 || cells.some((c) => c.component !== "Text")) return null;
    return cells.map((c) => extractNodeText(c, dataModel));
  };

  const columns = extractRowCells(headerRows[0]);
  if (!columns || columns.length === 0) return null;

  const rows: string[][] = [];
  for (let i = dividerIndex + 1; i < children.length; i++) {
    const node = children[i];
    if (node?.component !== "Row") return null;
    const cells = extractRowCells(node);
    if (!cells) return null;
    rows.push(cells);
  }

  return {
    kind: "table",
    title: title || "표",
    fields: [],
    options: [],
    progress: [],
    toggles: [],
    columns,
    rows,
    fallback: [title, columns.join(" | "), ...rows.map((r) => r.join(" | "))]
      .filter(Boolean)
      .join("\n"),
  };
}

function tryClassifyPreviewCard(
  column: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
): A2UiCompiledBlock | null {
  const children = resolveChildNodes(column, byId);
  const allowed = new Set(["Image", "Video", "Text", "Button"]);
  if (children.length < 2 || children.some((c) => !allowed.has(c.component))) return null;

  const media = children.find((c) => c.component === "Image" || c.component === "Video");
  if (!media) return null;

  const texts = children
    .filter((c) => c.component === "Text")
    .map((c) => extractNodeText(c, dataModel))
    .filter((t) => t.length > 0);
  if (texts.length === 0) return null;

  const button = children.find((c) => c.component === "Button");
  const rawUrl =
    resolveBoundString(button?.props.url ?? media.props.url ?? media.props.src, dataModel).trim() ||
    undefined;
  const safeUrl = rawUrl && /^https?:\/\//i.test(rawUrl) ? rawUrl : undefined;
  const live = media.component === "Video" || resolveBoundBoolean(media.props.live, dataModel);

  const previewTitle = texts[0] ?? "";
  const previewSubtitle = texts[1];

  return {
    kind: "preview_card",
    title: previewTitle,
    ...(previewSubtitle !== undefined ? { subtitle: previewSubtitle } : {}),
    fields: [],
    options: [],
    progress: [],
    toggles: [],
    columns: [],
    rows: [],
    preview: {
      title: previewTitle,
      ...(previewSubtitle !== undefined ? { subtitle: previewSubtitle } : {}),
      ...(safeUrl !== undefined ? { url: safeUrl } : {}),
      live,
    },
    fallback: [previewTitle, previewSubtitle, safeUrl].filter(Boolean).join("\n"),
  };
}

function tryClassifyToggleGroup(
  column: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
):
  | { readonly ok: true; readonly block: A2UiCompiledBlock }
  | {
      readonly ok: false;
      readonly code: "authority_mimicry";
      readonly message: string;
    }
  | null {
  const children = resolveChildNodes(column, byId);
  if (children.length === 0) return null;

  const textItems: A2UiCompiledTextItem[] = [];
  const toggles: A2UiNormalizedToggleItem[] = [];
  let buttonCount = 0;
  let mimicryError: { readonly code: "authority_mimicry"; readonly message: string } | null = null;

  for (const child of children) {
    if (child.component === "Text") {
      const txt = extractNodeText(child, dataModel);
      const expr = exprOf(child.props.text ?? child.props.label ?? child.props.title);
      if (txt && mimicsAuthorityTitle(txt)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI surface title must not imitate the app verification summary",
        };
      }
      if (txt.length > 0 || expr !== undefined) {
        textItems.push({
          text: txt,
          ...(expr !== undefined ? { expr } : {}),
        });
      }
      continue;
    }
    if (child.component === "CheckBox") {
      const bound = child.props.value ?? child.props.checked;
      const bindingPath = isA2UiPathBinding(bound) ? bound["@path"] : undefined;
      const enabled = resolveBoundBoolean(bound, dataModel);
      const resolvedLabel = cleanText(resolveBoundString(child.props.label, dataModel)) || child.id;
      toggles.push({
        id: child.id,
        label: resolvedLabel,
        schedule: "",
        enabled,
        ...(bindingPath !== undefined ? { bindingPath } : {}),
      });
      continue;
    }
    if (child.component === "Button") {
      buttonCount += 1;
      if (buttonCount > 1) return null;
      const btnLabel = extractButtonLabel(child, byId, dataModel);
      const btnAction = extractButtonActionName(child);
      if (btnLabel && mimicsAuthorityLabel(btnLabel)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI toggle Button label must not mimic an approval button",
        };
      } else if (btnAction && mimicsAuthorityLabel(btnAction)) {
        mimicryError ??= {
          code: "authority_mimicry",
          message: "A2UI toggle action name must not mimic an approval decision",
        };
      }
      continue;
    }
    if (child.component !== "Row") return null;
    const rowChildren = resolveChildNodes(child, byId);
    let label = "";
    let schedule = "";
    let checkbox: A2UiComponentNode | undefined;

    for (const rc of rowChildren) {
      if (rc.component === "Text") {
        if (!label) label = extractNodeText(rc, dataModel);
        else if (!schedule) schedule = extractNodeText(rc, dataModel);
      } else if (rc.component === "Column") {
        const subTexts = resolveChildNodes(rc, byId);
        if (subTexts.some((t) => t.component !== "Text")) return null;
        if (subTexts[0]) label = extractNodeText(subTexts[0], dataModel);
        if (subTexts[1]) schedule = extractNodeText(subTexts[1], dataModel);
      } else if (rc.component === "CheckBox" && !checkbox) {
        checkbox = rc;
      } else {
        return null;
      }
    }
    if (!checkbox) return null;
    const bound = checkbox.props.value ?? checkbox.props.checked;
    const bindingPath = isA2UiPathBinding(bound) ? bound["@path"] : undefined;
    const enabled = resolveBoundBoolean(bound, dataModel);
    const resolvedLabel =
      label || cleanText(resolveBoundString(checkbox.props.label, dataModel)) || child.id;
    toggles.push({
      id: checkbox.id || child.id,
      label: resolvedLabel,
      schedule,
      enabled,
      ...(bindingPath !== undefined ? { bindingPath } : {}),
    });
  }

  if (toggles.length === 0) return null;
  if (mimicryError) {
    return { ok: false, code: mimicryError.code, message: mimicryError.message };
  }
  const firstText = textItems[0];
  const title = firstText?.text ?? "";
  const titleExpr = firstText?.expr;
  const extraTexts = textItems.slice(1);
  const subtitleFields = buildSubtitleFields(extraTexts);
  const subtitleLines = extraTexts.map((item) => item.text).filter((line) => line.length > 0);
  const resolvedTitle = title || "토글 묶음";
  if (mimicsAuthorityTitle(resolvedTitle)) {
    return {
      ok: false,
      code: "authority_mimicry",
      message: "A2UI surface title must not imitate the app verification summary",
    };
  }

  return {
    ok: true,
    block: {
      kind: "toggle_group",
      title: resolvedTitle,
      ...(titleExpr !== undefined ? { titleExpr } : {}),
      ...subtitleFields,
      fields: [],
      options: [],
      progress: [],
      toggles,
      columns: [],
      rows: [],
      fallback: [
        title,
        ...subtitleLines,
        ...toggles.map((t) => `${t.label}: ${t.enabled ? "켜짐" : "꺼짐"}`),
      ]
        .filter(Boolean)
        .join("\n"),
    },
  };
}

function tryClassifyProgressGroup(
  column: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
  kindHint?: string,
): A2UiCompiledBlock | null {
  const children = resolveChildNodes(column, byId);
  if (children.length === 0) return null;

  let title = "";
  const items: A2UiNormalizedProgressItem[] = [];
  let hasProgressBar = false;

  for (const child of children) {
    if (child.component === "Text" && items.length === 0 && !title) {
      title = extractNodeText(child, dataModel);
      continue;
    }
    if (child.component !== "Row") return null;
    const rowChildren = resolveChildNodes(child, byId);
    let label = "";
    let detail = "";
    let fraction: number | undefined;
    let bindingPath: string | undefined;
    let rowHasProgressBar = false;

    for (const rc of rowChildren) {
      if (rc.component === "Icon") continue;
      if (rc.component === "Column") {
        const subTexts = resolveChildNodes(rc, byId);
        if (subTexts.some((t) => t.component !== "Text")) return null;
        if (subTexts[0]) label = extractNodeText(subTexts[0], dataModel);
        if (subTexts[1]) detail = extractNodeText(subTexts[1], dataModel);
      } else if (rc.component === "Text") {
        const txt = extractNodeText(rc, dataModel);
        const maybeRatio = parseProgressRatio(txt);
        if (maybeRatio !== undefined && label.length > 0 && fraction === undefined) {
          fraction = maybeRatio;
          if (!detail) detail = txt;
        } else if (!label) {
          label = txt;
        } else if (!detail) {
          detail = txt;
        }
      } else if (rc.component === "ProgressBar") {
        hasProgressBar = true;
        rowHasProgressBar = true;
        const bound = rc.props.value ?? rc.props.fraction ?? rc.props.progress;
        if (isA2UiPathBinding(bound)) bindingPath = bound["@path"];
        const num = resolveBoundNumber(bound, dataModel);
        if (num !== undefined) {
          fraction = num > 1 ? Math.max(0, Math.min(1, num / 100)) : Math.max(0, Math.min(1, num));
        }
        if (!label) {
          label = cleanText(resolveBoundString(rc.props.label, dataModel));
        }
      } else {
        return null;
      }
    }

    if (!rowHasProgressBar && fraction === undefined && kindHint !== "progress_group") {
      return null;
    }
    items.push({
      id: child.id,
      label: label || child.id,
      detail,
      fraction: fraction ?? 0,
      ...(bindingPath !== undefined ? { bindingPath } : {}),
      ...(!rowHasProgressBar ? { textFallback: true } : {}),
    });
  }

  if (items.length === 0) return null;
  if (!hasProgressBar && kindHint !== "progress_group" && items.every((i) => i.fraction === 0)) {
    return null;
  }

  return {
    kind: "progress_group",
    title: title || "진행 상황",
    fields: [],
    options: [],
    progress: items,
    toggles: [],
    columns: [],
    rows: [],
    fallback: [title, ...items.map((i) => `${i.label}: ${Math.round(i.fraction * 100)}%`)]
      .filter(Boolean)
      .join("\n"),
  };
}

function tryClassifyForm(
  column: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  dataModel: Readonly<Record<string, unknown>>,
):
  | { readonly ok: true; readonly block: A2UiCompiledBlock }
  | {
      readonly ok: false;
      readonly code: "authority_mimicry" | "secret_field_forbidden";
      readonly message: string;
    }
  | null {
  const children = resolveChildNodes(column, byId);
  const allowed = new Set(["Text", "TextField", "CheckBox", "Button"]);
  if (children.length === 0 || children.some((c) => !allowed.has(c.component))) return null;

  const textFields = children.filter((c) => c.component === "TextField");
  if (textFields.length === 0) return null;

  const buttons = children.filter((c) => c.component === "Button");
  if (buttons.length > 1) return null;

  let sawTitle = false;
  let title = "";
  let titleExpr: unknown;
  const extraTexts: A2UiCompiledTextItem[] = [];
  let pendingText: A2UiCompiledTextItem | undefined;
  const fields: A2UiNormalizedField[] = [];
  let submitLabel: string | undefined;
  let actionName: string | undefined;

  for (const child of children) {
    if (child.component === "Text") {
      const txt = extractNodeText(child, dataModel);
      const rawText = child.props.text ?? child.props.label ?? child.props.title;
      const expr = exprOf(rawText);
      if (txt && mimicsAuthorityTitle(txt)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI surface title must not imitate the app verification summary",
        };
      }
      if (txt.length === 0 && expr === undefined) continue;
      const item: A2UiCompiledTextItem = {
        text: txt,
        ...(expr !== undefined ? { expr } : {}),
      };
      if (!sawTitle && fields.length === 0 && pendingText === undefined) {
        sawTitle = true;
        title = txt;
        titleExpr = expr;
      } else {
        if (pendingText !== undefined) extraTexts.push(pendingText);
        pendingText = item;
      }
    } else if (child.component === "TextField") {
      const boundValue = child.props.value ?? child.props.text;
      const bindingPath = isA2UiPathBinding(boundValue) ? boundValue["@path"] : undefined;
      const explicitLabel = cleanText(resolveBoundString(child.props.label, dataModel));
      let label: string;
      let labelExpr: unknown;
      if (explicitLabel.length > 0) {
        if (
          pendingText !== undefined &&
          (pendingText.text !== explicitLabel || pendingText.expr !== undefined)
        ) {
          extraTexts.push(pendingText);
        }
        label = explicitLabel;
        labelExpr = exprOf(child.props.label);
      } else {
        label = pendingText?.text || child.id;
        labelExpr = exprOf(child.props.label) ?? pendingText?.expr;
      }
      pendingText = undefined;
      const placeholder = cleanText(resolveBoundString(child.props.placeholder, dataModel));
      const placeholderExpr = exprOf(child.props.placeholder);
      const value = cleanText(resolveBoundString(boundValue, dataModel));
      const required = resolveBoundBoolean(child.props.required, dataModel);
      const checks = checksOf(child);
      if (asksForSecret(label, child.id, placeholder)) {
        return {
          ok: false,
          code: "secret_field_forbidden",
          message:
            "A2UI form TextField must not ask for a password, card number, code or other secret",
        };
      }
      if (FORBIDDEN_APPROVAL_FIELD_WORDS.some((word) => label.trim().toLowerCase() === word)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI form field label must not be an approval word",
        };
      }
      fields.push({
        id: child.id,
        label,
        value,
        placeholder,
        required,
        ...(bindingPath !== undefined ? { bindingPath } : {}),
        ...(checks !== undefined ? { checks } : {}),
        ...(labelExpr !== undefined ? { labelExpr } : {}),
        ...(placeholderExpr !== undefined ? { placeholderExpr } : {}),
      });
    } else if (child.component === "CheckBox") {
      const bound = child.props.value ?? child.props.checked;
      const bindingPath = isA2UiPathBinding(bound) ? bound["@path"] : undefined;
      const explicitLabel = cleanText(resolveBoundString(child.props.label, dataModel));
      let label: string;
      let labelExpr: unknown;
      if (explicitLabel.length > 0) {
        if (
          pendingText !== undefined &&
          (pendingText.text !== explicitLabel || pendingText.expr !== undefined)
        ) {
          extraTexts.push(pendingText);
        }
        label = explicitLabel;
        labelExpr = exprOf(child.props.label);
      } else {
        label = pendingText?.text || child.id;
        labelExpr = exprOf(child.props.label) ?? pendingText?.expr;
      }
      pendingText = undefined;
      const checked = resolveBoundBoolean(bound, dataModel);
      const checks = checksOf(child);
      fields.push({
        id: child.id,
        label,
        value: checked ? "true" : "false",
        placeholder: "",
        required: false,
        control: "checkbox",
        ...(bindingPath !== undefined ? { bindingPath } : {}),
        ...(checks !== undefined ? { checks } : {}),
        ...(labelExpr !== undefined ? { labelExpr } : {}),
      });
    } else if (child.component === "Button") {
      submitLabel = extractButtonLabel(child, byId, dataModel) || undefined;
      actionName = extractButtonActionName(child);
      if (submitLabel && mimicsAuthorityLabel(submitLabel)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI form Button label must not mimic an approval button",
        };
      }
      if (actionName && mimicsAuthorityLabel(actionName)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI form action name must not mimic an approval decision",
        };
      }
    }
  }

  if (pendingText !== undefined) extraTexts.push(pendingText);
  const subtitleFields = buildSubtitleFields(extraTexts);
  const subtitleLines = extraTexts.map((item) => item.text).filter((line) => line.length > 0);
  const resolvedTitle = title || "폼";
  if (mimicsAuthorityTitle(resolvedTitle)) {
    return {
      ok: false,
      code: "authority_mimicry",
      message: "A2UI surface title must not imitate the app verification summary",
    };
  }

  return {
    ok: true,
    block: {
      kind: "form",
      title: resolvedTitle,
      ...(titleExpr !== undefined ? { titleExpr } : {}),
      ...subtitleFields,
      ...(submitLabel !== undefined ? { submitLabel } : {}),
      ...(actionName !== undefined ? { actionName } : {}),
      fields,
      options: [],
      progress: [],
      toggles: [],
      columns: [],
      rows: [],
      fallback: [
        resolvedTitle,
        ...subtitleLines,
        ...fields.map((f) => `${f.label}: ${f.value || f.placeholder}`),
      ]
        .filter(Boolean)
        .join("\n"),
    },
  };
}

/**
 * Validates an A2UI v1.0 surface against AgentFlow's closed catalog (16 allowed standard components
 * + ProgressBar extension, strictly rejecting Tabs/Modal/non-catalog/authority components) and
 * strict 6-composition contract from `ds-genui.html`.
 */
export function validateAndClassifyA2UiSurface(raw: unknown): A2UiValidationResult {
  if (hasForgedA2UiTrustField(raw)) {
    return {
      ok: false,
      code: "forged_trust_field",
      message: "A2UI payload must not supply forged trust fields",
      fallbackText: "보여 줄 수 없는 카드예요",
    };
  }
  if (hasA2UiScriptInjection(raw)) {
    return {
      ok: false,
      code: "script_injection_rejected",
      message: "A2UI payload must not contain script or unsafe protocol payloads",
      fallbackText: "보여 줄 수 없는 카드예요",
    };
  }
  const surface = extractA2UiSurface(raw);
  if (!surface || surface.components.length === 0) {
    return {
      ok: false,
      code: "invalid_surface",
      message: "A2UI surface must contain a non-empty flat components list",
      fallbackText: "유효하지 않은 A2UI 블록입니다.",
    };
  }

  const fallbackText = collectFallbackText(surface.components, surface.dataModel);
  const byId = new Map<string, A2UiComponentNode>();
  for (const node of surface.components) {
    byId.set(node.id, node);
  }

  for (const node of surface.components) {
    if (isRejectedA2UiCatalogComponent(node.component)) {
      return {
        ok: false,
        code: "rejected_catalog_component",
        message: `A2UI component '${node.component}' is explicitly rejected by Nara policy`,
        fallbackText,
      };
    }
    if (isForbiddenA2UiComponentName(node.component)) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: `A2UI component '${node.component}' is forbidden by authority separation`,
        fallbackText,
      };
    }
    if (nodeAsksForSecret(node, surface.dataModel)) {
      return {
        ok: false,
        code: "secret_field_forbidden",
        message:
          "A2UI input component must not ask for a password, card number, code or other secret",
        fallbackText,
      };
    }
    if (node.component === "Button") {
      const { direct, nested } = extractA2UiButtonTexts(node, byId, surface.dataModel);
      if (isBlockedA2UiButtonTexts(direct, nested)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI Button label must not mimic an approval button",
          fallbackText,
        };
      }
      const actionName = extractButtonActionName(node);
      if (actionName) {
        if (isBlockedA2UiButtonLabel(actionName)) {
          return {
            ok: false,
            code: "authority_mimicry",
            message: "A2UI Button action name must not mimic an approval decision",
            fallbackText,
          };
        }
        if (isPrivilegedA2UiActionName(actionName)) {
          return {
            ok: false,
            code: "privileged_action_forbidden",
            message: `A2UI Button action '${actionName}' is privileged and forbidden`,
            fallbackText,
          };
        }
      }
    }
    if (node.component === "Text") {
      const txt = extractNodeText(node, surface.dataModel);
      if (txt && mimicsAuthorityTitle(txt)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI surface title must not imitate the app verification summary",
          fallbackText,
        };
      }
    }
  }

  for (const node of surface.components) {
    if (!ALLOWED_COMPONENT_SET.has(node.component)) {
      return {
        ok: false,
        code: "unknown_component",
        message: `A2UI component '${node.component}' is not in the allowed catalog`,
        fallbackText,
      };
    }
  }

  const rootNode = byId.get(surface.root);
  if (!rootNode) {
    return {
      ok: false,
      code: "missing_root",
      message: `A2UI surface root '${surface.root}' was not found in components`,
      fallbackText,
    };
  }

  const cycleCheck = checkCyclesAndCollectTree(surface.root, byId);
  if (!cycleCheck.ok) {
    return {
      ok: false,
      code: "cycle_detected",
      message: "A2UI component reference graph contains a cycle",
      fallbackText,
    };
  }

  for (const node of surface.components) {
    const r = validateA2UiComponentPropsExpressions(node.props, surface.dataModel);
    if (!r.ok) return { ok: false, code: "invalid_expression", message: r.message, fallbackText };
  }

  if (rootNode.component !== "Card") {
    return {
      ok: false,
      code: "invalid_composition",
      message: `A2UI surface root must be 'Card', got '${rootNode.component}'`,
      fallbackText,
    };
  }

  const choiceList = tryClassifyChoiceList(rootNode, byId, surface.dataModel);
  if (choiceList) {
    if (mimicsAuthorityTitle(choiceList.title)) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: "A2UI surface title must not imitate the app verification summary",
        fallbackText,
      };
    }
    return { ok: true, surface, block: choiceList };
  }

  const cardChildren = resolveChildNodes(rootNode, byId);
  if (cardChildren.length === 1 && cardChildren[0]?.component === "ChoicePicker") {
    const directChoice = tryClassifyExpressChoicePicker(cardChildren, byId, surface.dataModel);
    if (directChoice) {
      if (!directChoice.ok) {
        return { ok: false, code: directChoice.code, message: directChoice.message, fallbackText };
      }
      return { ok: true, surface, block: directChoice.block };
    }
  }
  if (cardChildren.length === 1 && cardChildren[0]?.component === "Text") {
    const summary = tryClassifyTextSummaryCard(cardChildren, surface.dataModel);
    if (summary) {
      if (mimicsAuthorityTitle(summary.title)) {
        return {
          ok: false,
          code: "authority_mimicry",
          message: "A2UI surface title must not imitate the app verification summary",
          fallbackText,
        };
      }
      return { ok: true, surface, block: summary };
    }
  }
  if (cardChildren.length !== 1 || cardChildren[0]?.component !== "Column") {
    return {
      ok: false,
      code: "invalid_composition",
      message: "A2UI Card must wrap a single Column or List matching one of the 6 compositions",
      fallbackText,
    };
  }
  const column = cardChildren[0];
  const columnChildren = resolveChildNodes(column, byId);

  const expressChoice = tryClassifyExpressChoicePicker(columnChildren, byId, surface.dataModel);
  if (expressChoice) {
    if (!expressChoice.ok) {
      return { ok: false, code: expressChoice.code, message: expressChoice.message, fallbackText };
    }
    return { ok: true, surface, block: expressChoice.block };
  }

  const formCheck = tryClassifyForm(column, byId, surface.dataModel);
  if (formCheck) {
    if (!formCheck.ok) {
      return { ok: false, code: formCheck.code, message: formCheck.message, fallbackText };
    }
    return { ok: true, surface, block: formCheck.block };
  }

  const table = tryClassifyTable(column, byId, surface.dataModel);
  if (table) {
    if (mimicsAuthorityTitle(table.title)) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: "A2UI surface title must not imitate the app verification summary",
        fallbackText,
      };
    }
    return { ok: true, surface, block: table };
  }

  const preview = tryClassifyPreviewCard(column, byId, surface.dataModel);
  if (preview) {
    if (mimicsAuthorityTitle(preview.title)) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: "A2UI surface title must not imitate the app verification summary",
        fallbackText,
      };
    }
    return { ok: true, surface, block: preview };
  }

  const toggles = tryClassifyToggleGroup(column, byId, surface.dataModel);
  if (toggles) {
    if (!toggles.ok) {
      return { ok: false, code: toggles.code, message: toggles.message, fallbackText };
    }
    return { ok: true, surface, block: toggles.block };
  }

  const progress = tryClassifyProgressGroup(column, byId, surface.dataModel, surface.kindHint);
  if (progress) {
    if (mimicsAuthorityTitle(progress.title)) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: "A2UI surface title must not imitate the app verification summary",
        fallbackText,
      };
    }
    return { ok: true, surface, block: progress };
  }

  const textSummary = tryClassifyTextSummaryCard(columnChildren, surface.dataModel);
  if (textSummary) {
    if (
      mimicsAuthorityTitle(textSummary.title) ||
      (textSummary.subtitle !== undefined && mimicsAuthorityTitle(textSummary.subtitle))
    ) {
      return {
        ok: false,
        code: "authority_mimicry",
        message: "A2UI surface title must not imitate the app verification summary",
        fallbackText,
      };
    }
    return { ok: true, surface, block: textSummary };
  }

  return {
    ok: false,
    code: "invalid_composition",
    message: "A2UI component tree does not match any of the 6 allowed Nara compositions",
    fallbackText,
  };
}

export function reevaluateA2UiSurface(
  surface: A2UiSurfaceDocument,
  nextDataModel: Readonly<Record<string, unknown>>,
): A2UiValidationResult {
  return validateAndClassifyA2UiSurface({
    surfaceId: surface.surfaceId,
    root: surface.root,
    ...(surface.catalogId !== undefined ? { catalogId: surface.catalogId } : {}),
    ...(surface.kindHint !== undefined ? { kind: surface.kindHint } : {}),
    components: surface.components.map((n) => ({
      id: n.id,
      component: n.component,
      ...(n.child !== undefined ? { child: n.child } : {}),
      ...(n.children !== undefined ? { children: n.children } : {}),
      ...n.props,
    })),
    dataModel: nextDataModel,
  });
}

export interface A2UiCompilableBlock {
  readonly kind: A2UiGenUiKind;
  readonly title: string;
  readonly subtitle?: string;
  readonly submitLabel?: string;
  readonly fields?: readonly {
    readonly id: string;
    readonly label: string;
    readonly value?: string;
    readonly placeholder?: string;
    readonly required?: boolean;
  }[];
  readonly options?: readonly {
    readonly id: string;
    readonly title: string;
    readonly subtitle?: string;
    readonly selected?: boolean;
  }[];
  readonly progress?: readonly {
    readonly id: string;
    readonly label: string;
    readonly detail?: string;
    readonly fraction: number;
  }[];
  readonly toggles?: readonly {
    readonly id: string;
    readonly label: string;
    readonly schedule?: string;
    readonly enabled: boolean;
  }[];
  readonly columns?: readonly string[];
  readonly rows?: readonly (readonly string[])[];
  readonly preview?: {
    readonly title: string;
    readonly subtitle?: string;
    readonly url?: string;
    readonly live?: boolean;
  };
}

function escapePointerSegment(segment: string): string {
  return segment.replace(/~/g, "~0").replace(/\//g, "~1");
}

/**
 * Compiles one of the 6 validated GenUI blocks into a canonical A2UI v1.0 surface + message
 * sequence (`createSurface` -> `updateComponents` -> `updateDataModel`) using `{ "@path": "/..." }`
 * JSON Pointer bindings.
 */
export function compileGenUiBlockToA2UiSurface(
  surfaceId: string,
  block: A2UiCompilableBlock,
): A2UiSurfaceDocument & { readonly messages: readonly Record<string, unknown>[] } {
  const components: A2UiComponentNode[] = [];
  let dataModel: Record<string, unknown> = { title: block.title };

  if (block.kind === "form") {
    const colChildren: string[] = ["title"];
    components.push({
      id: "title",
      component: "Text",
      props: { text: { "@path": "/title" } },
    });
    const fieldsModel: Record<string, string> = {};
    for (const field of block.fields ?? []) {
      const pointer = `/fields/${escapePointerSegment(field.id)}`;
      fieldsModel[field.id] = field.value ?? "";
      const labelId = `label_${field.id}`;
      colChildren.push(labelId, field.id);
      components.push({
        id: labelId,
        component: "Text",
        props: { text: field.label },
      });
      components.push({
        id: field.id,
        component: "TextField",
        props: {
          label: field.label,
          value: { "@path": pointer },
          placeholder: field.placeholder ?? "",
          required: Boolean(field.required),
        },
      });
    }
    dataModel = { ...dataModel, fields: fieldsModel };
    colChildren.push("submit_btn");
    components.push({
      id: "submit_btn",
      component: "Button",
      props: {
        label: block.submitLabel ?? "보내기",
        action: {
          name: "form.submit",
          event: { name: "form.submit" },
        },
      },
    });
    components.push({ id: "col", component: "Column", children: colChildren, props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  } else if (block.kind === "choice_list") {
    const rowIds: string[] = [];
    const selectedOpt = (block.options ?? []).find((o) => o.selected)?.id ?? "";
    dataModel = { ...dataModel, selectedChoice: selectedOpt };
    components.push({
      id: "title",
      component: "Text",
      props: { text: { "@path": "/title" } },
    });
    for (const opt of block.options ?? []) {
      const iconId = `icon_${opt.id}`;
      const colId = `col_${opt.id}`;
      const titleId = `t_${opt.id}`;
      const subId = `s_${opt.id}`;
      const pickerId = `pick_${opt.id}`;
      const textKids = [titleId];
      components.push({ id: iconId, component: "Icon", props: { name: "choice" } });
      components.push({ id: titleId, component: "Text", props: { text: opt.title } });
      if (opt.subtitle) {
        textKids.push(subId);
        components.push({ id: subId, component: "Text", props: { text: opt.subtitle } });
      }
      components.push({ id: colId, component: "Column", children: textKids, props: {} });
      components.push({
        id: pickerId,
        component: "ChoicePicker",
        props: { optionId: opt.id, value: { "@path": "/selectedChoice" } },
      });
      components.push({
        id: opt.id,
        component: "Row",
        children: [iconId, colId, pickerId],
        props: {},
      });
      rowIds.push(opt.id);
    }
    components.push({ id: "list", component: "List", children: rowIds, props: {} });
    components.push({ id: "col", component: "Column", children: ["title", "list"], props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  } else if (block.kind === "table") {
    const colChildren: string[] = ["title", "header_row", "header_div"];
    components.push({ id: "title", component: "Text", props: { text: { "@path": "/title" } } });
    const headerIds: string[] = [];
    for (const [ci, colName] of (block.columns ?? []).entries()) {
      const cid = `h_${ci}`;
      headerIds.push(cid);
      components.push({ id: cid, component: "Text", props: { text: colName } });
    }
    components.push({ id: "header_row", component: "Row", children: headerIds, props: {} });
    components.push({ id: "header_div", component: "Divider", props: {} });
    const rowsData: string[][] = [];
    for (const [ri, row] of (block.rows ?? []).entries()) {
      rowsData.push([...row]);
      const cellIds: string[] = [];
      for (const [ci] of row.entries()) {
        const cellId = `r_${ri}_c_${ci}`;
        cellIds.push(cellId);
        components.push({
          id: cellId,
          component: "Text",
          props: { text: { "@path": `/rows/${ri}/${ci}` } },
        });
      }
      const rowId = `row_${ri}`;
      colChildren.push(rowId);
      components.push({ id: rowId, component: "Row", children: cellIds, props: {} });
    }
    dataModel = { ...dataModel, rows: rowsData };
    components.push({ id: "col", component: "Column", children: colChildren, props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  } else if (block.kind === "preview_card") {
    const preview = block.preview ?? { title: block.title, subtitle: block.subtitle, live: false };
    dataModel = {
      ...dataModel,
      preview: {
        title: preview.title,
        subtitle: preview.subtitle ?? "",
        url: preview.url ?? "",
        live: Boolean(preview.live),
      },
    };
    const colChildren: string[] = ["media", "preview_title"];
    components.push({
      id: "media",
      component: preview.live ? "Video" : "Image",
      props: {
        url: { "@path": "/preview/url" },
        live: { "@path": "/preview/live" },
      },
    });
    components.push({
      id: "preview_title",
      component: "Text",
      props: { text: { "@path": "/preview/title" } },
    });
    if (preview.subtitle) {
      colChildren.push("preview_subtitle");
      components.push({
        id: "preview_subtitle",
        component: "Text",
        props: { text: { "@path": "/preview/subtitle" } },
      });
    }
    if (preview.url) {
      colChildren.push("preview_action");
      components.push({
        id: "preview_action",
        component: "Button",
        props: {
          label: "열기",
          url: { "@path": "/preview/url" },
          action: { name: "card.reply", event: { name: "card.reply" } },
        },
      });
    }
    components.push({ id: "col", component: "Column", children: colChildren, props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  } else if (block.kind === "toggle_group") {
    const colChildren: string[] = ["title"];
    components.push({ id: "title", component: "Text", props: { text: { "@path": "/title" } } });
    const togglesModel: Record<string, boolean> = {};
    for (const toggle of block.toggles ?? []) {
      const pointer = `/toggles/${escapePointerSegment(toggle.id)}`;
      togglesModel[toggle.id] = toggle.enabled;
      const rowId = `row_${toggle.id}`;
      const textColId = `tcol_${toggle.id}`;
      const labelId = `lbl_${toggle.id}`;
      const schedId = `sch_${toggle.id}`;
      const textKids = [labelId];
      components.push({ id: labelId, component: "Text", props: { text: toggle.label } });
      if (toggle.schedule) {
        textKids.push(schedId);
        components.push({ id: schedId, component: "Text", props: { text: toggle.schedule } });
      }
      components.push({ id: textColId, component: "Column", children: textKids, props: {} });
      components.push({
        id: toggle.id,
        component: "CheckBox",
        props: { label: toggle.label, value: { "@path": pointer } },
      });
      components.push({
        id: rowId,
        component: "Row",
        children: [textColId, toggle.id],
        props: {},
      });
      colChildren.push(rowId);
    }
    dataModel = { ...dataModel, toggles: togglesModel };
    components.push({ id: "col", component: "Column", children: colChildren, props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  } else {
    const colChildren: string[] = ["title"];
    components.push({ id: "title", component: "Text", props: { text: { "@path": "/title" } } });
    const progressModel: Record<string, number> = {};
    for (const item of block.progress ?? []) {
      const pointer = `/progress/${escapePointerSegment(item.id)}`;
      progressModel[item.id] = item.fraction;
      const textColId = `pcol_${item.id}`;
      const labelId = `plbl_${item.id}`;
      const detId = `pdet_${item.id}`;
      const barId = `pbar_${item.id}`;
      const textKids = [labelId];
      components.push({ id: labelId, component: "Text", props: { text: item.label } });
      if (item.detail) {
        textKids.push(detId);
        components.push({ id: detId, component: "Text", props: { text: item.detail } });
      }
      components.push({ id: textColId, component: "Column", children: textKids, props: {} });
      components.push({
        id: barId,
        component: "ProgressBar",
        props: { label: item.label, value: { "@path": pointer } },
      });
      components.push({
        id: item.id,
        component: "Row",
        children: [textColId, barId],
        props: {},
      });
      colChildren.push(item.id);
    }
    dataModel = { ...dataModel, progress: progressModel };
    components.push({ id: "col", component: "Column", children: colChildren, props: {} });
    components.push({ id: "root", component: "Card", child: "col", props: {} });
  }

  const wireComponents = components.map((node) => ({
    id: node.id,
    component: node.component,
    ...(node.child !== undefined ? { child: node.child } : {}),
    ...(node.children !== undefined ? { children: node.children } : {}),
    ...node.props,
  }));

  const messages: Record<string, unknown>[] = [
    {
      createSurface: {
        surfaceId,
        root: "root",
        catalogId: "agentflow.a2ui.v1",
        kind: block.kind,
      },
    },
    {
      updateComponents: {
        surfaceId,
        components: wireComponents,
      },
    },
    {
      updateDataModel: {
        surfaceId,
        value: dataModel,
      },
    },
  ];

  return {
    version: A2UI_SPEC_VERSION,
    surfaceId,
    root: "root",
    catalogId: "agentflow.a2ui.v1",
    kindHint: block.kind,
    components,
    dataModel,
    messages,
  };
}
