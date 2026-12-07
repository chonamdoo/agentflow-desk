import type {
  AgentConfigScope,
  HookEntry,
  HookHandler,
  HookListResponse,
  HookSource,
} from "@codeden/contracts";
import type { AgentConfigApi } from "../feature-apis";

type Group = { matcher?: string; hooks: HookHandler[] };
type Hooks = Record<string, Group[]>;
interface MockFile {
  scope: AgentConfigScope;
  projectId: string | null;
  file: string;
  hooks: Hooks;
}

const HOME = "C:\\Users\\you";
const fileFor = (scope: AgentConfigScope, projectId: string | null) =>
  scope === "user"
    ? `${HOME}\\.claude\\settings.json`
    : `C:\\Code\\${projectId}\\.claude\\settings${scope === "local" ? ".local" : ""}.json`;

function seed(): Map<string, MockFile> {
  const files = new Map<string, MockFile>();
  const add = (scope: AgentConfigScope, projectId: string | null, hooks: Hooks) =>
    files.set(`${scope}:${projectId ?? ""}`, {
      scope,
      projectId,
      file: fileFor(scope, projectId),
      hooks,
    });
  add("user", null, {
    PreToolUse: [
      {
        matcher: "Bash",
        hooks: [{ type: "command", command: "~/.claude/hooks/block-rm-rf.sh", timeout: 10 }],
      },
    ],
    Notification: [{ hooks: [{ type: "command", command: "notify-send 'Claude needs you'" }] }],
  });
  add("project", "p-storefront", {
    PostToolUse: [
      {
        matcher: "Edit|Write",
        hooks: [
          { type: "command", command: "pnpm biome format --write", statusMessage: "Formatting" },
        ],
      },
    ],
    Stop: [{ hooks: [{ type: "prompt", prompt: "Did the agent run the tests?", timeout: 30 }] }],
  });
  return files;
}

const delay = <T>(value: T, ms = 120): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));
const norm = (m: string | null | undefined) => (m ? m : null);

export function mockHooksApi(): Pick<AgentConfigApi, "listHooks"> {
  const files = seed();
  const fileOf = (scope: AgentConfigScope, projectId?: string | null): MockFile => {
    const id = scope === "user" ? null : (projectId ?? null);
    const key = `${scope}:${id ?? ""}`;
    const found = files.get(key) ?? { scope, projectId: id, file: fileFor(scope, id), hooks: {} };
    files.set(key, found);
    return found;
  };

  const list = (projectId: string | null | undefined): HookListResponse => {
    const scopes: AgentConfigScope[] = projectId ? ["user", "project", "local"] : ["user"];
    const sources: HookSource[] = [];
    const hooks: HookEntry[] = [];
    for (const scope of scopes) {
      const f = fileOf(scope, projectId);
      const base = { provider: "claude" as const, scope, projectId: f.projectId, file: f.file };
      sources.push({ ...base, exists: true, disableAllHooks: false });
      for (const [event, groups] of Object.entries(f.hooks)) {
        groups.forEach((g, groupIndex) => {
          g.hooks.forEach((handler, handlerIndex) => {
            hooks.push({
              ...base,
              event,
              matcher: norm(g.matcher),
              handler,
              enabled: true,
              groupIndex,
              handlerIndex,
            });
          });
        });
      }
    }
    return { sources, hooks };
  };

  return {
    listHooks: (projectId) => delay(list(projectId)),
  };
}
