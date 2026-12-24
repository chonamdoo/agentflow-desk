import type { Project } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { restoreOrder, withOrder, withPinned } from "@/lib/project-order";

const base = fixtureProjects[0] as Project;
const project = (id: string, name: string, sortOrder: number, pinned = false): Project => ({
  ...base,
  id,
  name,
  slug: id,
  sortOrder,
  pinned,
});
const ids = (list: Project[]) => list.map((p) => p.id);

// a, b, c unpinned in that order; p, q pinned.
const list = [
  project("p", "Pinned one", 3, true),
  project("q", "Pinned two", 4, true),
  project("a", "Alpha", 0),
  project("b", "Beta", 1),
  project("c", "Gamma", 2),
];

describe("project order helpers", () => {
  it("restores pin and order fields after a rejected change, keeping other edits", () => {
    const changed = withPinned(withOrder(list, ["q", "p", "b", "a", "c"]), "a", true).map((p) =>
      p.id === "b" ? { ...p, name: "Beta renamed" } : p,
    );
    const restored = restoreOrder(changed, list);
    expect(ids(restored)).toEqual(ids(list));
    expect(restored.find((p) => p.id === "b")?.name).toBe("Beta renamed");
  });
});

/** Project names in sidebar order, read from each row's reorder grip. */
