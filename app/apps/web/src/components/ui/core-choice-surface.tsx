import { resolveBoundBoolean, resolveBoundString, setJsonPointer } from "@codeden/contracts";
import { useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  type CardEvidence,
  claimsEvidenceOf,
  cleanText,
  DecisionCardHeader,
  DecisionGroundingSkipped,
  DecisionRecommendationBadge,
  DecisionUnverifiedSection,
  EMPTY_OPTION_CLAIMS,
  type EvidenceItem,
  EvidenceList,
  findGenUiDecisionContainer,
  groundingSkippedOf,
  type OptionClaims,
  resolveGenUiChoiceDecision,
} from "@/components/ui/decision-card";
import { GenUiFrame } from "@/components/ui/genui";
import {
  CHOICE_SURFACE_SELECTED_PATH,
  type IndexedChoiceSurface,
  indexChoiceSurface,
} from "@/lib/home-project-choice";
import { cn } from "@/lib/utils";

type Rec = Record<string, unknown>;

const EMPTY_BLOCK: Rec = {};
const CLAIM_FIELDS = [
  ["impact", "영향 범위"],
  ["pros", "장점"],
  ["cons", "단점"],
] as const;

const isRec = (value: unknown): value is Rec =>
  Boolean(value) && typeof value === "object" && !Array.isArray(value);
const text = (value: unknown): string => (typeof value === "string" ? value.trim() : "");
const optionIdOf = (raw: Rec): string => cleanText(typeof raw.id === "string" ? raw.id : undefined);

interface ChoiceOptionView {
  readonly id: string;
  readonly title: string;
  readonly subtitle: string;
  readonly lines: readonly string[];
  readonly chips: readonly EvidenceItem[];
}

interface ChoiceView {
  readonly title: string;
  readonly options: readonly ChoiceOptionView[];
  readonly heading: string;
  readonly recommendation: string;
  readonly unverifiedFallback: string;
  readonly confirmLabel: string;
  readonly confirmEnabled: boolean;
}

interface Decision {
  readonly container: Rec | null;
  readonly evidence: CardEvidence;
  readonly claimsById: ReadonlyMap<string, OptionClaims>;
  readonly labelsById: ReadonlyMap<string, string>;
  readonly skipped: number;
}

function optionDisplayName(raw: Rec): string {
  return text(raw.title) || text(raw.label) || optionIdOf(raw);
}

function optionSubtitle(raw: Rec): string {
  return text(raw.subtitle) || text(raw.detail);
}

function readDecision(block: Rec): Decision {
  const container = findGenUiDecisionContainer(block, true);
  const rawOptions = container
    ? [container.options, container.items].find(Array.isArray)?.filter(isRec)
    : undefined;
  const options = rawOptions ?? [];
  const resolved = resolveGenUiChoiceDecision(
    options.map((option) => ({ id: optionIdOf(option) })),
    container,
  );
  const claimsById = new Map<string, OptionClaims>();
  const labelsById = new Map<string, string>();
  options.forEach((option, index) => {
    const id = optionIdOf(option);
    claimsById.set(id, resolved.claimsByItemIndex[index] ?? EMPTY_OPTION_CLAIMS);
    labelsById.set(id, optionDisplayName(option));
  });
  return {
    container,
    evidence: resolved.evidence,
    claimsById,
    labelsById,
    skipped: groundingSkippedOf(container),
  };
}

export function hasChoiceOptions(block: Rec): boolean {
  const container = findGenUiDecisionContainer(block, true);
  const options = container
    ? [container.options, container.items].find(Array.isArray)?.filter(isRec)
    : undefined;
  return (options?.filter((option) => optionIdOf(option) !== "").length ?? 0) > 0;
}

function claimLines(claims: OptionClaims): string[] {
  return CLAIM_FIELDS.flatMap(([field, label]) =>
    claims[field].map((claim) => `${label}: ${claim.text}`),
  );
}

function viewFromBlock(block: Rec, decision: Decision, selected: string): ChoiceView {
  const options = decision.container
    ? ([decision.container.options, decision.container.items].find(Array.isArray) ?? []).filter(
        isRec,
      )
    : [];
  return {
    title: text(block.title) || text(decision.container?.title),
    options: options
      .filter((option) => optionIdOf(option) !== "")
      .map((option) => {
        const id = optionIdOf(option);
        const claims = decision.claimsById.get(id) ?? EMPTY_OPTION_CLAIMS;
        return {
          id,
          title: optionDisplayName(option),
          subtitle: optionSubtitle(option),
          lines: claimLines(claims),
          chips: claimsEvidenceOf(claims),
        };
      }),
    heading: decision.evidence.unverified.length > 0 ? "[미확인]" : "",
    recommendation: "",
    unverifiedFallback: "",
    confirmLabel: "선택",
    confirmEnabled: selected.length > 0,
  };
}

