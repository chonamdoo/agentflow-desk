import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { httpDraftIdentity } from "@/lib/api/network-api";
import {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  getDraft,
  newSessionDraftKey,
  purgePersistedComposerDrafts,
  useComposerStore,
} from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

const origin = "http://localhost:4317";
const scope = { origin, hostEnvironmentId: "host", accountScope: "first", deviceId: null };
const request = { projectId: "p-one", input: { text: "private" }, workKey: "issue:9" };
const key = newSessionDraftKey(request.projectId);

beforeEach(() => {
  useConnectionStore.setState({ auth: "ok", draftScope: scope });
  useComposerStore.getState().setText(key, request.input.text);
});

afterEach(() => {
  vi.restoreAllMocks();
  purgePersistedComposerDrafts();
  useConnectionStore.setState({ auth: "unknown", draftScope: null });
});

it("purges on session start 401 headers before reading the error code", async () => {
  const body = Promise.withResolvers<unknown>();
  const response = new Response(null, { status: 401 });
  const read = vi.spyOn(response, "json").mockReturnValue(body.promise);
  vi.spyOn(globalThis, "fetch").mockResolvedValue(response);
  const onUnauthorized = vi.fn();
  const pending = createHttpClient(origin, { onUnauthorized }).startSession(request);
  await vi.waitFor(() => expect(read).toHaveBeenCalled());
  expect(useConnectionStore.getState().auth).toBe("unauthorized");
  expect(getDraft(useComposerStore.getState(), key).text).toBe("");
  expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  body.resolve({ error: { code: "sign_in_required" } });
  await expect(pending).rejects.toMatchObject({ status: 401, code: "sign_in_required" });
  expect(onUnauthorized).toHaveBeenCalledExactlyOnceWith("sign_in_required");
});

it("does not let a previous account's late start rejection revoke a new draft", async () => {
  const response = Promise.withResolvers<Response>();
  vi.spyOn(globalThis, "fetch").mockReturnValue(response.promise);
  const onUnauthorized = vi.fn();
  const pending = createHttpClient(origin, { onUnauthorized }).startSession(request);
  useConnectionStore.setState({ draftScope: { ...scope, accountScope: "second" } });
  useComposerStore.getState().setText(key, "second draft");
  response.resolve(new Response(null, { status: 401 }));
  await expect(pending).rejects.toMatchObject({ status: 401 });
  expect(onUnauthorized).not.toHaveBeenCalled();
  expect(useConnectionStore.getState().auth).toBe("ok");
  expect(getDraft(useComposerStore.getState(), key).text).toBe("second draft");
});

it("preserves a persisted 409 conflict but rejects a refusal or a success-shaped error", async () => {
  const conflict = {
    status: "conflict",
    conflictId: "conflict-1",
    existing: [
      {
        kind: "session",
        id: "old",
        sessionId: "old",
        projectId: request.projectId,
        startedBy: { kind: "user" },
        purpose: "In progress",
        workKey: request.workKey,
        scope: { projectId: request.projectId },
        progress: null,
        status: "running",
        startedAt: "2026-11-12T10:00:00.000Z",
      },
    ],
  };
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(conflict, { status: 409 }))
    .mockResolvedValueOnce(Response.json({ error: { code: "blocked" } }, { status: 409 }))
    .mockResolvedValueOnce(Response.json({ status: "started", sessionId: "s" }, { status: 503 }));
  const client = createHttpClient(origin);
  await expect(client.startSession(request)).resolves.toMatchObject(conflict);
  await expect(client.startSession(request)).rejects.toMatchObject({
    status: 409,
    code: "blocked",
  });
  await expect(client.startSession(request)).rejects.toMatchObject({ status: 503 });
  expect(getDraft(useComposerStore.getState(), key).text).toBe(request.input.text);
});

it("rejects a blank current device even when the host is local", async () => {
  const network = await createMockClient().network.status();
  const timestamp = "2026-11-12T10:00:00.000Z";
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(
      Response.json({ ok: true, schema: 1, instanceId: "boot", environmentId: "host" }),
    )
    .mockResolvedValueOnce(Response.json({ authenticated: true, mode: "loopback" }))
    .mockResolvedValueOnce(
      Response.json({
        ...network,
        remote: false,
        devices: [
          {
            id: "",
            label: "Local",
            address: "127.0.0.1",
            current: true,
            createdAt: timestamp,
            expiresAt: timestamp,
            lastSeenAt: null,
          },
        ],
      }),
    );
  await expect(
    httpDraftIdentity(origin).read(new AbortController().signal, vi.fn()),
  ).resolves.toBeNull();
});

it("reports unknown device identity without revoking auth when /api/network returns 403 and rejects mode/remote mismatch", async () => {
  const onUnauthorized = vi.fn();
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(
      Response.json({ ok: true, schema: 1, instanceId: "boot", environmentId: "host" }),
    )
    .mockResolvedValueOnce(Response.json({ authenticated: true, mode: "loopback" }))
    .mockResolvedValueOnce(new Response(null, { status: 403, statusText: "Forbidden" }))
    .mockResolvedValueOnce(
      Response.json({ ok: true, schema: 1, instanceId: "boot", environmentId: "host" }),
    )
    .mockResolvedValueOnce(Response.json({ authenticated: true, mode: "loopback", remote: true }))
    .mockResolvedValueOnce(new Response(null, { status: 403, statusText: "Forbidden" }));
  await expect(
    httpDraftIdentity(origin).read(new AbortController().signal, onUnauthorized),
  ).resolves.toEqual({
    unknown: true,
    instanceId: "boot",
    fingerprint: JSON.stringify([origin, "host", false, "loopback", null, null, null]),
  });
  await expect(
    httpDraftIdentity(origin).read(new AbortController().signal, onUnauthorized),
  ).resolves.toBeNull();
  expect(onUnauthorized).not.toHaveBeenCalled();
});
