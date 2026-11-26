import {
  MAX_WALKTHROUGH_VISIBLE_NODES,
  type WalkthroughGraph,
  type WalkthroughNode,
} from "@codeden/contracts/bots";
import { useEffect, useMemo, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { AF_BTN_SECONDARY, AF_SURFACE_CARD, TONE_VARS, tonePillStyle } from "../bot-design-tokens";

export interface WalkthroughSvgGraphProps {
  graph: WalkthroughGraph;
  selectedNodeId: string | null;
  onSelectNode: (nodeId: string | null) => void;
  collapsibleWhenSingleNode?: boolean;
  showGuideAndDetail?: boolean;
}

interface PositionedNode {
  node: WalkthroughNode;
  x: number;
  y: number;
}

const NODE_WIDTH = 176;
const NODE_HEIGHT = 46;
const LAYER_GAP_X = 214;
const ROW_GAP_Y = 64;
const PADDING_X = 20;
const PADDING_Y = 20;

const KIND_ACCENT: Record<WalkthroughNode["kind"], string> = {
  entry: TONE_VARS.running,
  module: TONE_VARS.done,
  store: TONE_VARS.sealed,
  guard: TONE_VARS.failed,
  ui: TONE_VARS.needs,
  test: TONE_VARS.idle,
};

const KIND_LABEL_KEYS: Record<
  WalkthroughNode["kind"],
  | "bots.walkthrough.kind.entry"
  | "bots.walkthrough.kind.guard"
  | "bots.walkthrough.kind.module"
  | "bots.walkthrough.kind.store"
  | "bots.walkthrough.kind.ui"
  | "bots.walkthrough.kind.test"
> = {
  entry: "bots.walkthrough.kind.entry",
  guard: "bots.walkthrough.kind.guard",
  module: "bots.walkthrough.kind.module",
  store: "bots.walkthrough.kind.store",
  ui: "bots.walkthrough.kind.ui",
  test: "bots.walkthrough.kind.test",
};

const PIPELINE_STAGES = [
  { kind: "entry", hintKey: "bots.walkthrough.stage.entry.hint" },
  { kind: "guard", hintKey: "bots.walkthrough.stage.guard.hint" },
  { kind: "module", hintKey: "bots.walkthrough.stage.module.hint" },
  { kind: "store", hintKey: "bots.walkthrough.stage.store.hint" },
  { kind: "ui", hintKey: "bots.walkthrough.stage.ui.hint" },
] as const;

export function WalkthroughSvgGraph({
  graph,
  selectedNodeId,
  onSelectNode,
  collapsibleWhenSingleNode = false,
  showGuideAndDetail = false,
}: WalkthroughSvgGraphProps) {
  const { t } = useI18n();
  const isSingleNodeIdle = collapsibleWhenSingleNode && graph.totalNodeCount <= 1;
  const [expanded, setExpanded] = useState(!isSingleNodeIdle);

  useEffect(() => {
    if (!isSingleNodeIdle || selectedNodeId !== null) {
      setExpanded(true);
    }
  }, [isSingleNodeIdle, selectedNodeId]);

  const layout = useMemo(() => {
    const visibleNodes = graph.nodes.slice(0, MAX_WALKTHROUGH_VISIBLE_NODES);
    const layerBuckets = new Map<number, WalkthroughNode[]>();
    for (const node of visibleNodes) {
      const bucket = layerBuckets.get(node.layer);
      if (bucket) {
        bucket.push(node);
      } else {
        layerBuckets.set(node.layer, [node]);
      }
    }

    const sortedLayers = Array.from(layerBuckets.keys()).sort((a, b) => a - b);
    const positioned: PositionedNode[] = [];
    const byId = new Map<string, PositionedNode>();
    let maxRows = 1;

    sortedLayers.forEach((layer, colIdx) => {
      const nodesInLayer = layerBuckets.get(layer) ?? [];
      if (nodesInLayer.length > maxRows) {
        maxRows = nodesInLayer.length;
      }
      nodesInLayer.forEach((node, rowIdx) => {
        const entry: PositionedNode = {
          node,
          x: PADDING_X + colIdx * LAYER_GAP_X,
          y: PADDING_Y + rowIdx * ROW_GAP_Y,
        };
        positioned.push(entry);
        byId.set(node.nodeId, entry);
      });
    });

    const visibleEdges = graph.edges.filter((edge) => byId.has(edge.from) && byId.has(edge.to));
    const width = Math.max(360, PADDING_X * 2 + Math.max(1, sortedLayers.length) * LAYER_GAP_X);
    const height = Math.max(112, PADDING_Y * 2 + maxRows * ROW_GAP_Y);

    return { positioned, byId, visibleEdges, width, height };
  }, [graph]);

  const hiddenCount = Math.max(0, graph.totalNodeCount - layout.positioned.length);

  const kindCounts = useMemo(() => {
    const counts = new Map<WalkthroughNode["kind"], number>();
    for (const node of graph.nodes) {
      counts.set(node.kind, (counts.get(node.kind) ?? 0) + 1);
    }
    return counts;
  }, [graph.nodes]);

  const selectedNode = useMemo(
    () =>
      selectedNodeId ? (graph.nodes.find((node) => node.nodeId === selectedNodeId) ?? null) : null,
    [graph.nodes, selectedNodeId],
  );

  const stageLegendBlock = showGuideAndDetail ? (
    <div
      data-testid="walkthrough-stage-legend"
      className="mt-2.5 grid grid-cols-2 gap-2 md:grid-cols-5"
    >
      {PIPELINE_STAGES.map((stage) => {
        const count = kindCounts.get(stage.kind) ?? 0;
        const active = count > 0;
        return (
          <div
            key={stage.kind}
            className="flex flex-col gap-0.5 rounded-[10px] border px-2.5 py-2 text-[11px]"
            style={{
              borderColor: active ? KIND_ACCENT[stage.kind] : "var(--line, var(--border))",
              background: active ? "var(--s2, var(--secondary))" : "var(--sunk, var(--panel))",
              opacity: active ? 1 : 0.72,
            }}
          >
            <div className="flex items-center justify-between gap-1.5">
              <span className="flex items-center gap-1.5 font-semibold text-foreground">
                <span
                  aria-hidden="true"
                  className="size-2 shrink-0 rounded-full"
                  style={{ backgroundColor: KIND_ACCENT[stage.kind] }}
                />
                <span>{t(KIND_LABEL_KEYS[stage.kind])}</span>
              </span>
              <span className="font-mono text-[10px] text-muted-foreground">
                {active
                  ? t("bots.walkthrough.activeCount", { count })
                  : t("bots.walkthrough.stageEmpty")}
              </span>
            </div>
            <span className="text-[10.5px] text-muted-foreground">{t(stage.hintKey)}</span>
          </div>
        );
      })}
    </div>
  ) : null;

  const selectedDetailBlock =
    showGuideAndDetail && selectedNode ? (
      <div
        data-testid="walkthrough-selected-detail"
        className="mt-2.5 flex flex-col gap-1.5 rounded-[10px] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] p-3 text-xs"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-semibold text-foreground">{selectedNode.label}</span>
            <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-0.5 font-mono text-[10px] text-muted-foreground">
              {t(KIND_LABEL_KEYS[selectedNode.kind])}
            </span>
          </div>
          <span
            className="font-mono text-[10.5px]"
            style={{
              color:
                selectedNode.kind === "guard" || selectedNode.kind === "ui"
                  ? "var(--fg, var(--foreground))"
                  : TONE_VARS.done,
            }}
          >
            {selectedNode.kind === "guard" || selectedNode.kind === "ui"
              ? t("bots.walkthrough.gateHelp.human")
              : t("bots.walkthrough.gateHelp.auto")}
          </span>
        </div>
        {selectedNode.summary ? (
          <p className="text-[11.5px] text-muted-foreground">{selectedNode.summary}</p>
        ) : null}
        {selectedNode.filePaths.length > 0 ? (
          <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
            <span>{t("bots.walkthrough.filesLabel")}:</span>
            {selectedNode.filePaths.map((filePath) => (
              <code
                key={filePath}
                className="rounded bg-[var(--sunk,var(--panel))] px-1.5 py-0.5 font-mono text-[10.5px] text-foreground"
              >
                {filePath}
              </code>
            ))}
          </div>
        ) : null}
      </div>
    ) : null;

  const svgCanvas = (
    <div className="overflow-x-auto rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-1">
      <svg
        role="img"
        aria-label="Walkthrough architecture DAG"
        width={layout.width}
        height={layout.height}
        viewBox={`0 0 ${layout.width} ${layout.height}`}
        data-testid="walkthrough-svg"
      >
        {layout.visibleEdges.map((edge) => {
          const fromPos = layout.byId.get(edge.from);
          const toPos = layout.byId.get(edge.to);
          if (!fromPos || !toPos) {
            return null;
          }
          const highlighted =
            selectedNodeId !== null && (edge.from === selectedNodeId || edge.to === selectedNodeId);
          return (
            <line
              key={`${edge.from}->${edge.to}:${edge.relation}`}
              x1={fromPos.x + NODE_WIDTH}
              y1={fromPos.y + NODE_HEIGHT / 2}
              x2={toPos.x}
              y2={toPos.y + NODE_HEIGHT / 2}
              stroke={highlighted ? TONE_VARS.running : "var(--fg4, var(--muted-foreground))"}
              strokeWidth={highlighted ? 2.25 : 1.25}
              strokeOpacity={highlighted ? 1 : 0.45}
            />
          );
        })}

        {layout.positioned.map(({ node, x, y }) => {
          const selected = node.nodeId === selectedNodeId;
          const accent = KIND_ACCENT[node.kind];
          const isHumanGate = node.kind === "guard" || node.kind === "ui";
          return (
            <g key={node.nodeId} data-node-id={node.nodeId}>
              <rect
                x={x}
                y={y}
                width={NODE_WIDTH}
                height={NODE_HEIGHT}
                rx={9}
                fill={selected ? "var(--s3, var(--accent))" : "var(--s2, var(--secondary))"}
                stroke={selected ? "var(--fg, var(--foreground))" : accent}
                strokeWidth={selected ? 2 : 1.5}
              />
              <foreignObject x={x} y={y} width={NODE_WIDTH} height={NODE_HEIGHT}>
                <button
                  type="button"
                  title={node.label}
                  data-testid={`walkthrough-node-${node.nodeId}`}
                  aria-pressed={selected}
                  onClick={() => onSelectNode(selected ? null : node.nodeId)}
                  className="flex h-full w-full flex-col items-start justify-center px-2.5 text-left"
                >
                  <div className="flex w-full items-center justify-between gap-1">
                    <span className="min-w-0 truncate text-[11px] font-semibold text-foreground">
                      {node.label}
                    </span>
                    <span
                      className="shrink-0 rounded-full px-1 font-mono text-[8.5px]"
                      style={{
                        color: isHumanGate ? "var(--fg, var(--foreground))" : TONE_VARS.done,
                      }}
                    >
                      {isHumanGate
                        ? t("bots.walkthrough.badge.human")
                        : t("bots.walkthrough.badge.auto")}
                    </span>
                  </div>
                  <span className="font-mono text-[10px] text-muted-foreground">
                    {t(KIND_LABEL_KEYS[node.kind])} ({node.filePaths.length})
                  </span>
                </button>
              </foreignObject>
            </g>
          );
        })}
      </svg>
    </div>
  );

  const titleText = t("bots.walkthrough.title", {
    shown: layout.positioned.length,
    total: graph.totalNodeCount,
  });

  if (isSingleNodeIdle) {
    return (
      <section aria-label="Architecture walkthrough graph" className={`p-3.5 ${AF_SURFACE_CARD}`}>
        <details
          data-testid="walkthrough-disclosure"
          open={expanded}
          onToggle={(event) => setExpanded(event.currentTarget.open)}
        >
          <summary className="flex cursor-pointer list-none flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="font-semibold text-foreground">{titleText}</span>
              <span className="text-[11px] text-muted-foreground">
                {t("bots.walkthrough.emptyHint")}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {selectedNodeId ? (
                <button
                  type="button"
                  onClick={(event) => {
                    event.preventDefault();
                    onSelectNode(null);
                  }}
                  className={`${AF_BTN_SECONDARY} px-2.5 py-0.5 text-[11px]`}
                >
                  {t("bots.walkthrough.clearFilter")}
                </button>
              ) : null}
              <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground">
                {expanded ? t("bots.walkthrough.collapse") : t("bots.walkthrough.expand")}
              </span>
            </div>
          </summary>
          <div className="mt-2.5 flex flex-col gap-2">
            {showGuideAndDetail ? (
              <p className="text-[11px] text-muted-foreground">{t("bots.walkthrough.clickHint")}</p>
            ) : null}
            {svgCanvas}
            {selectedDetailBlock}
          </div>
        </details>
        {stageLegendBlock}
      </section>
    );
  }

  return (
    <section aria-label="Architecture walkthrough graph" className={`p-4 ${AF_SURFACE_CARD}`}>
      <div className="mb-2.5 flex flex-wrap items-start justify-between gap-2 text-xs">
        <div className="flex flex-col gap-0.5">
          <span className="font-semibold text-foreground">{titleText}</span>
          <span className="text-[11px] text-muted-foreground">
            {t("bots.walkthrough.subtitle")}
          </span>
        </div>
        <div className="flex items-center gap-2">
          {hiddenCount > 0 ? (
            <span
              data-testid="walkthrough-overflow-badge"
              style={tonePillStyle("needs")}
              className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
            >
              {t("bots.walkthrough.overflow", { count: hiddenCount })}
            </span>
          ) : null}
          {selectedNodeId ? (
            <button
              type="button"
              onClick={() => onSelectNode(null)}
              className={`${AF_BTN_SECONDARY} px-2.5 py-0.5 text-[11px]`}
            >
              {t("bots.walkthrough.clearFilter")}
            </button>
          ) : null}
        </div>
      </div>

      {svgCanvas}
      {showGuideAndDetail ? (
        <p className="mt-2 text-[11px] text-muted-foreground">{t("bots.walkthrough.clickHint")}</p>
      ) : null}
      {selectedDetailBlock}
      {stageLegendBlock}
    </section>
  );
}
