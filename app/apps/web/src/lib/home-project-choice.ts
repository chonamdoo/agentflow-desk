import {
  A2UiActionPayloadSchema,
  type A2UiComponentNode,
  isA2UiPathBinding,
  normalizeA2UiComponentNode,
  redactAndCount,
  resolveA2UiActionContext,
  resolveA2UiActionName,
  resolveBoundBoolean,
  resolveBoundString,
  setJsonPointer,
} from "@codeden/contracts";
import type { HomeProjectCandidate, HomeProjectChoiceSurface } from "./api/feature-apis";

export const CHOICE_SURFACE_CATALOG_ID = "agentflow.a2ui.v1";
export const CHOICE_SURFACE_SELECTED_PATH = "/selectedChoice";
export const CHOICE_SURFACE_TEMPLATE_IDS = [
  "root",
  "col",
  "title",
  "list",
  "unv_head",
  "unv_list",
  "rec",
  "confirm",
] as const;

const HOME_CHOICE_OPTION_ID_RE = /^cand_(0|[1-9]\d*)$/;
const ROOT_COLUMN_CHILDREN = ["title", "list", "unv_head", "unv_list", "rec", "confirm"] as const;

export interface IndexedChoiceSurface {
  readonly nodes: ReadonlyMap<string, A2UiComponentNode>;
  readonly dataModel: Record<string, unknown>;
}

