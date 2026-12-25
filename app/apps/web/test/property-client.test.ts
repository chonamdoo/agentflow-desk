import { Capabilities, CapabilityId } from "@codeden/contracts";
import { expect, it } from "vitest";
import { isCapabilityAvailable } from "@/lib/capabilities";

it.each(CapabilityId.options)("P-08 resolves snapshot states for %s", (id) => {
  for (const item of [
    { state: "available" },
    { state: "unavailable", reason: "disabled" },
    { state: "unavailable", reason: "missing_dependency" },
  ]) {
    for (const schema of [1, 2]) {
      const caps = Capabilities.parse({ schema, items: { [id]: item } });
      expect(isCapabilityAvailable(caps, id)).toBe(schema === 1 && item.state === "available");
    }
  }
  expect(isCapabilityAvailable(undefined, id)).toBe(false);
  expect(isCapabilityAvailable({ schema: 1, items: {} }, id)).toBe(false);
});
