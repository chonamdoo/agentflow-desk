const SENSITIVE_SKILL_RESULT_KEYS = new Set([
  "requestState",
  "url",
  "signedUrl",
  "headers",
  "form",
]);

function stripSensitiveSkillResult(value, seen = new WeakSet()) {
  if (Array.isArray(value)) {
    return value.map((item) => stripSensitiveSkillResult(item, seen));
  }
  if (value && typeof value === "object") {
    if (seen.has(value)) return undefined;
    seen.add(value);
    const out = {};
    for (const [key, entry] of Object.entries(value)) {
      if (SENSITIVE_SKILL_RESULT_KEYS.has(key)) continue;
      out[key] = stripSensitiveSkillResult(entry, seen);
    }
    return out;
  }
  return value;
}

function isCapabilityEnabled(value) {
  if (value === undefined || value === null || value === false) return false;
  if (typeof value === "object" && !Array.isArray(value)) {
    return value.enabled !== false && value.supported !== false;
  }
  return value === true;
}

function normalizeList(raw, key) {
  if (Array.isArray(raw)) return raw;
  if (raw && typeof raw === "object" && Array.isArray(raw[key])) return raw[key];
  return [];
}

function findMatchingTool(toolList, preferredNames) {
  for (const name of preferredNames) {
    if (!name) continue;
    const hit = toolList.find((tool) => tool && typeof tool === "object" && tool.name === name);
    if (hit) return hit.name;
  }
  return null;
}

function failUnavailable(host, shimId, event, code = "capability_unavailable") {
  host.log({
    capability: "io.modelcontextprotocol/skills",
    event,
    code,
  });
  return { ok: false, shimId, code, metadata: host.metadata };
}

