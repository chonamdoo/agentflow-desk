import type { PageBlock } from "@codeden/contracts/bots";

type Chart = Extract<PageBlock, { kind: "SvgChart" }>;

export function StoredChart({ chart }: { chart: Chart }) {
  const { points, width, height, chartType, title } = chart;
  const magnitude = Math.max(...points.map(({ value }) => Math.abs(value))) || 1;
  const values = points.map(({ value }) => value / magnitude);
  const high = Math.max(0, ...values);
  const low = Math.min(0, ...values);
  const range = high - low || 1;
  const step = width / points.length;
  const y = (value: number) => height * ((high - value) / range);
  const zero = y(0);
  const coords = values.map((value, i) => ({ x: (i + 0.5) * step, y: y(value) }));
  const displayWidth =
    chartType === "bar" && points.length <= 6 && width >= 2 * height
      ? Math.min(width, Math.max(points.length * 40, (width / height) * 72))
      : width;
  const barWidth = Math.min(step * 0.65, width / 10);
  return (
    <div className="rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3">
      <svg
        role="img"
        aria-label={title}
        viewBox={`-3 -3 ${width + 6} ${height + 6}`}
        width={displayWidth}
        className="mx-auto h-auto max-w-full text-primary"
      >
        <title>{title}</title>
        <line x1={0} x2={width} y1={zero} y2={zero} stroke="var(--line)" />
        {chartType === "bar" ? (
          coords.map((point) => (
            <rect
              key={point.x}
              x={point.x - barWidth / 2}
              y={Math.min(point.y, zero)}
              width={barWidth}
              height={Math.abs(point.y - zero)}
              rx={barWidth / 6}
              fill="currentColor"
            />
          ))
        ) : (
          <>
            <polyline
              points={coords.map(({ x, y }) => `${x},${y}`).join(" ")}
              fill="none"
              stroke="currentColor"
              strokeWidth={2}
            />
            {chartType === "line" || coords.length === 1
              ? coords.map(({ x, y }) => <circle key={x} cx={x} cy={y} r={3} fill="currentColor" />)
              : null}
          </>
        )}
      </svg>
      <ul
        className="mx-auto mt-2 flex flex-wrap justify-center gap-x-1 gap-y-2 wrap-anywhere text-center text-xs tabular-nums"
        style={{ maxWidth: displayWidth }}
      >
        {points.map((point, i) => (
          <li className={points.length <= 6 ? "min-w-0 flex-1" : "min-w-0 px-2"} key={coords[i]?.x}>
            {point.label}: {point.value}
          </li>
        ))}
      </ul>
    </div>
  );
}
