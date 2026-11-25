const VALID_TASK_STATUSES = new Set([
  "working",
  "input_required",
  "completed",
  "failed",
  "stopped",
  "cancelled",
]);

function normalizeTaskStatus(status) {
  if (status === "cancelled") return "stopped";
  return VALID_TASK_STATUSES.has(status) ? status : "failed";
}

export function normalizeTaskWirePayload(payload, protocolVersion) {
  if (!payload || typeof payload !== "object") {
    throw new Error("invalid_task_wire_payload");
  }
  if (protocolVersion === "2025-11-25" && payload.task && typeof payload.task === "object") {
    const t = payload.task;
    return {
      protocolVersion: "2025-11-25",
      taskId: String(t.taskId ?? ""),
      status: normalizeTaskStatus(t.status),
      statusMessage: typeof t.statusMessage === "string" ? t.statusMessage : null,
      ttlMs: typeof t.ttl === "number" ? t.ttl : null,
      pollIntervalMs: typeof t.pollInterval === "number" ? t.pollInterval : null,
      inputRequests: null,
      isError: false,
    };
  }
  return {
    protocolVersion: protocolVersion === "2026-07-28" ? "2026-07-28" : "2025-11-25",
    taskId: String(payload.taskId ?? ""),
    status: normalizeTaskStatus(payload.status),
    statusMessage: typeof payload.statusMessage === "string" ? payload.statusMessage : null,
    ttlMs: typeof payload.ttlMs === "number" ? payload.ttlMs : null,
    pollIntervalMs: typeof payload.pollIntervalMs === "number" ? payload.pollIntervalMs : null,
    inputRequests: Array.isArray(payload.inputRequests) ? payload.inputRequests : null,
    isError: payload.isError === true,
  };
}

export function createExtension(host) {
  const shimId = "mcp_tasks_polyfill";
  return {
    id: "ext-mcp-tasks",
    capability: "io.modelcontextprotocol/tasks",
    shims: [shimId],
    metadata: host.metadata,
    async invoke(request) {
      host.shim(shimId);
      const ledger = host.ports?.taskLedger;
      if (!ledger) {
        return { ok: false, code: "capability_unavailable" };
      }
      const op = request?.operation;
      if (op === "tasks/create") {
        const normalized = normalizeTaskWirePayload(request.payload, request.protocolVersion);
        const created = await ledger.createTask({
          ...normalized,
          serverId: request.serverId,
          botId: request.botId,
          runId: request.runId,
          stepId: request.stepId,
          toolName: request.toolName,
          shimId,
        });
        host.log({
          capability: "io.modelcontextprotocol/tasks",
          event: "shim_tasks_create",
          code: "ok",
        });
        return { ok: true, shimId, task: created, metadata: host.metadata };
      }
      if (op === "tasks/get") {
        const task = await ledger.getTask(request.serverId, request.taskId);
        host.log({
          capability: "io.modelcontextprotocol/tasks",
          event: "shim_tasks_get",
          code: task ? "ok" : "not_found",
        });
        return { ok: Boolean(task), shimId, task, metadata: host.metadata };
      }
      if (op === "tasks/update") {
        const updated = await ledger.updateTask(
          request.serverId,
          request.taskId,
          request.inputResponses ?? {},
          request,
        );
        host.log({
          capability: "io.modelcontextprotocol/tasks",
          event: "shim_tasks_update",
          code: "ok",
        });
        return { ok: true, shimId, task: updated, metadata: host.metadata };
      }
      if (op === "tasks/cancel") {
        const cancelled = await ledger.cancelTask(request.serverId, request.taskId);
        host.log({
          capability: "io.modelcontextprotocol/tasks",
          event: "shim_tasks_cancel",
          code: "ok",
        });
        return { ok: true, shimId, task: cancelled, metadata: host.metadata };
      }
      return { ok: false, code: "unsupported_operation" };
    },
  };
}