export interface ResolvedHomeProjectChoiceSurface {
  readonly surface: HomeProjectChoiceSurface;
  readonly indexed: IndexedChoiceSurface;
  readonly candidatesByOptionId: ReadonlyMap<string, HomeProjectCandidate>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isHiddenCodePoint(cp: number): boolean {
  return (
    cp <= 0x1f ||
    (cp >= 0x7f && cp <= 0x9f) ||
    cp === 0x061c ||
    (cp >= 0x200b && cp <= 0x200f) ||
    (cp >= 0x2028 && cp <= 0x202e) ||
    cp === 0x2060 ||
    (cp >= 0x2066 && cp <= 0x2069) ||
    cp === 0xfeff ||
    (cp >= 0xe0000 && cp <= 0xe007f)
  );
}

function cleanSurfaceText(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  let out = "";
  for (const ch of raw) {
    const cp = ch.codePointAt(0);
    if (cp !== undefined && !isHiddenCodePoint(cp)) out += ch;
  }
  const trimmed = out.trim();
  if (!trimmed || redactAndCount(trimmed).count > 0) return null;
  return trimmed;
}

function sameStrings(actual: readonly string[] | undefined, expected: readonly string[]): boolean {
  if (!actual || actual.length !== expected.length) return false;
  for (let i = 0; i < expected.length; i += 1) {
    if (actual[i] !== expected[i]) return false;
  }
  return true;
}

export function indexChoiceSurface(
  rawSurface: unknown,
  strict = false,
): IndexedChoiceSurface | null {
  if (
    !isRecord(rawSurface) ||
    rawSurface.catalogId !== CHOICE_SURFACE_CATALOG_ID ||
    !Array.isArray(rawSurface.components)
  ) {
    return null;
  }
  if (strict && (rawSurface.root !== "root" || !isRecord(rawSurface.dataModel))) {
    return null;
  }
  const nodes = new Map<string, A2UiComponentNode>();
  for (const rawNode of rawSurface.components) {
    const node = normalizeA2UiComponentNode(rawNode);
    if (strict) {
      if (
        !isRecord(rawNode) ||
        !node ||
        rawNode.id !== node.id ||
        rawNode.component !== node.component ||
        nodes.has(node.id)
      ) {
        return null;
      }
      if (
        rawNode.child !== undefined &&
        (typeof rawNode.child !== "string" || rawNode.child !== node.child)
      ) {
        return null;
      }
      if (
        rawNode.children !== undefined &&
        (!Array.isArray(rawNode.children) ||
          rawNode.children.length !== (node.children?.length ?? 0) ||
          rawNode.children.some((entry) => typeof entry !== "string" || entry !== entry.trim()))
      ) {
        return null;
      }
    }
    if (node) nodes.set(node.id, node);
  }
  if (!CHOICE_SURFACE_TEMPLATE_IDS.every((id) => nodes.has(id))) return null;
  return {
    nodes,
    dataModel: isRecord(rawSurface.dataModel) ? rawSurface.dataModel : {},
  };
}

export function resolveHomeProjectChoiceSurface(
  rawSurface: unknown,
  candidates: readonly HomeProjectCandidate[],
): ResolvedHomeProjectChoiceSurface | null {
  if (candidates.length === 0) return null;
  const indexed = indexChoiceSurface(rawSurface, true);
  if (!indexed) return null;

  const { nodes, dataModel } = indexed;
  if (dataModel.selectedChoice !== "") return null;

  const root = nodes.get("root");
  const col = nodes.get("col");
  const titleNode = nodes.get("title");
  const list = nodes.get("list");
  const unvHead = nodes.get("unv_head");
  const unvList = nodes.get("unv_list");
  const rec = nodes.get("rec");
  const confirm = nodes.get("confirm");
  if (
    root?.component !== "Card" ||
    root.child !== "col" ||
    col?.component !== "Column" ||
    !sameStrings(col.children, ROOT_COLUMN_CHILDREN) ||
    titleNode?.component !== "Text" ||
    resolveBoundString(titleNode.props.text, dataModel).trim().length === 0 ||
    list?.component !== "List" ||
    unvHead?.component !== "Text" ||
    unvList?.component !== "Text" ||
    rec?.component !== "Text" ||
    confirm?.component !== "Button"
  ) {
    return null;
  }

  const rowIds = list.children;
  if (!Array.isArray(rowIds) || rowIds.length !== candidates.length) return null;

  const seenTargets = new Set<string>();
  const nameCounts = new Map<string, number>();
  const nameIdCounts = new Map<string, number>();
  const cleaned: {
    readonly candidate: HomeProjectCandidate;
    readonly title: string;
    readonly projectId: string;
    readonly targetEpoch: string;
    readonly lowered: string;
  }[] = [];

  for (const candidate of candidates) {
    if (!isRecord(candidate)) return null;
    const projectId = cleanSurfaceText(candidate.projectId);
    const title = cleanSurfaceText(candidate.projectName);
    const targetEpoch = cleanSurfaceText(candidate.targetEpoch);
    if (
      !projectId ||
      !title ||
      !targetEpoch ||
      projectId !== candidate.projectId.trim() ||
      targetEpoch !== candidate.targetEpoch.trim()
    ) {
      return null;
    }
    const targetKey = `${projectId}\0${targetEpoch}`;
    if (seenTargets.has(targetKey)) return null;
    seenTargets.add(targetKey);
    const lowered = title.toLowerCase();
    nameCounts.set(lowered, (nameCounts.get(lowered) ?? 0) + 1);
    const nameIdKey = `${lowered}\0${projectId}`;
    nameIdCounts.set(nameIdKey, (nameIdCounts.get(nameIdKey) ?? 0) + 1);
    cleaned.push({
      candidate: Object.freeze({
        projectId,
        projectName: candidate.projectName.trim(),
        targetEpoch,
      }),
      title,
      projectId,
      targetEpoch,
      lowered,
    });
  }

  const seenLabels = new Set<string>();
  const expected: {
    readonly candidate: HomeProjectCandidate;
    readonly title: string;
    readonly subtitle: string;
  }[] = [];

  for (const item of cleaned) {
    const subtitle =
      (nameCounts.get(item.lowered) ?? 0) > 1
        ? (nameIdCounts.get(`${item.lowered}\0${item.projectId}`) ?? 0) > 1
          ? `${item.projectId} · ${item.targetEpoch}`
          : item.projectId
        : "";
    const labelKey = `${item.lowered}\0${subtitle}`;
    if (seenLabels.has(labelKey)) return null;
    seenLabels.add(labelKey);
    expected.push({ candidate: item.candidate, title: item.title, subtitle });
  }

  if (
    resolveBoundBoolean(
      confirm.props.enabled,
      setJsonPointer(dataModel, CHOICE_SURFACE_SELECTED_PATH, ""),
    ) ||
    !resolveBoundBoolean(
      confirm.props.enabled,
      setJsonPointer(dataModel, CHOICE_SURFACE_SELECTED_PATH, rowIds[0] ?? ""),
    )
  ) {
    return null;
  }
  const parsedAction = A2UiActionPayloadSchema.safeParse(confirm.props.action);
  if (!parsedAction.success || resolveA2UiActionName(parsedAction.data) !== "choice.submit") {
    return null;
  }
  const selectedCtx = resolveA2UiActionContext(parsedAction.data).selected;
  if (!isA2UiPathBinding(selectedCtx) || selectedCtx["@path"] !== CHOICE_SURFACE_SELECTED_PATH) {
    return null;
  }

  const candidatesByOptionId = new Map<string, HomeProjectCandidate>();
  let expectedNodeCount = CHOICE_SURFACE_TEMPLATE_IDS.length;

  for (const rowId of rowIds) {
    const match = HOME_CHOICE_OPTION_ID_RE.exec(rowId);
    if (!match) return null;
    const index = Number(match[1]);
    const spec = Number.isSafeInteger(index) ? expected[index] : undefined;
    if (!spec || candidatesByOptionId.has(rowId)) return null;

    const columnId = `c_${rowId}`;
    const pickerId = `pick_${rowId}`;
    const titleId = `t_${rowId}`;
    const subtitleId = `s_${rowId}`;
    const row = nodes.get(rowId);
    const column = nodes.get(columnId);
    const pick = nodes.get(pickerId);
    const optionTitle = nodes.get(titleId);
    if (
      row?.component !== "Row" ||
      !sameStrings(row.children, [columnId, pickerId]) ||
      pick?.component !== "ChoicePicker" ||
      pick.props.optionId !== rowId ||
      !isA2UiPathBinding(pick.props.value) ||
      pick.props.value["@path"] !== CHOICE_SURFACE_SELECTED_PATH ||
      column?.component !== "Column" ||
      optionTitle?.component !== "Text" ||
      resolveBoundString(optionTitle.props.text, dataModel) !== spec.title
    ) {
      return null;
    }
    if (spec.subtitle) {
      const optionSub = nodes.get(subtitleId);
      if (
        !sameStrings(column.children, [titleId, subtitleId]) ||
        optionSub?.component !== "Text" ||
        resolveBoundString(optionSub.props.text, dataModel) !== spec.subtitle
      ) {
        return null;
      }
      expectedNodeCount += 5;
    } else {
      if (!sameStrings(column.children, [titleId]) || nodes.has(subtitleId)) {
        return null;
      }
      expectedNodeCount += 4;
    }
    candidatesByOptionId.set(rowId, spec.candidate);
  }

  if (nodes.size !== expectedNodeCount || candidatesByOptionId.size !== expected.length) {
    return null;
  }

  return {
    surface: rawSurface as HomeProjectChoiceSurface,
    indexed,
    candidatesByOptionId,
  };
}
