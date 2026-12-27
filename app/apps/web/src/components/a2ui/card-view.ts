import {
  A2UI_ALLOWED_MODEL_REPLY_ACTIONS,
  type A2UiComponentNode,
  type A2UiSurfaceDocument,
  extractA2UiButtonTexts,
  extractA2UiSurface,
  hasA2UiScriptInjection,
  hasForgedA2UiTrustField,
  isBlockedA2UiButtonLabel,
  isForbiddenA2UiComponentName,
  isPrivilegedA2UiActionName,
  isRejectedA2UiCatalogComponent,
  mimicsAuthorityTitle,
  nodeAsksForSecret,
  resolveA2UiActionName,
  resolveBoundString,
  validateAndClassifyA2UiSurface,
} from "@codeden/contracts";

export type A2UiCardView =
  | { readonly kind: "composable_card"; readonly surface: A2UiSurfaceDocument }
  | { readonly kind: "refused_card" }
  | { readonly kind: "text_only_card"; readonly text: string };

const REPLY_ACTIONS = new Set<string>(A2UI_ALLOWED_MODEL_REPLY_ACTIONS);
const REFUSED_CODES = new Set([
  "rejected_catalog_component",
  "authority_mimicry",
  "privileged_action_forbidden",
  "forged_trust_field",
  "secret_field_forbidden",
  "script_injection_rejected",
]);
const MEDIA = new Set(["Image", "Video", "AudioPlayer"]);
const TEXT_PROPS = ["title", "text", "label", "content", "description", "value"];

export function isBlockedButtonLabel(label: string): boolean {
  return isBlockedA2UiButtonLabel(label);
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
  const { direct, nested } = extractA2UiButtonTexts(node, byId, model);
  if (direct) return direct;
  return nested.join(" ").trim();
}

function actionNameOf(node: A2UiComponentNode): string {
  const action = node.props.action;
  if (typeof action === "string") return action.trim();
  return action && typeof action === "object" ? resolveA2UiActionName(action) : "";
}

function isRefused(surface: A2UiSurfaceDocument): boolean {
  const byId = componentIndex(surface);
  const model = surface.dataModel;
  if (hasForgedA2UiTrustField(model) || hasA2UiScriptInjection(model)) return true;
  return surface.components.some((node) => {
    if (
      isRejectedA2UiCatalogComponent(node.component) ||
      isForbiddenA2UiComponentName(node.component)
    ) {
      return true;
    }
    if (hasForgedA2UiTrustField(node.props) || hasA2UiScriptInjection(node.props)) return true;
    if (nodeAsksForSecret(node, model)) return true;
    if (node.component === "Button") {
      const { direct, nested } = extractA2UiButtonTexts(node, byId, model);
      const joinedNested = nested.join(" ").trim();
      const combined = [direct, joinedNested].filter(Boolean).join(" ").trim();
      const action = actionNameOf(node);
      return (
        (direct !== "" && isBlockedButtonLabel(direct)) ||
        nested.some((entry) => isBlockedButtonLabel(entry)) ||
        (joinedNested !== "" && isBlockedButtonLabel(joinedNested)) ||
        (combined !== "" && isBlockedButtonLabel(combined)) ||
        (action !== "" && (!REPLY_ACTIONS.has(action) || isPrivilegedA2UiActionName(action)))
      );
    }
    return (
      node.component === "Text" &&
      ["text", "title", "label"].some((key) =>
        mimicsAuthorityTitle(resolveBoundString(node.props[key], model)),
      )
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
  const replyButton = surface.components.some((node) => node.component === "Button");
  if (kind === "toggle_group") return replyButton;
  if (kind !== "preview_card") return false;
  return replyButton || surface.components.filter((node) => MEDIA.has(node.component)).length > 1;
}

export function resolveA2UiCardView(raw: unknown): A2UiCardView | null {
  if (hasForgedA2UiTrustField(raw) || hasA2UiScriptInjection(raw)) {
    return { kind: "refused_card" };
  }
  const surface = extractA2UiSurface(raw);
  if (!surface || surface.components.length === 0) return null;
  const result = validateAndClassifyA2UiSurface(raw);
  if ((!result.ok && REFUSED_CODES.has(result.code)) || isRefused(surface)) {
    return { kind: "refused_card" };
  }
  if (result.ok && !legacyWouldDrop(surface, result.block.kind)) return null;
  if (result.ok || result.code === "invalid_composition") {
    return { kind: "composable_card", surface };
  }
  if (result.code === "unknown_component") {
    return { kind: "text_only_card", text: textOf(surface) || result.fallbackText };
  }
  return null;
}
