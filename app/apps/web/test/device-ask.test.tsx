import type {
  CapabilityState,
  DeviceDiscoveryResponse,
  NetworkStatus,
  Snapshot,
} from "@codeden/contracts";
import {
  CAPABILITIES_SCHEMA,
  DeviceInsertRequestSchema,
  DeviceQueryRequestSchema,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DeviceAsk } from "@/components/channels/device-ask";
import { busyLabel, deviceCalendarScope } from "@/components/channels/device-ask-time";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const phone = {
  id: "phone-1",
  label: "My phone",
  address: null,
  scope: "mobile:standard",
  createdAt: "2026-12-22T00:00:00.000Z",
  lastSeenAt: null,
  expiresAt: "2027-01-22T00:00:00.000Z",
  current: false,
};

function network(over: Partial<NetworkStatus> = {}): NetworkStatus {
  return {
    enabled: true,
    passwordSet: true,
    passwordSetAt: null,
    listening: "loopback",
    port: 4318,
    addresses: [],
    candidates: [],
    remote: false,
    devices: [phone],
    ...over,
  };
}

function discovery(over: Partial<DeviceDiscoveryResponse> = {}): DeviceDiscoveryResponse {
  return {
    schema: 1,
    deviceId: "phone-1",
    online: true,
    supportedKinds: ["calendar_busy", "contact_selected"],
    allowedKinds: ["calendar_busy", "contact_selected"],
    availableKinds: ["calendar_busy", "contact_selected"],
    presenceExpiresInMs: 30000,
    ...over,
  };
}

const FLAG = "personal_assist.device_query";
const OPEN: CapabilityState = { state: "available" };
const CLOSED: CapabilityState = { state: "unavailable", reason: "disabled" };

function show(
  status: NetworkStatus,
  methods: Record<string, unknown> = {},
  flag: () => CapabilityState = () => OPEN,
) {
  const base = createMockClient();
  const client = {
    ...base,
    getSnapshot: async () => ({
      ...(await base.getSnapshot()),
      capabilities: { schema: CAPABILITIES_SCHEMA, items: { [FLAG]: flag() } },
    }),
    network: {
      ...base.network,
      status: async () => status,
      discoverDeviceQueries: vi.fn(async () => discovery()),
      ...methods,
    },
  };
  return renderWithClient(<DeviceAsk />, client, { withRouter: true });
}

const row = async (kind: string) => {
  const node = await screen.findByTestId(`device-ask-${kind}`);
  await within(node).findAllByRole("button");
  return node;
};
const button = (node: HTMLElement, name: string) => within(node).queryByRole("button", { name });

beforeEach(() => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) =>
      Response.json(
        String(url).includes("/messages")
          ? { conversationId: "conv-1" }
          : {
              bots: [
                { botId: "bot-1", displayName: "Aide", state: "active" },
                { botId: "bot-2", displayName: "Old", state: "archived" },
              ],
            },
      ),
    ),
  );
});

afterEach(() => vi.unstubAllGlobals());

