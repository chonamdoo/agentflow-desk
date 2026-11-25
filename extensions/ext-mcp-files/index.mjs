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
          botId: request.botId,
          runId: request.runId,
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
        return { ok: true, shimId, result: outcome, metadata: host.metadata };
      }
      if (op === "files/download") {
        const outcome = await fileBridge.handleDownload({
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
        return { ok: true, shimId, result: outcome, metadata: host.metadata };
      }
      return { ok: false, code: "unsupported_operation" };
    },
  };
}
