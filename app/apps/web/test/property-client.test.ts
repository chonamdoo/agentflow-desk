import { Capabilities, CapabilityId, EventEnvelope, HostMode } from "@codeden/contracts";
import { expect, it } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { applyDomainEvent } from "@/lib/snapshot-reducer";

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

it("P-09 applies every host mode transition to the Web snapshot", async () => {
  const initial = await createMockClient().getSnapshot();
  for (const previous of HostMode.options) {
    for (const mode of HostMode.options) {
      const input = { ...initial, hostMode: previous };
      const event = EventEnvelope.parse({
        type: "host.mode_changed",
        sessionId: null,
        seq: input.seq + 1,
        ts: "2026-01-01T00:00:00Z",
        payload: { mode, instanceId: "property-host" },
      });
      const next = applyDomainEvent(input, event);
      expect(next.hostMode).toBe(mode);
      expect(next.seq).toBe(event.seq);
      expect(input.hostMode).toBe(previous);
    }
  }
});
