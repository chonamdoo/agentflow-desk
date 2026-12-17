import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { StoredChart } from "@/components/bots/p45-pages/StoredChart";

function chart(chartType: "bar" | "line" | "sparkline", values: number[], height = 180) {
  render(
    <StoredChart
      chart={{
        kind: "SvgChart",
        title: "일별 추이",
        chartType,
        width: 480,
        height,
        points: values.map((value) => ({ label: "같은 이름", value })),
      }}
    />,
  );
  return screen.getByRole("img", { name: "일별 추이" });
}

it("positions positive, negative and zero bars around the same baseline", () => {
  const bars = chart("bar", [8, 0, -4]).querySelectorAll("rect");
  expect(Array.from(bars, (bar) => [bar.getAttribute("y"), bar.getAttribute("height")])).toEqual([
    ["0", "120"],
    ["120", "0"],
    ["120", "60"],
  ]);
  expect(screen.getAllByRole("listitem").map((el) => el.textContent)).toEqual([
    "같은 이름: 8",
    "같은 이름: 0",
    "같은 이름: -4",
  ]);
});

it("keeps a finite path for extreme values and repeated labels", () => {
  const graph = chart("line", [-Number.MAX_VALUE, 0, Number.MAX_VALUE]);
  expect(graph.querySelector("polyline")?.getAttribute("points")).toBe("80,180 240,90 400,0");
  expect(graph.querySelectorAll("circle")).toHaveLength(3);
});

it("renders a single zero point on a sparkline", () => {
  const graph = chart("sparkline", [0]);
  expect(graph.querySelector("circle")?.getAttribute("cx")).toBe("240");
  expect(graph.querySelector("circle")?.getAttribute("cy")).toBe("0");
});

it("keeps space for six labels in a wide bar chart", () => {
  const graph = chart("bar", [1, 2, 3, 4, 5, 6], 240);
  expect(graph.getAttribute("width")).toBe("240");
  expect(screen.getByRole("list").style.maxWidth).toBe("240px");
});
