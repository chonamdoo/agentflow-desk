import {
  MAX_WALKTHROUGH_VISIBLE_NODES,
  type WalkthroughGraph,
  type WalkthroughNode,
} from "@codeden/contracts/bots";
import { useMemo } from "react";
import { AF_BTN_SECONDARY, AF_SURFACE_CARD, TONE_VARS, tonePillStyle } from "../bot-design-tokens";

export interface WalkthroughSvgGraphProps {
  graph: WalkthroughGraph;
  selectedNodeId: string | null;
  onSelectNode: (nodeId: string | null) => void;
}

interface PositionedNode {
  node: WalkthroughNode;
  x: number;
  y: number;
}

const NODE_WIDTH = 148;
const NODE_HEIGHT = 44;
const LAYER_GAP_X = 186;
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

export function WalkthroughSvgGraph({
  graph,
  selectedNodeId,
  onSelectNode,
}: WalkthroughSvgGraphProps) {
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
    const height = Math.max(140, PADDING_Y * 2 + maxRows * ROW_GAP_Y);

    return { positioned, byId, visibleEdges, width, height };
  }, [graph]);

  const hiddenCount = Math.max(0, graph.totalNodeCount - layout.positioned.length);

  return (
    <section aria-label="Architecture walkthrough graph" className={`p-4 ${AF_SURFACE_CARD}`}>
      <div className="mb-2.5 flex items-center justify-between text-xs">
        <span className="font-semibold text-foreground">
          Walkthrough Graph ({layout.positioned.length} / {graph.totalNodeCount} nodes)
        </span>
        <div className="flex items-center gap-2">
          {hiddenCount > 0 ? (
            <span
              data-testid="walkthrough-overflow-badge"
              style={tonePillStyle("needs")}
              className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
            >
              +{hiddenCount} capped
            </span>
          ) : null}
          {selectedNodeId ? (
            <button
              type="button"
              onClick={() => onSelectNode(null)}
              className={`${AF_BTN_SECONDARY} px-2.5 py-0.5 text-[11px]`}
            >
              Clear Filter
            </button>
          ) : null}
        </div>
      </div>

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
              selectedNodeId !== null &&
              (edge.from === selectedNodeId || edge.to === selectedNodeId);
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
                    data-testid={`walkthrough-node-${node.nodeId}`}
                    aria-pressed={selected}
                    onClick={() => onSelectNode(selected ? null : node.nodeId)}
                    className="flex h-full w-full flex-col items-start justify-center px-2.5 text-left"
                  >
                    <div className="flex w-full items-center justify-between gap-1">
                      <span className="truncate text-[11px] font-semibold text-foreground">
                        {node.label.slice(0, 20)}
                      </span>
                      <span
                        className="shrink-0 rounded-full px-1 font-mono text-[8.5px]"
                        style={{
                          color: isHumanGate ? "var(--fg, var(--foreground))" : TONE_VARS.done,
                        }}
                      >
                        {isHumanGate ? "human" : "auto"}
                      </span>
                    </div>
                    <span className="font-mono text-[10px] text-muted-foreground">
                      {node.kind} ({node.filePaths.length})
                    </span>
                  </button>
                </foreignObject>
              </g>
            );
          })}
        </svg>
      </div>
    </section>
  );
}
