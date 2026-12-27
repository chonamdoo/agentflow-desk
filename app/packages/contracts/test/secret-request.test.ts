import { expect, it } from "vitest";
import {
  AnswerSecretRequestRequest,
  EventEnvelope,
  SecretRequestListResponse,
  validateAndClassifyA2UiSurface,
} from "../src";

const wire = {
  requestId: "sr-1",
  sessionId: "sess-1",
  projectId: null,
  turnId: "turn-1",
  clientRequestId: null,
  label: "배포 키",
  reason: "배포에 필요해요.",
  url: null,
  placeholder: null,
  delivery: "secretRef",
  fields: [{ name: "secret", label: "배포 키", secret: true, optional: false }],
  status: "pending",
  surfaceId: "surface-1",
  templateId: "af.secret.request",
  card: [],
  closeReason: null,
  expiresAtMs: 1_800_000_000_000,
  createdAt: "2026-12-28T00:00:00Z",
  updatedAt: "2026-12-28T00:00:00Z",
  answeredAt: null,
};
const list = (patch: object) =>
  SecretRequestListResponse.safeParse({
    sessionId: "sess-1",
    secretRequests: [{ ...wire, ...patch }],
  });

it("reads every server status and only the host template", () => {
  for (const status of ["pending", "saved", "declined", "cancelled", "timed_out"])
    expect(list({ status }).success).toBe(true);
  expect(list({ status: "answered" }).success).toBe(false);
  expect(list({ templateId: "model.made.this" }).success).toBe(false);
});

it("drops anything beyond metadata from reads and events", () => {
  const read = list({ secret: "PLAINTEXT", values: { secret: "PLAINTEXT" } });
  const event = EventEnvelope.parse({
    seq: 1,
    ts: "2026-12-28T00:00:00Z",
    sessionId: "sess-1",
    type: "session.secret_request.updated",
    payload: {
      sessionId: "sess-1",
      requestId: "sr-1",
      status: "saved",
      updatedAt: "2026-12-28T00:00:00Z",
      secret: "PLAINTEXT",
    },
  });
  expect(read.success).toBe(true);
  expect(JSON.stringify([read.data, event])).not.toContain("PLAINTEXT");
});

it("accepts one answer shape at a time", () => {
  const ok = (answer: object) => AnswerSecretRequestRequest.safeParse({ answer }).success;
  expect(ok({ type: "save", secret: "a" })).toBe(true);
  expect(ok({ type: "save", values: { key: "a" } })).toBe(true);
  expect(ok({ type: "decline" })).toBe(true);
  expect(ok({ type: "save", secret: "a", values: { key: "a" } })).toBe(false);
  expect(ok({ type: "decline", secret: "a" })).toBe(false);
});

it("still refuses a secret input on a surface the model wrote", () => {
  const result = validateAndClassifyA2UiSurface({
    surfaceId: "forged",
    catalogId: "agentflow.a2ui.v1",
    templateId: "af.secret.request",
    root: "root",
    components: [
      { id: "root", component: "Card", child: "key" },
      { id: "key", component: "TextField", label: "API key", value: { "@path": "/key" } },
    ],
    dataModel: { key: "" },
  });
  expect(result).toMatchObject({ ok: false, code: "secret_field_forbidden" });
});