function viewFromSurface(
  indexed: IndexedChoiceSurface,
  decision: Decision,
  selected: string,
  strict: boolean,
): { readonly view: ChoiceView; readonly dataModel: Rec } | null {
  const { nodes } = indexed;
  const dataModel = setJsonPointer(indexed.dataModel, CHOICE_SURFACE_SELECTED_PATH, selected);
  const read = (id: string): string => resolveBoundString(nodes.get(id)?.props.text, dataModel);
  const confirm = nodes.get("confirm");
  const list = nodes.get("list");
  const options: ChoiceOptionView[] = [];
  for (const rowId of list?.children ?? []) {
    const row = nodes.get(rowId);
    const pick = nodes.get(`pick_${rowId}`);
    const column = nodes.get(`c_${rowId}`);
    const optionId = typeof pick?.props.optionId === "string" ? pick.props.optionId : "";
    if (!row || !pick || !column || !optionId || (strict && optionId !== rowId)) return null;
    const lines = (column.children ?? [])
      .filter((id) => id.startsWith(`cl_${rowId}_`))
      .map((id) => read(id))
      .filter((line) => line.length > 0);
    const claims = decision.claimsById.get(optionId) ?? EMPTY_OPTION_CLAIMS;
    options.push({
      id: optionId,
      title: read(`t_${rowId}`) || optionId,
      subtitle: nodes.has(`s_${rowId}`) ? read(`s_${rowId}`) : "",
      lines,
      chips: claimsEvidenceOf(claims),
    });
  }
  return {
    dataModel,
    view: {
      title: read("title"),
      options,
      heading: read("unv_head"),
      recommendation: read("rec"),
      unverifiedFallback: read("unv_list"),
      confirmLabel: text(confirm?.props.label) || "선택",
      confirmEnabled: resolveBoundBoolean(confirm?.props.enabled, dataModel),
    },
  };
}

interface CoreChoiceSurfaceBaseProps {
  selectable: boolean;
  pending: boolean;
  submitted: boolean;
  error: boolean;
}

export type CoreChoiceSurfaceProps = CoreChoiceSurfaceBaseProps &
  (
    | {
        block: Rec;
        surface?: Rec;
        indexedSurface?: never;
        onConfirm: (replyText: string) => void;
        onWriteOwn?: () => void;
        onConfirmOptionId?: never;
        strictSurface?: never;
      }
    | {
        block?: never;
        surface?: never;
        indexedSurface: IndexedChoiceSurface;
        onConfirmOptionId: (optionId: string) => void;
        strictSurface: true;
        onConfirm?: never;
        onWriteOwn?: never;
      }
  );