function resolveDenialCode(outcome) {
  if (outcome && typeof outcome === "object" && outcome.ok === false) {
    return typeof outcome.code === "string" && outcome.code.length > 0
      ? outcome.code
      : "upstream_error";
  }
  return null;
}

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
      const caps = request?.capabilities;
      const supportsTools = isCapabilityEnabled(caps?.tools);
      const supportsResources = isCapabilityEnabled(caps?.resources);
      const op = request?.operation;

      if (op === "skills/list") {
        let tools = [];
        let resources = [];
        let invokedAny = false;
        if (supportsTools && typeof gate.listTools === "function") {
          tools = normalizeList(await gate.listTools(request.serverId), "tools");
          invokedAny = true;
          if (typeof request.toolName === "string" && request.toolName.length > 0) {
            const matched = findMatchingTool(tools, [request.toolName]);
            if (!matched || typeof gate.callTool !== "function") {
              return failUnavailable(host, shimId, "shim_skills_list");
            }
            const result = await gate.callTool({
              serverId: request.serverId,
              toolName: matched,
              arguments: request.arguments ?? {},
            });
            const denied = resolveDenialCode(result);
            if (denied) {
              return failUnavailable(host, shimId, "shim_skills_list", denied);
            }
            host.log({
              capability: "io.modelcontextprotocol/skills",
              event: "shim_skills_list",
              code: "ok",
            });
            return {
              ok: true,
              shimId,
              skills: stripSensitiveSkillResult(result),
              tools,
              metadata: host.metadata,
            };
          }
        }
        if (supportsResources && typeof gate.listResources === "function") {
          resources = normalizeList(await gate.listResources(request.serverId), "resources");
          invokedAny = true;
        }
        if (!invokedAny) {
          return failUnavailable(host, shimId, "shim_skills_list");
        }
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_skills_list",
          code: "ok",
        });
        return {
          ok: true,
          shimId,
          skills:
            resources.length > 0
              ? stripSensitiveSkillResult(resources)
              : stripSensitiveSkillResult(tools),
          tools: stripSensitiveSkillResult(tools),
          resources: stripSensitiveSkillResult(resources),
          metadata: host.metadata,
        };
      }

      if (op === "skills/get") {
        if (
          supportsTools &&
          typeof gate.listTools === "function" &&
          typeof gate.callTool === "function"
        ) {
          const tools = normalizeList(await gate.listTools(request.serverId), "tools");
          const requestedTool =
            typeof request.toolName === "string" && request.toolName.length > 0
              ? request.toolName
              : null;
          const targetTool = findMatchingTool(
            tools,
            requestedTool ? [requestedTool] : ["get_skill", "read_skill", "skill_get"],
          );
          if (targetTool) {
            const result = await gate.callTool({
              serverId: request.serverId,
              toolName: targetTool,
              arguments: request.arguments ?? {
                ...(typeof request.skillUri === "string" ? { uri: request.skillUri } : {}),
                ...(typeof request.name === "string" ? { name: request.name } : {}),
              },
            });
            const denied = resolveDenialCode(result);
            if (denied) {
              return failUnavailable(host, shimId, "shim_skills_get", denied);
            }
            host.log({
              capability: "io.modelcontextprotocol/skills",
              event: "shim_skills_get",
              code: "ok",
            });
            return {
              ok: true,
              shimId,
              result: stripSensitiveSkillResult(result),
              metadata: host.metadata,
            };
          }
          if (requestedTool) {
            return failUnavailable(host, shimId, "shim_skills_get");
          }
        }
        if (
          supportsResources &&
          typeof gate.readSkillResource === "function" &&
          typeof request.skillUri === "string" &&
          request.skillUri.length > 0
        ) {
          const contents = await gate.readSkillResource({
            botId: request.botId,
            serverId: request.serverId,
            uri: request.skillUri,
          });
          const denied = resolveDenialCode(contents);
          if (denied) {
            return failUnavailable(host, shimId, "shim_skills_get", denied);
          }
          host.log({
            capability: "io.modelcontextprotocol/skills",
            event: "shim_skills_get",
            code: "ok",
          });
          return {
            ok: true,
            shimId,
            contents: stripSensitiveSkillResult(contents),
            metadata: host.metadata,
          };
        }
        return failUnavailable(host, shimId, "shim_skills_get");
      }

      if (op === "tools/call") {
        if (
          !supportsTools ||
          typeof gate.callTool !== "function" ||
          typeof request.toolName !== "string" ||
          request.toolName.length === 0
        ) {
          return failUnavailable(host, shimId, "shim_tools_call");
        }
        if (typeof gate.listTools === "function") {
          const tools = normalizeList(await gate.listTools(request.serverId), "tools");
          if (!findMatchingTool(tools, [request.toolName])) {
            return failUnavailable(host, shimId, "shim_tools_call");
          }
        }
        const result = await gate.callTool({
          serverId: request.serverId,
          toolName: request.toolName,
          arguments: request.arguments ?? {},
        });
        const denied = resolveDenialCode(result);
        if (denied) {
          return failUnavailable(host, shimId, "shim_tools_call", denied);
        }
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_tools_call",
          code: "ok",
        });
        return {
          ok: true,
          shimId,
          result: stripSensitiveSkillResult(result),
          metadata: host.metadata,
        };
      }

      if (op === "resources/read") {
        if (
          !supportsResources ||
          typeof gate.readSkillResource !== "function" ||
          typeof request.uri !== "string" ||
          request.uri.length === 0
        ) {
          return failUnavailable(host, shimId, "shim_resources_read");
        }
        const content = await gate.readSkillResource({
          botId: request.botId,
          serverId: request.serverId,
          uri: request.uri,
        });
        const denied = resolveDenialCode(content);
        if (denied) {
          return failUnavailable(host, shimId, "shim_resources_read", denied);
        }
        host.log({
          capability: "io.modelcontextprotocol/skills",
          event: "shim_resources_read",
          code: "ok",
        });
        return {
          ok: true,
          shimId,
          contents: stripSensitiveSkillResult(content),
          metadata: host.metadata,
        };
      }

      return { ok: false, code: "unsupported_operation" };
    },
  };
}