describe("asking a phone once", () => {
  it("shows nothing on a remote device and only a connect link without a phone", async () => {
    const remote = show(network({ remote: true }));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByTestId("device-ask")).toBeNull();
    remote.unmount();

    show(network({ devices: [{ ...phone, scope: "mobile:readonly" }] }));
    const link = await screen.findByRole("link", { name: "Connect a phone" });
    expect(link.getAttribute("href")).toBe("/settings/updates");
    expect(screen.queryByRole("button", { name: "Ask" })).toBeNull();
  });

  it("turns a question on first and hides Ask until the phone is ready", async () => {
    let allowed = false;
    const discoverDeviceQueries = vi.fn(async () =>
      discovery({
        online: false,
        supportedKinds: [],
        availableKinds: [],
        allowedKinds: ["calendar_busy"],
      }),
    );
    const setDeviceQueryPermission = vi.fn(async () => {
      allowed = true;
      return {
        allowed: true,
        deviceId: "phone-1",
        queryKind: "calendar_busy",
        permissionVersion: 1,
      };
    });
    show(network(), { discoverDeviceQueries, setDeviceQueryPermission }, () =>
      allowed ? OPEN : CLOSED,
    );

    const calendar = await row("calendar_busy");
    expect(button(calendar, "Ask")).toBeNull();
    expect(button(await row("contact_selected"), "Turn on")).not.toBeNull();
    expect(discoverDeviceQueries).not.toHaveBeenCalled();
    expect(screen.queryByTestId("device-ask-prepare")).toBeNull();
    fireEvent.click(button(calendar, "Turn on") as HTMLElement);
    await screen.findByTestId("device-ask-prepare");
    expect(setDeviceQueryPermission).toHaveBeenCalledWith({
      deviceId: "phone-1",
      botId: "bot-1",
      conversationId: "conv-1",
      queryKind: "calendar_busy",
      allow: true,
    });
    expect(button(calendar, "Ask")).toBeNull();
    expect(button(calendar, "Turn off")).not.toBeNull();
    expect(button(await row("contact_selected"), "Turn on")).not.toBeNull();
  });

  it("is not shown when the server does not know this feature", async () => {
    const status = vi.fn(async () => network());
    const view = show(network(), { status }, () => ({ state: "unavailable", reason: "not_built" }));
    await waitFor(() => expect(status).toHaveBeenCalled());
    await waitFor(() => expect(view.queryClient.getQueryData(["snapshot"])).toBeTruthy());
    expect(screen.queryByTestId("device-ask")).toBeNull();
  });

  it("stops asking for the state and drops the answer once the server closes the feature", async () => {
    let open = true;
    const discoverDeviceQueries = vi.fn(async () => {
      if (!open) throw new ApiRequestError(503, "capability_unavailable", "off");
      return discovery();
    });
    const askDevice = async (input: Record<string, unknown>) => ({
      ...input,
      status: "accepted",
      permissionVersion: 1,
      observedAt: "2026-12-23T00:00:00Z",
      result: { timeZone: "Asia/Seoul", busy: [] },
    });
    const view = show(network(), { discoverDeviceQueries, askDevice }, () =>
      open ? OPEN : CLOSED,
    );
    const calendar = await row("calendar_busy");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    await within(calendar).findByText("No busy times today or tomorrow.");
    open = false;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    await waitFor(() => expect(button(calendar, "Turn on")).not.toBeNull());
    expect(screen.queryByTestId("device-ask-answer-calendar_busy")).toBeNull();
    await waitFor(() =>
      expect(
        view.queryClient.getQueryData<Snapshot>(["snapshot"])?.capabilities?.items[FLAG],
      ).toEqual(CLOSED),
    );
    const calls = discoverDeviceQueries.mock.calls.length;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    expect(discoverDeviceQueries.mock.calls.length).toBe(calls);
  });

  it("tells a missing phone permission apart from a phone that is not ready", async () => {
    show(network(), {
      discoverDeviceQueries: async () =>
        discovery({ supportedKinds: ["contact_selected"], availableKinds: ["contact_selected"] }),
    });
    const calendar = await row("calendar_busy");
    expect(calendar.textContent).toContain("Phone permission needed");
    expect(button(calendar, "Ask")).toBeNull();
    expect(button(await row("contact_selected"), "Ask")).not.toBeNull();
  });

  it("asks once, shows the answer here, and clears it", async () => {
    const askDevice = vi.fn(async (input) => ({
      ...input,
      status: "accepted",
      permissionVersion: 1,
      observedAt: "2026-12-23T00:00:00Z",
      result: { contact: { displayName: "Kim", phone: "010-0000-0000" } },
    }));
    show(network(), { askDevice });
    const contact = await row("contact_selected");
    fireEvent.click(button(contact, "Ask") as HTMLElement);
    const answer = await screen.findByTestId("device-ask-answer-contact_selected");
    expect(answer.textContent).toContain("010-0000-0000");
    expect(askDevice).toHaveBeenCalledTimes(1);
    expect(askDevice.mock.calls[0]?.[0].scope).toEqual({ allowedFields: ["displayName", "phone"] });
    fireEvent.click(button(contact, "Clear") as HTMLElement);
    expect(screen.queryByTestId("device-ask-answer-contact_selected")).toBeNull();
  });

  it("throws an answer away once the setting is turned off somewhere else", async () => {
    let allowed = true;
    const view = show(network(), {
      discoverDeviceQueries: async () => (allowed ? discovery() : discovery({ allowedKinds: [] })),
      askDevice: async (input: Record<string, unknown>) => ({
        ...input,
        status: "accepted",
        permissionVersion: 1,
        observedAt: "2026-12-23T00:00:00Z",
        result: { timeZone: "Asia/Seoul", busy: [] },
      }),
    });
    const calendar = await row("calendar_busy");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    await within(calendar).findByText("No busy times today or tomorrow.");
    allowed = false;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    await waitFor(() => expect(screen.queryByTestId("device-ask-answer-calendar_busy")).toBeNull());
    allowed = true;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    await waitFor(() => expect(button(calendar, "Turn off")).not.toBeNull());
    expect(screen.queryByTestId("device-ask-answer-calendar_busy")).toBeNull();
  });

  it("keeps a waiting question and an answer when one state check fails", async () => {
    let failing = false;
    const signals: AbortSignal[] = [];
    const view = show(network(), {
      discoverDeviceQueries: async () => {
        if (failing) throw new ApiRequestError(500, "internal", "broken");
        return discovery();
      },
      askDevice: (input: Record<string, unknown>, signal: AbortSignal) => {
        signals.push(signal);
        if (input.queryKind === "contact_selected") return new Promise(() => {});
        return Promise.resolve({
          ...input,
          status: "accepted",
          permissionVersion: 1,
          observedAt: "2026-12-23T00:00:00Z",
          result: { timeZone: "Asia/Seoul", busy: [] },
        });
      },
    });
    const calendar = await row("calendar_busy");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    await within(calendar).findByText("No busy times today or tomorrow.");
    fireEvent.click(button(await row("contact_selected"), "Ask") as HTMLElement);
    failing = true;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    expect((await screen.findByRole("alert")).textContent).toContain("Check again");
    expect(screen.getByTestId("device-ask-answer-calendar_busy")).toBeTruthy();
    expect(signals[1]?.aborted).toBe(false);
    failing = false;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(signals[1]?.aborted).toBe(false);
  });

  it("does not reload the whole app when only this bot has no permission", async () => {
    const flag = vi.fn(() => OPEN);
    const discoverDeviceQueries = vi.fn(async () => {
      throw new ApiRequestError(403, "personal_device_query_denied", "no permission");
    });
    const view = show(network(), { discoverDeviceQueries }, flag);
    expect(button(await row("calendar_busy"), "Turn on")).not.toBeNull();
    const loads = flag.mock.calls.length;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    expect(discoverDeviceQueries.mock.calls.length).toBeGreaterThan(1);
    expect(flag.mock.calls.length).toBe(loads);
  });

  it("shows the same meeting from two calendars once", async () => {
    const slot = { start: "2026-12-23T01:00:00Z", end: "2026-12-23T02:00:00Z" };
    show(network(), {
      askDevice: async (input: Record<string, unknown>) => ({
        ...input,
        status: "accepted",
        permissionVersion: 1,
        observedAt: "2026-12-23T00:00:00Z",
        result: { timeZone: "Asia/Seoul", busy: [slot, slot] },
      }),
    });
    fireEvent.click(button(await row("calendar_busy"), "Ask") as HTMLElement);
    const answer = await screen.findByTestId("device-ask-answer-calendar_busy");
    expect(within(answer).getAllByRole("listitem")).toHaveLength(1);
  });

  it("does not show an empty calendar when the phone denied or never answered", async () => {
    const askDevice = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(403, "device_query_denied", "denied"))
      .mockRejectedValueOnce(new ApiRequestError(504, "device_query_timed_out", "late"));
    show(network(), { askDevice });
    const calendar = await row("calendar_busy");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    await within(calendar).findByText("Denied on the phone.");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    await within(calendar).findByText("No answer came within 30 seconds.");
    expect(screen.queryByTestId("device-ask-answer-calendar_busy")).toBeNull();
  });

  it("drops a waiting question when it is stopped or the screen closes", async () => {
    const signals: AbortSignal[] = [];
    const askDevice = vi.fn((_input, signal: AbortSignal) => {
      signals.push(signal);
      return new Promise((_resolve, reject) => {
        signal.addEventListener("abort", () => reject(signal.reason));
      });
    });
    const view = show(network(), { askDevice });
    const calendar = await row("calendar_busy");
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    fireEvent.click(button(calendar, "Stop asking") as HTMLElement);
    expect(signals[0]?.aborted).toBe(true);
    await waitFor(() => expect(button(calendar, "Ask")).not.toBeNull());
    expect(within(calendar).queryByRole("alert")).toBeNull();
    fireEvent.click(button(calendar, "Ask") as HTMLElement);
    view.unmount();
    expect(signals[1]?.aborted).toBe(true);
  });

  it("sends neither phone request after the feature closes and still lets it be turned on", async () => {
    let open = true;
    const discoverDeviceQueries = vi.fn(async () => discovery());
    const askDevice = vi.fn();
    const setDeviceQueryPermission = vi.fn(async () => ({
      allowed: true,
      deviceId: "phone-1",
      queryKind: "calendar_busy",
      permissionVersion: 1,
    }));
    const methods = { discoverDeviceQueries, askDevice, setDeviceQueryPermission };
    const view = show(network(), methods, () => (open ? OPEN : CLOSED));
    const calendar = await row("calendar_busy");
    await waitFor(() => expect(button(calendar, "Ask")).not.toBeNull());
    open = false;
    await view.queryClient.invalidateQueries({ queryKey: ["snapshot"] });
    await waitFor(() => expect(button(calendar, "Ask")).toBeNull());
    const calls = discoverDeviceQueries.mock.calls.length;
    await view.queryClient.invalidateQueries({ queryKey: ["personal-connections"] });
    expect(discoverDeviceQueries.mock.calls.length).toBe(calls);
    expect(askDevice).not.toHaveBeenCalled();
    fireEvent.click(button(calendar, "Turn on") as HTMLElement);
    await waitFor(() => expect(setDeviceQueryPermission).toHaveBeenCalledTimes(1));
  });
});