export function CoreChoiceSurface(props: CoreChoiceSurfaceProps) {
  const { selectable, pending, submitted, error } = props;
  const strict = Boolean(props.strictSurface);
  const block = props.strictSurface ? EMPTY_BLOCK : props.block;
  const surface = props.strictSurface ? undefined : props.surface;
  const indexedSurface = props.strictSurface ? props.indexedSurface : undefined;
  const [selected, setSelected] = useState("");
  const decision = useMemo(() => readDecision(block), [block]);
  const indexed = useMemo(
    () => indexedSurface ?? (surface ? indexChoiceSurface(surface, false) : null),
    [indexedSurface, surface],
  );
  const fromSurface = indexed ? viewFromSurface(indexed, decision, selected, strict) : null;
  if (strict && (!fromSurface || fromSurface.view.options.length === 0)) {
    return null;
  }
  const view = fromSurface?.view ?? viewFromBlock(block, decision, selected);
  const evidence = decision.evidence;
  const headerEvidence: CardEvidence = {
    unverified: [],
    unverifiedOverflow: 0,
    ...(evidence.triangulation ? { triangulation: evidence.triangulation } : {}),
    ...(!fromSurface && evidence.recommendation ? { recommendation: evidence.recommendation } : {}),
  };
  const chosen = view.options.find((option) => option.id === selected);
  const canPick = selectable && !pending && !submitted;
  const showUnverified = view.heading.length > 0;
  return (
    <GenUiFrame
      agentName="에이전트"
      data-genui-kind="choice_list"
      data-readonly={!selectable ? "true" : undefined}
      className="min-w-0 max-w-full"
    >
      <div data-slot="genui-choice-list" className="flex min-w-0 flex-col gap-1.5">
        {view.title && <p className="mb-1.5 break-words t-ui text-fg">{view.title}</p>}
        <DecisionCardHeader
          evidence={headerEvidence}
          optionLabelsById={decision.labelsById}
          showProvenance={decision.container !== null}
        />
        {view.options.map((option) => {
          const active = option.id === selected;
          const recommended = evidence.recommendation?.optionId === option.id;
          return (
            <div
              key={option.id}
              data-option-id={option.id}
              data-slot="genui-choice-item"
              className="flex min-w-0 flex-col gap-1.5"
            >
              <Button
                type="button"
                variant="ghost"
                aria-pressed={active}
                disabled={!canPick}
                onClick={() => setSelected(option.id)}
                className={cn(
                  "h-auto w-full min-w-0 cursor-pointer justify-start gap-[var(--s2_5u)] rounded-[var(--r-md)] border-0 px-[var(--s3u)] py-[var(--s2u)] text-left font-normal whitespace-normal transition-colors disabled:cursor-default",
                  active
                    ? "bg-s2 shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--genui-hue,var(--agent-2))_50%,transparent)]"
                    : "bg-transparent hover:bg-s2/60",
                )}
              >
                <span className="grid min-w-0 flex-1 gap-[var(--s0_5u)]">
                  <span className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                    <span className="min-w-0 break-words t-2xs text-fg">{option.title}</span>
                    {recommended && <DecisionRecommendationBadge />}
                  </span>
                  {option.subtitle && (
                    <span className="break-words t-3xs text-fg4">{option.subtitle}</span>
                  )}
                </span>
              </Button>
              {(option.lines.length > 0 || option.chips.length > 0) && (
                <div className="flex min-w-0 flex-col gap-[var(--s1u)] pl-[var(--s3u)]">
                  {option.lines.map((line) => (
                    <p key={line} className="m-0 break-words t-ui text-fg2">
                      {line}
                    </p>
                  ))}
                  <EvidenceList items={option.chips} />
                </div>
              )}
            </div>
          );
        })}
        {view.recommendation && (
          <div className="flex min-w-0 flex-col gap-[var(--s1u)]">
            <p className="m-0 break-words t-ui text-fg2">{view.recommendation}</p>
            {evidence.recommendation && <EvidenceList items={evidence.recommendation.evidence} />}
          </div>
        )}
        {showUnverified &&
          (evidence.unverified.length > 0 || evidence.unverifiedOverflow > 0 ? (
            <DecisionUnverifiedSection
              heading={view.heading}
              items={evidence.unverified}
              overflow={evidence.unverifiedOverflow}
              optionLabelsById={decision.labelsById}
            />
          ) : (
            <div data-slot="decision-unverified" className="flex flex-col gap-1.5">
              <span className="t-2xs font-semibold text-fg3">{view.heading}</span>
              {view.unverifiedFallback && (
                <p className="m-0 whitespace-pre-line break-words t-ui text-fg2">
                  {view.unverifiedFallback}
                </p>
              )}
            </div>
          ))}
        <DecisionGroundingSkipped count={decision.skipped} />
        {view.options.length > 0 && (
          <div className="flex min-w-0 flex-wrap items-center gap-[var(--s2u)] pt-[var(--s1u)]">
            <Button
              type="button"
              variant="action"
              size="sm"
              data-slot="genui-choice-confirm"
              disabled={!view.confirmEnabled || !chosen || !canPick}
              onClick={() => {
                if (!chosen) return;
                if (props.strictSurface) {
                  props.onConfirmOptionId(chosen.id);
                  return;
                }
                props.onConfirm(chosen.title);
              }}
            >
              {view.confirmLabel}
            </Button>
            {props.onWriteOwn && canPick && (
              <Button type="button" variant="ghost" size="sm" onClick={props.onWriteOwn}>
                직접 쓸게요
              </Button>
            )}
            {pending && <span className="t-3xs text-fg3">전송 중…</span>}
            {submitted && <span className="t-3xs text-fg3">전송됨</span>}
            {error && !pending && !submitted && (
              <span role="alert" className="t-3xs text-status-failed">
                전송하지 못했습니다. 다시 선택해 주세요.
              </span>
            )}
          </div>
        )}
      </div>
    </GenUiFrame>
  );
}
