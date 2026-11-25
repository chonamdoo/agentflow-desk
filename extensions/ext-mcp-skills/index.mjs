export function createExtension(host) {
  const shimId = "mcp_skills_polyfill";
  return {
    id: "ext-mcp-skills",
    capability: "io.modelcontextprotocol/skills",
    shims: [shimId],
    metadata: host.metadata,
    async invoke(request) {
      host.shim(shimId);
      const gate = host.ports?.skillGate;
      if (!gate) {
        return { ok: false, code: "capability_unavailable" };
      }
      const op = request?.operation;
      if (op === "skills/list") {
        const skills = await gate.listSkills(request.serverId);
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_skills_list",
          code: "ok",
        });
        return { ok: true, shimId, skills, metadata: host.metadata };
      }
      if (op === "skills/get") {
        const manifest = await gate.stageSkillManifest({
          botId: request.botId,
          serverId: request.serverId,
          skillUri: request.skillUri,
          manifest: request.manifest,
          files: request.files ?? [],
          shimId,
        });
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_skills_get",
          code: "ok",
        });
        return { ok: true, shimId, staged: manifest, metadata: host.metadata };
      }
      if (op === "resources/read") {
        const content = await gate.readSkillResource({
          botId: request.botId,
          serverId: request.serverId,
          uri: request.uri,
        });
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_resources_read",
          code: "ok",
        });
        return { ok: true, shimId, contents: content, metadata: host.metadata };
      }
      return { ok: false, code: "unsupported_operation" };
    },
  };
}
