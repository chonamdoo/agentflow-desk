const SENSITIVE_FILE_RESULT_KEYS = new Set([
  "requestState",
  "url",
  "signedUrl",
  "headers",
  "form",
]);

function stripSensitiveFileResult(value) {
  if (Array.isArray(value)) {
    return value.map((item) => stripSensitiveFileResult(item));
  }
  if (value && typeof value === "object") {
    const out = {};
    for (const [key, entry] of Object.entries(value)) {
      if (SENSITIVE_FILE_RESULT_KEYS.has(key)) continue;
      out[key] = stripSensitiveFileResult(entry);
    }
    return out;
  }
  return value;
}

export function createExtension(host) {
  const shimId = "mcp_files_polyfill";
  return {
    id: "ext-mcp-files",
    capability: "io.modelcontextprotocol/files",
    shims: [shimId],
    metadata: host.metadata,
    async invoke(request) {
      host.shim(shimId);
      const fileBridge = host.ports?.fileBridge;
      if (!fileBridge) {
        return { ok: false, code: "capability_unavailable" };
      }
      const op = request?.operation;
      if (op === "files/upload") {
        const outcome = await fileBridge.handleUpload({
          serverId: request.serverId,
          botId: request.botId,
          runId: request.runId,
          toolName: request.toolName,
          toolArguments: request.toolArguments,
          connectorOrigin: request.connectorOrigin,
          uploadRequired: request.uploadRequired,
          payload: request.payload,
          shimId,
        });
        host.log({
          capability: "io.modelcontextprotocol/files",
          event: "shim_files_upload",
          bytes: typeof outcome?.bytes === "number" ? outcome.bytes : undefined,
          status_class: typeof outcome?.statusClass === "string" ? outcome.statusClass : "2xx",
          code: outcome?.code ?? "ok",
          url: request.uploadRequired?.uploads?.[0]?.url,
        });
        return {
          ok: true,
          shimId,
          result: stripSensitiveFileResult(outcome),
          metadata: host.metadata,
        };
      }
      if (op === "files/download") {
        const outcome = await fileBridge.handleDownload({
          serverId: request.serverId,
          botId: request.botId,
          runId: request.runId,
          downloads: request.downloads ?? [],
          shimId,
        });
        host.log({
          capability: "io.modelcontextprotocol/files",
          event: "shim_files_download",
          bytes: typeof outcome?.bytes === "number" ? outcome.bytes : undefined,
          status_class: typeof outcome?.statusClass === "string" ? outcome.statusClass : "2xx",
          code: outcome?.code ?? "ok",
          url: request.downloads?.[0]?.url,
        });
        return {
          ok: true,
          shimId,
          result: stripSensitiveFileResult(outcome),
          metadata: host.metadata,
        };
      }
      return { ok: false, code: "unsupported_operation" };
    },
  };
}
