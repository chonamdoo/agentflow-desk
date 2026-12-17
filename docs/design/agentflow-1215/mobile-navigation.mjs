const depths = ["root", "botDirectory", "projectDetail", "task", "sheet"];
const rule = { always: "true", wide: "wide", never: "false" };
const upper = name => name.replace(/[A-Z]/g, letter => "_" + letter).toUpperCase();

export function mobileNavigation(policy, html) {
  if (!policy || Object.keys(policy).length !== depths.length ||
      depths.some(name => typeof policy[name] !== "string" || !Object.hasOwn(rule, policy[name]))) {
    throw new Error("Invalid mobile navigation policy");
  }
  const block = /^window\.afMobileNavigation = .+;$/gm;
  if ([...html.matchAll(block)].length !== 1) throw new Error("Expected one mobile navigation policy");
  const preview = html.replace(block, () => "window.afMobileNavigation = " + JSON.stringify(policy) + ";");
  const swift = [
    "public enum AgentFlowMobileDepth: Sendable {",
    ...depths.map(name => "    case " + name),
    "",
    "    public func showsTabs(wide: Bool) -> Bool {",
    "        switch self {",
    ...depths.map(name => "        case ." + name + ": " + rule[policy[name]]),
    "        }",
    "    }",
    "}",
    ""
  ].join("\n");
  const kotlin = [
    "package com.agentflow.mobile.core.designsystem.theme",
    "",
    "enum class AgentFlowMobileDepth {",
    "    " + depths.map(upper).join(", ") + ";",
    "",
    "    fun showsTabs(wide: Boolean): Boolean = when (this) {",
    ...depths.map(name => "        " + upper(name) + " -> " + rule[policy[name]]),
    "    }",
    "}",
    ""
  ].join("\n");
  return { preview, swift, kotlin };
}
