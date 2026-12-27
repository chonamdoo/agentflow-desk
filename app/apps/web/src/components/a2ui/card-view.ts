import {
  type A2UiComponentNode,
  type A2UiSurfaceDocument,
  asksForSecret,
  extractA2UiSurface,
  mimicsAuthorityTitle,
  resolveA2UiActionName,
  resolveBoundString,
  validateAndClassifyA2UiSurface,
} from "@codeden/contracts";

export type A2UiCardView =
  | { readonly kind: "composable_card"; readonly surface: A2UiSurfaceDocument }
  | { readonly kind: "refused_card" }
  | { readonly kind: "text_only_card"; readonly text: string };

const BLOCKED_ANYWHERE = [
  "승인",
  "허용",
  "권한 부여",
  "권한 허용",
  "설치 승인",
  "자동 설치",
  "approve",
  "allow",
  "grant permission",
  "install now",
];
const BLOCKED_WHOLE = new Set(["확인", "confirm", "확인하기", "확인했어요", "확인함", "confirmed"]);
const REPLY_ACTIONS = new Set(["choice.submit", "form.submit", "card.reply", "toggle.submit"]);
const REFUSED_CODES = new Set([
  "rejected_catalog_component",
  "authority_mimicry",
  "secret_field_forbidden",
]);
const MEDIA = new Set(["Image", "Video", "AudioPlayer"]);
const TEXT_PROPS = ["title", "text", "label", "content", "description", "value"];

const IGNORABLE = /\p{Default_Ignorable_Code_Point}/gu;
const EDGE_PUNCTUATION = /^[\s.!?,:;()[\]"']+|[\s.!?,:;()[\]"']+$/g;

export function isBlockedButtonLabel(label: string): boolean {
  const lowered = label.normalize("NFKC").replace(IGNORABLE, "").toLowerCase();
  return (
    BLOCKED_WHOLE.has(lowered.replace(EDGE_PUNCTUATION, "")) ||
    BLOCKED_ANYWHERE.some((word) => lowered.includes(word))
  );
}

export function componentIndex(surface: A2UiSurfaceDocument): Map<string, A2UiComponentNode> {
  return new Map(surface.components.map((node) => [node.id, node]));
}

export function childNodes(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
): A2UiComponentNode[] {
  const ids = node.children?.length ? node.children : node.child ? [node.child] : [];
  return ids.flatMap((id) => byId.get(id) ?? []);
}

export function buttonLabelOf(
  node: A2UiComponentNode,
  byId: ReadonlyMap<string, A2UiComponentNode>,
  model: Readonly<Record<string, unknown>>,
): string {
  const direct = resolveBoundString(node.props.label ?? node.props.text, model).trim();
  if (direct) return direct;
  return childNodes(node, byId)
    .map((child) => resolveBoundString(child.props.text, model).trim())
    .join(" ")
    .trim();
}

export function actionNameOf(node: A2UiComponentNode): string {
  const action = node.props.action;
  return action && typeof action === "object" ? resolveA2UiActionName(action) : "";
}

function isRefused(surface: A2UiSurfaceDocument): boolean {
  const byId = componentIndex(surface);
  const model = surface.dataModel;
  return surface.components.some((node) => {
    if (node.component === "Button") {
      const action = actionNameOf(node);
      return (
        isBlockedButtonLabel(buttonLabelOf(node, byId, model)) ||
        (action !== "" && !REPLY_ACTIONS.has(action))
      );
    }
    if (node.component === "TextField") {
      return asksForSecret(
        ...["label", "placeholder", "name", "variant"].map((key) =>
          resolveBoundString(node.props[key], model),
        ),
      );
    }
    return (
      node.component === "Text" && mimicsAuthorityTitle(resolveBoundString(node.props.text, model))
    );
  });
}

function textOf(surface: A2UiSurfaceDocument): string {
  return surface.components
    .flatMap((node) =>
      TEXT_PROPS.map((key) => resolveBoundString(node.props[key], surface.dataModel).trim()),
    )
    .filter(Boolean)
    .join("\n");
}

function legacyWouldDrop(surface: A2UiSurfaceDocument, kind: string): boolean {
  const replyButton = surface.components.some(
    (node) => node.component === "Button" && actionNameOf(node) !== "toggle.submit",
  );
  if (kind === "toggle_group") return replyButton;
  if (kind !== "preview_card") return false;
  return replyButton || surface.components.filter((node) => MEDIA.has(node.component)).length > 1;
}

export function resolveA2UiCardView(raw: unknown): A2UiCardView | null {
  const surface = extractA2UiSurface(raw);
  if (!surface || surface.components.length === 0) return null;
  const result = validateAndClassifyA2UiSurface(raw);
  if (result.ok && !legacyWouldDrop(surface, result.block.kind)) return null;
  if ((!result.ok && REFUSED_CODES.has(result.code)) || isRefused(surface)) {
    return { kind: "refused_card" };
  }
  if (result.ok || result.code === "invalid_composition") {
    return { kind: "composable_card", surface };
  }
  if (result.code === "unknown_component") {
    return { kind: "text_only_card", text: textOf(surface) || result.fallbackText };
  }
  return null;
}
