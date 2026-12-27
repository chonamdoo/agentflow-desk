import {
  type CapabilityUnavailableReason,
  capabilityState,
  type Project,
  type ProjectExecutionBackend,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { ExperimentalBadge } from "@/components/factory/autonomy-dialog";
import { Segmented, SettingsSection } from "@/components/settings/settings-ui";
import { useClient } from "@/lib/api";
import { useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useProjectActions } from "@/lib/project-actions";

const REASON_KEYS = {
  not_built: "settings.features.reasonNotBuilt",
  unsupported_platform: "settings.features.reasonUnsupportedPlatform",
  missing_dependency: "settings.features.reasonMissingRuntime",
  disabled: "settings.features.reasonDisabled",
} as const satisfies Record<CapabilityUnavailableReason, string>;

const HOST_CAPABILITIES = [
  ["host.managed_coding_worker", "execution.managedWorker"],
  ["host.mobile_qa", "execution.mobileQa"],
] as const;

function HostFacts() {
  const { t } = useI18n();
  const capabilities = useCapabilities();
  if (!capabilities) return null;
  const rows: [string, string][] = [];
  if (capabilities.os) {
    rows.push([
      t("execution.host"),
      [capabilities.os, capabilities.arch].filter(Boolean).join(" · "),
    ]);
  }
  if (capabilities.sshAttachEnabled !== undefined) {
    rows.push([
      t("execution.sshAttach"),
      t(capabilities.sshAttachEnabled ? "execution.on" : "execution.off"),
    ]);
  }
  for (const [id, label] of HOST_CAPABILITIES) {
    if (!(id in capabilities.items)) continue;
    const state = capabilityState(capabilities, id);
    rows.push([
      t(label),
      state.state === "available" ? t("execution.available") : t(REASON_KEYS[state.reason]),
    ]);
  }
  if (rows.length === 0) return null;
  return (
    <dl
      data-testid="execution-host"
      className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s3u)] gap-y-[var(--s1u)] border-t border-border pt-[var(--s3u)] text-2xs"
    >
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-muted-foreground">{label}</dt>
          <dd className="break-words">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/**
 * Project page > Settings: where the project's new agent sessions run (`Project.execution`,
 * `docs/remote-runners.md` §5). This machine (worktrees) or, experimentally, a Docker container
 * per session. Docker can't be picked while it isn't available, or for a project that isn't on
 * GitHub, and the reason is shown.
 */
export function ProjectExecution({ project }: { project: Project }) {
  const client = useClient();
  const { t } = useI18n();
  const { setExecutionBackend } = useProjectActions();
  const backends = useQuery({
    queryKey: ["execution", "backends", project.id, project.kind],
    queryFn: () => client.executionBackends({ projectId: project.id }),
    retry: false,
    staleTime: 30_000,
  });
  const byId = (id: ProjectExecutionBackend) =>
    backends.data?.backends.find((b) => (b.id ?? b.backend) === id);
  const local = byId("local");
  const docker = byId("docker");
  const current = project.execution?.backend ?? "local";
  const blocked = !docker?.available;
  const reason = docker
    ? [docker.reason, docker.fix].filter(Boolean).join(". ")
    : t(backends.isPending ? "execution.checking" : "execution.checkFailed");

  return (
    <SettingsSection title={t("execution.title")} description={t("execution.description")}>
      <div className="space-y-3 px-4 py-3.5">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-[length:var(--t-ui)] font-medium">
            {t("execution.agentSessions")}
            {current === "docker" && <ExperimentalBadge />}
          </div>
          <div className="mt-0.5 text-2xs leading-relaxed text-muted-foreground">
            {t(current === "docker" ? "execution.dockerHelp" : "execution.localHelp")}
          </div>
        </div>
        <Segmented<ProjectExecutionBackend>
          value={current}
          onChange={(backend) => {
            if (backend !== current) void setExecutionBackend(project, backend);
          }}
          options={[
            { value: "local", label: local?.label ?? t("execution.thisMachine") },
            {
              value: "docker",
              label: t("execution.experimental", { name: docker?.label ?? "Docker" }),
              disabled: blocked && current !== "docker",
              title: blocked ? reason : undefined,
            },
          ]}
        />
        {blocked && (
          <p
            className="break-words text-2xs text-[var(--refusal)]"
            data-testid="docker-unavailable"
          >
            {reason}
          </p>
        )}
        <HostFacts />
      </div>
    </SettingsSection>
  );
}