describe("putting an answer into the bot chat", () => {
  const slot = { start: "2026-12-23T01:00:00Z", end: "2026-12-23T02:00:00Z" };
  const answered = (input: Record<string, unknown>) => ({
    ...input,
    status: "accepted",
    permissionVersion: 7,
    observedAt: "2026-12-23T00:00:00Z",
    result:
      input.queryKind === "calendar_busy"
        ? { timeZone: "Asia/Seoul", busy: [slot] }
        : { contact: { displayName: "Kim", phone: "010-0000-0000" } },
  });
  const askFor = async (kind: string) => {
    const question = await row(kind);
    fireEvent.click(button(question, "Ask") as HTMLElement);
    return screen.findByTestId(`device-ask-answer-${kind}`);
  };

  it("says where the answer goes first and sends nothing until the button is pressed", async () => {
    const insertDeviceAnswer = vi.fn(async (_input: unknown) => ({ conversationId: "conv-1" }));
    const askDevice = vi.fn(async (input) => answered(input));
    show(network(), { askDevice, insertDeviceAnswer });
    const answer = await askFor("calendar_busy");
    const add = within(answer).getByRole("button", { name: "Add to this chat" });
    const notice = document.getElementById(add.getAttribute("aria-describedby") ?? "");
    expect(notice?.textContent).toContain("sent to the AI company");
    expect(notice?.textContent).toContain("stays in the chat history");
    expect(insertDeviceAnswer).not.toHaveBeenCalled();
    fireEvent.click(add);
    await within(answer).findByText(/^Added to the chat/);
    expect(insertDeviceAnswer).toHaveBeenCalledTimes(1);
    const sent = insertDeviceAnswer.mock.calls[0]?.[0];
    expect(sent).toEqual({
      deviceId: "phone-1",
      botId: "bot-1",
      conversationId: "conv-1",
      requestId: askDevice.mock.calls[0]?.[0].requestId,
      permissionVersion: 7,
      queryKind: "calendar_busy",
      payload: { timeZone: "Asia/Seoul", busy: [slot] },
    });
    expect(DeviceInsertRequestSchema.safeParse(sent).success).toBe(true);
    expect(button(answer, "Add to this chat")).toBeNull();
  });

  it("sends only the answer whose button was pressed", async () => {
    const insertDeviceAnswer = vi.fn(async (_input: unknown) => ({ conversationId: "conv-1" }));
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    const calendar = await askFor("calendar_busy");
    const contact = await askFor("contact_selected");
    fireEvent.click(button(contact, "Add to this chat") as HTMLElement);
    await within(contact).findByText(/^Added to the chat/);
    expect(insertDeviceAnswer).toHaveBeenCalledTimes(1);
    expect(insertDeviceAnswer.mock.calls[0]?.[0]).toMatchObject({
      queryKind: "contact_selected",
      payload: { contact: { displayName: "Kim", phone: "010-0000-0000" } },
    });
    expect(button(calendar, "Add to this chat")).not.toBeNull();
  });

  it("cannot be pressed twice while the answer is on its way", async () => {
    const insertDeviceAnswer = vi.fn(() => new Promise(() => {}));
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    const answer = await askFor("calendar_busy");
    fireEvent.click(button(answer, "Add to this chat") as HTMLElement);
    const adding = await within(answer).findByRole("button", { name: "Adding" });
    fireEvent.click(adding);
    expect(adding).toHaveProperty("disabled", true);
    expect(insertDeviceAnswer).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["the permission changed", new ApiRequestError(409, "permission_changed", "changed")],
    [
      "every phone permission is off",
      new ApiRequestError(503, "capability_unavailable", "off", {
        capability: "personal_assist.device_query",
        capabilityReason: "disabled",
      }),
    ],
  ])("clears an answer the server no longer accepts because %s", async (_why, refusal) => {
    const insertDeviceAnswer = async () => {
      throw refusal;
    };
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    fireEvent.click(button(await askFor("calendar_busy"), "Add to this chat") as HTMLElement);
    const calendar = await row("calendar_busy");
    await within(calendar).findByText(/can no longer be added/);
    expect(screen.queryByTestId("device-ask-answer-calendar_busy")).toBeNull();
  });

  it("says why when it is unknown whether the AI would remember the answer", async () => {
    const insertDeviceAnswer = async () => {
      throw new ApiRequestError(503, "capability_unavailable", "unknown memory", {
        capability: "personal_assist.device_query",
        capabilityReason: "missing_dependency",
      });
    };
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    const answer = await askFor("calendar_busy");
    fireEvent.click(button(answer, "Add to this chat") as HTMLElement);
    const alert = await within(answer).findByRole("alert");
    expect(alert.textContent).toContain("remembering what your phone sent");
    expect(alert.textContent).toContain("Pick another bot");
    expect(button(answer, "Add to this chat")).not.toBeNull();
  });

  it("tells to pick another bot when this bot cannot take the answer", async () => {
    const insertDeviceAnswer = async () => {
      throw new ApiRequestError(503, "capability_unavailable", "stopped", {
        capability: "providers.direct_api",
        capabilityReason: "disabled",
      });
    };
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    const answer = await askFor("calendar_busy");
    fireEvent.click(button(answer, "Add to this chat") as HTMLElement);
    expect((await within(answer).findByRole("alert")).textContent).toContain("Pick another bot");
    expect(button(answer, "Add to this chat")).not.toBeNull();
  });

  it("keeps the answer after a failure and counts one already in the chat as added", async () => {
    const insertDeviceAnswer = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(500, "internal", "broken"))
      .mockRejectedValueOnce(new ApiRequestError(409, "duplicate_request", "already"));
    show(network(), {
      askDevice: async (i: Record<string, unknown>) => answered(i),
      insertDeviceAnswer,
    });
    const answer = await askFor("calendar_busy");
    fireEvent.click(button(answer, "Add to this chat") as HTMLElement);
    expect((await within(answer).findByRole("alert")).textContent).toContain("Could not add");
    fireEvent.click(button(answer, "Add to this chat") as HTMLElement);
    await within(answer).findByText(/^Added to the chat/);
    expect(within(answer).queryByRole("alert")).toBeNull();
    expect(insertDeviceAnswer).toHaveBeenCalledTimes(2);
  });
});

describe("the calendar question", () => {
  it("covers local today and tomorrow in the shape the contract accepts", () => {
    const now = new Date(2026, 11, 23, 15, 4, 5);
    const scope = deviceCalendarScope(now);
    expect(new Date(scope.start)).toEqual(new Date(2026, 11, 23));
    expect(new Date(scope.end)).toEqual(new Date(2026, 11, 25));
    expect(
      DeviceQueryRequestSchema.safeParse({
        deviceId: "d",
        botId: "b",
        conversationId: "c",
        requestId: "r",
        timeoutMs: 30000,
        queryKind: "calendar_busy",
        scope,
      }).success,
    ).toBe(true);
  });

  it("writes a busy time in the asked time zone and the screen language", () => {
    const slot = { start: "2026-12-23T01:00:00Z", end: "2026-12-23T02:00:00Z" };
    expect(busyLabel(slot, "Asia/Seoul", "ko")).toMatch(/12월 23일.*10:00.*11:00/);
    expect(busyLabel(slot, "Asia/Seoul", "en")).toMatch(/Dec 23.*10:00.*11:00/);
  });
});
