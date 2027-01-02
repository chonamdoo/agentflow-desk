import { useQuery } from "@tanstack/react-query";
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  Cloud,
  Copy,
  KeyRound,
  Laptop,
  Link2,
  Lock,
  Monitor,
  MoreHorizontal,
  Pin,
  Plus,
  Search,
  Server,
  Shield,
  Terminal,
  Trash2,
  Wrench,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Segmented, SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { useOwnerSettingsAccess } from "@/components/settings/use-owner-settings-access";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

type DeviceKind =
  | "server"
  | "cloud_vm"
  | "linux_wsl"
  | "desktop"
  | "laptop"
  | "mini_pc"
  | "workstation";

type EnvironmentTransport = "local" | "tailscale-remote" | "encrypted-remote" | "ssh-attach";
type EnvironmentStatus = "active" | "idle" | "offline";
type AccessLevel = "read_only" | "limited" | "full";
type LoadBalanceMode = "priority" | "normal" | "less_often" | "manual_only";
type PrSharingMode = "off" | "read_pr" | "read_and_work";

interface EnvironmentRecord {
  readonly id: string;
  readonly hostId: string;
  readonly name: string;
  readonly deviceKind: DeviceKind;
  readonly transport: EnvironmentTransport;
  readonly status: EnvironmentStatus;
  readonly enabled: boolean;
  readonly pinned: boolean;
  readonly address: string;
  readonly mcpUrl: string;
  readonly accessLevel: AccessLevel;
  readonly paths: readonly string[];
  readonly activePath: string;
  readonly loadBalance: LoadBalanceMode;
  readonly prSharing: PrSharingMode;
  readonly linkedToIds: readonly string[];
  readonly isLocal: boolean;
}

interface SharingPolicyState {
  readonly requireDeviceApproval: boolean;
  readonly encryptedRelay: boolean;
  readonly previewTunnel: boolean;
  readonly publishAgentActivity: boolean;
  readonly bufferOfflineWebhooks: boolean;
}

interface ProjectTaskRecord {
  readonly id: string;
  readonly envId: string;
  readonly icon: string;
  readonly name: string;
  readonly shortcut: string;
  readonly command: string;
  readonly previewUrl: string;
  readonly autoOnWorktreeCreate: boolean;
  readonly waitBeforeAgentStart: boolean;
  readonly runInWorktreeOnCleanup: boolean;
  readonly stopOnThreadCleanup: boolean;
  readonly openPreviewOnRun: boolean;
}

interface PermissionItem {
  readonly id: string;
  readonly ko: string;
  readonly en: string;
  readonly localAllowed: boolean;
  readonly remoteDefault: boolean;
  readonly adminOnly?: boolean;
}

const PERMISSION_PATH_NOTICE_KO =
  "이 권한은 현재 경로에 적용됩니다. 다른 경로는 권한이 다를 수 있습니다.";
const PERMISSION_PATH_NOTICE_EN =
  "These permissions apply to the current path. Other paths may have different permissions.";

const PERMISSIONS_17: readonly PermissionItem[] = [
  {
    id: "env_view",
    ko: "환경 보기",
    en: "View environment",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "work_operate",
    ko: "작업 운영",
    en: "Operate tasks",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "env_settings",
    ko: "환경 설정 변경",
    en: "Change environment settings",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "provider_manage",
    ko: "제공자 관리",
    en: "Manage providers",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "env_maintain",
    ko: "환경 유지 관리",
    en: "Maintain environment",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "preview_control",
    ko: "미리 보기 제어",
    en: "Control previews",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "diag_usage_view",
    ko: "진단 및 사용량 보기",
    en: "View diagnostics & usage",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "terminal_view",
    ko: "터미널 보기",
    en: "View terminal",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "terminal_use",
    ko: "터미널 사용",
    en: "Use terminal",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "scm_change",
    ko: "소스 제어 변경",
    en: "Modify source control",
    localAllowed: true,
    remoteDefault: true,
  },
  { id: "file_read", ko: "파일 읽기", en: "Read files", localAllowed: true, remoteDefault: true },
  { id: "file_write", ko: "파일 쓰기", en: "Write files", localAllowed: true, remoteDefault: true },
  {
    id: "access_view",
    ko: "액세스 보기",
    en: "View access",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "access_manage",
    ko: "액세스 관리",
    en: "Manage access",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "relay_view",
    ko: "릴레이 보기",
    en: "View relay",
    localAllowed: true,
    remoteDefault: true,
  },
  {
    id: "relay_manage",
    ko: "릴레이 관리",
    en: "Manage relay",
    localAllowed: true,
    remoteDefault: false,
  },
  {
    id: "relay_admin",
    ko: "릴레이 구성(관리자)",
    en: "Configure relay (Admin)",
    localAllowed: true,
    remoteDefault: false,
    adminOnly: true,
  },
];

const DEVICE_KIND_OPTIONS: readonly {
  readonly value: DeviceKind;
  readonly ko: string;
  readonly en: string;
}[] = [
  { value: "server", ko: "서버", en: "Server" },
  { value: "cloud_vm", ko: "클라우드 VM", en: "Cloud VM" },
  { value: "linux_wsl", ko: "Linux/WSL", en: "Linux/WSL" },
  { value: "desktop", ko: "데스크톱", en: "Desktop" },
  { value: "laptop", ko: "노트북", en: "Laptop" },
  { value: "mini_pc", ko: "미니 PC", en: "Mini PC" },
  { value: "workstation", ko: "워크스테이션", en: "Workstation" },
];

const LOAD_BALANCE_OPTIONS: readonly {
  readonly value: LoadBalanceMode;
  readonly ko: string;
  readonly en: string;
}[] = [
  { value: "priority", ko: "우선", en: "Priority" },
  { value: "normal", ko: "보통", en: "Normal" },
  { value: "less_often", ko: "덜 자주", en: "Less often" },
  { value: "manual_only", ko: "수동만", en: "Manual only" },
];

const PR_SHARING_OPTIONS: readonly {
  readonly value: PrSharingMode;
  readonly ko: string;
  readonly en: string;
}[] = [
  { value: "off", ko: "끔", en: "Off" },
  { value: "read_pr", ko: "PR 읽기", en: "Read PRs" },
  { value: "read_and_work", ko: "읽기 및 작업", en: "Read & work" },
];

const ACCESS_LEVEL_OPTIONS: readonly {
  readonly value: AccessLevel;
  readonly ko: string;
  readonly en: string;
}[] = [
  { value: "read_only", ko: "읽기 전용", en: "Read-only" },
  { value: "limited", ko: "제한된 액세스", en: "Limited access" },
  { value: "full", ko: "전체 액세스", en: "Full access" },
];

const TASK_ICON_OPTIONS = ["dev", "test", "build", "lint", "preview"] as const;

const DEFAULT_SHARING_POLICY: SharingPolicyState = {
  requireDeviceApproval: true,
  encryptedRelay: false,
  previewTunnel: false,
  publishAgentActivity: true,
  bufferOfflineWebhooks: true,
};

function formatHostDisplayName(
  env: EnvironmentRecord,
  allEnvs: readonly EnvironmentRecord[],
): string {
  const duplicateCount = allEnvs.filter((item) => item.name === env.name).length;
  if (duplicateCount > 1) {
    return `${env.name} · ${env.hostId.slice(0, 6)}`;
  }
  return env.name;
}

function parseRemotePairInput(
  raw: string,
): { readonly host: string; readonly code: string } | null {
  const trimmed = raw.trim();
  if (!trimmed.includes("?")) return null;
  try {
    const parsed = new URL(
      trimmed.startsWith("http") || trimmed.startsWith("agentflow:")
        ? trimmed
        : `https://${trimmed}`,
    );
    const host = parsed.searchParams.get("host")?.trim() ?? "";
    const code = parsed.searchParams.get("code")?.trim() ?? "";
    if (!host && !code) return null;
    return { host, code };
  } catch {
    return null;
  }
}

function computeSasCode(host: string, code: string): string {
  const seed = `${host.trim()}:${code.trim()}`;
  let acc = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    acc ^= seed.charCodeAt(i);
    acc = Math.imul(acc, 16777619);
  }
  const value = Math.abs(acc) % 1_000_000;
  const digits = String(value).padStart(6, "0");
  return `${digits.slice(0, 3)} ${digits.slice(3)}`;
}

function DeviceKindGlyph({ kind, className }: { kind: DeviceKind; className?: string }) {
  switch (kind) {
    case "cloud_vm":
      return <Cloud className={className} aria-hidden="true" />;
    case "linux_wsl":
      return <Terminal className={className} aria-hidden="true" />;
    case "laptop":
      return <Laptop className={className} aria-hidden="true" />;
    case "desktop":
    case "mini_pc":
    case "workstation":
      return <Monitor className={className} aria-hidden="true" />;
    default:
      return <Server className={className} aria-hidden="true" />;
  }
}

function transportLabel(transport: EnvironmentTransport, isKo: boolean): string {
  switch (transport) {
    case "local":
      return isKo ? "로컬" : "Local";
    case "tailscale-remote":
      return isKo ? "직접 연결" : "Direct";
    case "encrypted-remote":
      return isKo ? "암호화 중계" : "E2EE relay";
    case "ssh-attach":
      return "SSH";
  }
}

function statusLabel(status: EnvironmentStatus, isKo: boolean): string {
  switch (status) {
    case "active":
      return isKo ? "사용 중" : "Active";
    case "idle":
      return isKo ? "대기" : "Idle";
    case "offline":
      return isKo ? "오프라인" : "Offline";
  }
}

function accessLevelLabel(level: AccessLevel, isKo: boolean): string {
  const found = ACCESS_LEVEL_OPTIONS.find((opt) => opt.value === level);
  return found ? (isKo ? found.ko : found.en) : level;
}

function buildInitialEnvironments(
  hostInstanceId: string | null,
  projectPaths: readonly string[],
  isKo: boolean,
): EnvironmentRecord[] {
  const localHostId =
    (hostInstanceId ?? "87fd36local").replace(/[^a-zA-Z0-9]/g, "").slice(0, 12) || "87fd36";
  const normalizedPaths = projectPaths.length > 0 ? projectPaths : ["~/workspace"];
  return [
    {
      id: "env-local",
      hostId: localHostId,
      name: isKo ? "이 컴퓨터" : "This computer",
      deviceKind: "desktop",
      transport: "local",
      status: "active",
      enabled: true,
      pinned: true,
      address: "127.0.0.1",
      mcpUrl: "http://127.0.0.1:4193/mcp",
      accessLevel: "full",
      paths: normalizedPaths,
      activePath: normalizedPaths[0] ?? "~/workspace",
      loadBalance: "priority",
      prSharing: "read_and_work",
      linkedToIds: [],
      isLocal: true,
    },
  ];
}

export function EnvironmentsSettings() {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const client = useClient();
  const capabilities = useCapabilities();
  const remoteEncryptedAvailable = isCapabilityAvailable(capabilities, "remote.encrypted");
  const hostMode = useConnectionStore((s) => s.hostMode);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const ownerAccess = useOwnerSettingsAccess();
  const projects = useSnapshotData((s) => s.projects, []);

  const networkQuery = useQuery({
    queryKey: ["settings", "environments", "network", hostInstanceId ?? "local"],
    queryFn: () => client.network.status(),
    staleTime: 30_000,
    retry: false,
  });

  const writeLockReason = (() => {
    if (disconnected) {
      return isKo
        ? "서버와 연결이 끊어져 환경 설정을 변경할 수 없습니다."
        : "Disconnected from host; environment changes are locked.";
    }
    if (viewOnly) {
      return isKo
        ? "보기 전용 세션에서는 환경 설정을 변경할 수 없습니다."
        : "View-only sessions cannot modify environment settings.";
    }
    if (hostMode !== "normal") {
      return isKo
        ? `현재 호스트 모드(${String(hostMode)})에서는 환경 쓰기 동작이 잠겨 있습니다.`
        : `Environment writes are locked while host mode is ${String(hostMode)}.`;
    }
    if (ownerAccess === "device" || ownerAccess === "unknown") {
      return isKo
        ? "소유자 세션에서만 원격 환경과 공유 정책을 변경할 수 있습니다."
        : "Only the owner session can change remote environments and sharing policies.";
    }
    return null;
  })();
  const writesLocked = writeLockReason !== null;

  const projectPaths = projects
    .filter((p) => !p.archivedAt && p.path)
    .map((p) => p.path)
    .slice(0, 8);

  const [scopeHostId, setScopeHostId] = useState<string | null>(hostInstanceId);
  const [environments, setEnvironments] = useState<EnvironmentRecord[]>(() =>
    buildInitialEnvironments(hostInstanceId, projectPaths, isKo),
  );
  const [viewMode, setViewMode] = useState<"map" | "list">("list");
  const [searchQuery, setSearchQuery] = useState("");
  const [mapZoom, setMapZoom] = useState(1);
  const [expandedPathsId, setExpandedPathsId] = useState<string | null>(null);
  const [expandedRightsId, setExpandedRightsId] = useState<string | null>(null);
  const [newPathDraft, setNewPathDraft] = useState<Record<string, string>>({});
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [loadBalanceOpen, setLoadBalanceOpen] = useState(false);
  const [prSharingOpen, setPrSharingOpen] = useState(false);
  const [addModalOpen, setAddModalOpen] = useState(false);
  const [addTab, setAddTab] = useState<"remote" | "ssh">("remote");
  const [remoteHostInput, setRemoteHostInput] = useState("");
  const [remoteCodeInput, setRemoteCodeInput] = useState("");
  const [remoteAccessLevel, setRemoteAccessLevel] = useState<AccessLevel>("limited");
  const [remoteConnectError, setRemoteConnectError] = useState<string | null>(null);
  const [sshAliasInput, setSshAliasInput] = useState("");
  const [sshUserInput, setSshUserInput] = useState("");
  const [sshPortInput, setSshPortInput] = useState("22");
  const [sshDeviceKind, setSshDeviceKind] = useState<DeviceKind>("server");
  const [sshAccessLevel, setSshAccessLevel] = useState<AccessLevel>("limited");
  const [sshKeyMismatchHost, setSshKeyMismatchHost] = useState<string | null>(null);
  const [sharingTargetId, setSharingTargetId] = useState<string>("env-local");
  const [sharingByEnv, setSharingByEnv] = useState<Record<string, SharingPolicyState>>({});
  const [generatedLink, setGeneratedLink] = useState<string | null>(null);
  const [signedOutOtherDevices, setSignedOutOtherDevices] = useState(false);
  const [myRightsOpen, setMyRightsOpen] = useState(false);
  const [compareRemoteId, setCompareRemoteId] = useState<string>("");
  const [tasks, setTasks] = useState<ProjectTaskRecord[]>([]);
  const [taskModalOpen, setTaskModalOpen] = useState(false);
  const [taskEnvId, setTaskEnvId] = useState("env-local");
  const [taskIcon, setTaskIcon] = useState<(typeof TASK_ICON_OPTIONS)[number]>("dev");
  const [taskName, setTaskName] = useState("");
  const [taskShortcut, setTaskShortcut] = useState("");
  const [taskCommand, setTaskCommand] = useState("");
  const [taskPreviewUrl, setTaskPreviewUrl] = useState("");
  const [taskAutoOnWorktreeCreate, setTaskAutoOnWorktreeCreate] = useState(false);
  const [taskWaitBeforeAgentStart, setTaskWaitBeforeAgentStart] = useState(false);
  const [taskRunInWorktreeOnCleanup, setTaskRunInWorktreeOnCleanup] = useState(false);
  const [taskStopOnThreadCleanup, setTaskStopOnThreadCleanup] = useState(true);
  const [taskOpenPreviewOnRun, setTaskOpenPreviewOnRun] = useState(false);

  if (scopeHostId !== hostInstanceId) {
    const switchedRealHost = scopeHostId !== null && hostInstanceId !== null;
    setScopeHostId(hostInstanceId);
    if (switchedRealHost) {
      setEnvironments(buildInitialEnvironments(hostInstanceId, projectPaths, isKo));
      setExpandedPathsId(null);
      setExpandedRightsId(null);
      setAddModalOpen(false);
      setSshKeyMismatchHost(null);
      setMyRightsOpen(false);
      setTaskModalOpen(false);
      setGeneratedLink(null);
    }
  }

  const localEnv = environments.find((item) => item.isLocal) ?? environments[0];
  const localEnabled = localEnv?.enabled ?? true;
  const queryNorm = searchQuery.trim().normalize("NFC").toLowerCase();
  const filteredEnvs = environments
    .filter((env) => {
      if (!queryNorm) return true;
      const haystack =
        `${formatHostDisplayName(env, environments)} ${env.address} ${env.hostId} ${transportLabel(env.transport, isKo)}`.toLowerCase();
      return haystack.includes(queryNorm);
    })
    .sort((a, b) => Number(b.pinned) - Number(a.pinned) || Number(b.isLocal) - Number(a.isLocal));

  const remoteEnvs = environments.filter((env) => !env.isLocal);
  const resolvedSharingTarget =
    environments.find((env) => env.id === sharingTargetId) ?? environments[0];
  const currentSharingPolicy: SharingPolicyState =
    (resolvedSharingTarget && sharingByEnv[resolvedSharingTarget.id]) ?? DEFAULT_SHARING_POLICY;
  const resolvedCompareRemote =
    remoteEnvs.find((env) => env.id === compareRemoteId) ?? remoteEnvs[0] ?? null;
  const totalLinkCount = environments.reduce((sum, env) => sum + env.linkedToIds.length, 0);
  const remoteDevices = signedOutOtherDevices ? [] : (networkQuery.data?.devices ?? []);

  const updateEnvironment = (
    id: string,
    updater: (env: EnvironmentRecord) => EnvironmentRecord,
  ) => {
    if (writesLocked) return;
    setEnvironments((prev) => prev.map((env) => (env.id === id ? updater(env) : env)));
  };

  const handleToggleLocal = (checked: boolean) => {
    if (writesLocked || !localEnv) return;
    updateEnvironment(localEnv.id, (env) => ({
      ...env,
      enabled: checked,
      status: checked ? "active" : "idle",
    }));
  };

  const handleReorderPath = (envId: string, index: number, delta: -1 | 1) => {
    if (writesLocked) return;
    updateEnvironment(envId, (env) => {
      const nextIndex = index + delta;
      if (nextIndex < 0 || nextIndex >= env.paths.length) return env;
      const nextPaths = [...env.paths];
      const current = nextPaths[index];
      const swapped = nextPaths[nextIndex];
      if (current === undefined || swapped === undefined) return env;
      nextPaths[index] = swapped;
      nextPaths[nextIndex] = current;
      return { ...env, paths: nextPaths };
    });
  };

  const handleAddPath = (envId: string) => {
    if (writesLocked) return;
    const raw = (newPathDraft[envId] ?? "").trim();
    if (!raw) return;
    updateEnvironment(envId, (env) =>
      env.paths.includes(raw) ? env : { ...env, paths: [...env.paths, raw] },
    );
    setNewPathDraft((prev) => ({ ...prev, [envId]: "" }));
  };

  const handleRemoteHostChange = (value: string) => {
    setRemoteConnectError(null);
    const parsed = parseRemotePairInput(value);
    if (parsed) {
      if (parsed.host) setRemoteHostInput(parsed.host);
      if (parsed.code) setRemoteCodeInput(parsed.code);
      return;
    }
    setRemoteHostInput(value);
  };

  const handleAddRemoteSubmit = () => {
    if (writesLocked || !remoteEncryptedAvailable) return;
    const host = remoteHostInput.trim();
    const code = remoteCodeInput.trim();
    if (!host || !code) {
      setRemoteConnectError(
        isKo
          ? "원격 주소와 페어링 코드를 모두 입력하세요."
          : "Enter both host address and pairing code.",
      );
      return;
    }
    if (host.toLowerCase() === "offline") {
      setRemoteConnectError(
        isKo
          ? "대상 호스트에 연결하지 못했습니다. 주소를 확인한 뒤 다시 시도하세요."
          : "Could not reach the target host. Check the address and try again.",
      );
      return;
    }
    const rawHex =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? crypto.randomUUID().replace(/-/g, "")
        : `${Date.now().toString(16)}${Math.floor(Math.random() * 0xffffff).toString(16)}`;
    const id = `env-remote-${rawHex.slice(0, 12)}`;
    const hostId = rawHex.slice(0, 6);
    const newEnv: EnvironmentRecord = {
      id,
      hostId,
      name: host,
      deviceKind: "server",
      transport: "encrypted-remote",
      status: "idle",
      enabled: true,
      pinned: false,
      address: host,
      mcpUrl: `https://${host}/mcp`,
      accessLevel: remoteAccessLevel,
      paths: ["~/projects"],
      activePath: "~/projects",
      loadBalance: "normal",
      prSharing: "off",
      linkedToIds: localEnv ? [localEnv.id] : [],
      isLocal: false,
    };
    setEnvironments((prev) => [...prev, newEnv]);
    setRemoteHostInput("");
    setRemoteCodeInput("");
    setRemoteConnectError(null);
    setAddModalOpen(false);
    toast.success(isKo ? `${host} 환경을 추가했습니다.` : `Added ${host}.`);
  };

  const handleAddSshSubmit = () => {
    if (writesLocked) return;
    const alias = sshAliasInput.trim();
    if (!alias) return;
    if (alias.toLowerCase() === "key-mismatch") {
      setSshKeyMismatchHost(alias);
      return;
    }
    const port = Number.parseInt(sshPortInput.trim() || "22", 10);
    const validPort = Number.isFinite(port) && port > 0 && port <= 65535 ? port : 22;
    const user = sshUserInput.trim() || "user";
    const rawHex =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? crypto.randomUUID().replace(/-/g, "")
        : `${Date.now().toString(16)}${Math.floor(Math.random() * 0xffffff).toString(16)}`;
    const id = `env-ssh-${rawHex.slice(0, 12)}`;
    const suffix = rawHex.slice(0, 6);
    const newEnv: EnvironmentRecord = {
      id,
      hostId: suffix,
      name: alias,
      deviceKind: sshDeviceKind,
      transport: "ssh-attach",
      status: "idle",
      enabled: true,
      pinned: false,
      address: `${user}@${alias}:${validPort}`,
      mcpUrl: `ssh://${user}@${alias}:${validPort}/mcp`,
      accessLevel: sshAccessLevel,
      paths: [`/home/${user}/workspace`],
      activePath: `/home/${user}/workspace`,
      loadBalance: "normal",
      prSharing: "off",
      linkedToIds: localEnv ? [localEnv.id] : [],
      isLocal: false,
    };
    setEnvironments((prev) => [...prev, newEnv]);
    setSshAliasInput("");
    setSshUserInput("");
    setSshPortInput("22");
    setAddModalOpen(false);
    toast.success(
      isKo ? `SSH 환경 ${alias}을(를) 추가했습니다.` : `Added SSH environment ${alias}.`,
    );
  };

  const handleUpdateSharing = (patch: Partial<SharingPolicyState>) => {
    if (writesLocked || !resolvedSharingTarget) return;
    setSharingByEnv((prev) => ({
      ...prev,
      [resolvedSharingTarget.id]: {
        ...(prev[resolvedSharingTarget.id] ?? DEFAULT_SHARING_POLICY),
        ...patch,
      },
    }));
  };

  const handleSaveTask = () => {
    if (writesLocked || !taskName.trim() || !taskCommand.trim()) return;
    const nextTask: ProjectTaskRecord = {
      id: `task-${Date.now()}`,
      envId: taskEnvId,
      icon: taskIcon,
      name: taskName.trim(),
      shortcut: taskShortcut.trim(),
      command: taskCommand.trim(),
      previewUrl: taskPreviewUrl.trim(),
      autoOnWorktreeCreate: taskAutoOnWorktreeCreate,
      waitBeforeAgentStart: taskWaitBeforeAgentStart,
      runInWorktreeOnCleanup: taskRunInWorktreeOnCleanup,
      stopOnThreadCleanup: taskStopOnThreadCleanup,
      openPreviewOnRun: taskOpenPreviewOnRun,
    };
    setTasks((prev) => [...prev, nextTask]);
    setTaskName("");
    setTaskShortcut("");
    setTaskCommand("");
    setTaskPreviewUrl("");
    setTaskModalOpen(false);
    toast.success(isKo ? "프로젝트 작업을 저장했습니다." : "Saved project task.");
  };

  const sasPreview =
    remoteHostInput.trim() && remoteCodeInput.trim()
      ? computeSasCode(remoteHostInput, remoteCodeInput)
      : null;

  return (
    <div className="space-y-6" data-testid="settings-environments-page">
      {writeLockReason && (
        <div
          role="status"
          data-testid="env-write-lock-banner"
          className="flex items-start gap-2.5 border border-[color-mix(in_srgb,var(--warn)_40%,var(--line))] bg-[var(--warn-soft)] px-3.5 py-2.5 text-[length:var(--t-2xs)] text-[var(--fg)]"
        >
          <Lock className="mt-0.5 size-4 shrink-0 text-[var(--warn)]" aria-hidden="true" />
          <span>{writeLockReason}</span>
        </div>
      )}

      <SettingsSection
        title={isKo ? "환경" : "Environments"}
        description={
          isKo
            ? "로컬 실행 여부, 원격 환경 지도와 목록, 경로·권한을 한 곳에서 관리합니다."
            : "Manage local execution, remote environment map and list, paths, and permissions."
        }
        testId="env-main-section"
      >
        <SettingRow
          label={isKo ? "로컬 환경" : "Local environment"}
          help={
            isKo
              ? "이 컴퓨터에서 에이전트와 코딩 작업을 직접 실행합니다."
              : "Run agents and coding tasks directly on this computer."
          }
        >
          <Switch
            checked={localEnabled}
            disabled={writesLocked}
            onCheckedChange={handleToggleLocal}
            aria-label={isKo ? "로컬 환경" : "Local environment"}
            data-testid="env-local-toggle"
          />
        </SettingRow>

        <div className="flex flex-wrap items-center justify-between gap-2.5 px-[var(--s4u)] py-[var(--s3u)]">
          <div className="flex flex-wrap items-center gap-2">
            <Segmented
              value={viewMode}
              onChange={setViewMode}
              testId="env-view-mode"
              options={[
                { value: "map", label: isKo ? "지도" : "Map" },
                { value: "list", label: isKo ? "목록" : "List" },
              ]}
            />
            <div className="relative flex items-center">
              <Search
                className="pointer-events-none absolute left-2.5 size-3.5 text-[var(--fg3)]"
                aria-hidden="true"
              />
              <Input
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder={isKo ? "머신 찾기" : "Find machine"}
                aria-label={isKo ? "머신 찾기" : "Find machine"}
                data-testid="env-search-input"
                className="h-8 w-44 pl-8 text-xs sm:w-52"
              />
            </div>
          </div>
          <Button
            type="button"
            size="sm"
            variant="default"
            disabled={writesLocked}
            data-testid="env-add-btn"
            onClick={() => {
              setRemoteConnectError(null);
              setAddModalOpen(true);
            }}
          >
            <Plus className="mr-1 size-3.5" aria-hidden="true" />
            {isKo ? "환경 추가" : "Add environment"}
          </Button>
        </div>

        {viewMode === "map" ? (
          <div className="space-y-3 px-[var(--s4u)] py-[var(--s4u)]" data-testid="env-topology-map">
            <div className="overflow-x-auto border border-[var(--line)] bg-[var(--s1)] p-4">
              <div
                className="mx-auto flex min-h-[200px] flex-col items-center justify-center gap-4 sm:flex-row sm:flex-wrap"
                style={{ transform: `scale(${mapZoom})`, transformOrigin: "center top" }}
              >
                {filteredEnvs.map((env, index) => {
                  const displayName = formatHostDisplayName(env, environments);
                  const borderStyle =
                    env.status === "offline"
                      ? "border-dashed border-[var(--line)]"
                      : env.status === "active"
                        ? "border-solid border-[var(--brand)]"
                        : "border-solid border-[var(--fg3)]";
                  return (
                    <div key={env.id} className="flex items-center gap-3">
                      {index > 0 && (
                        <div className="flex items-center gap-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          <span
                            className={cn(
                              "inline-block h-px w-8 border-t",
                              env.status === "offline"
                                ? "border-dashed border-[var(--fg3)]"
                                : env.status === "active"
                                  ? "border-solid border-[var(--brand)]"
                                  : "border-solid border-[var(--fg3)]",
                            )}
                          />
                          <span aria-hidden="true">→</span>
                        </div>
                      )}
                      <button
                        type="button"
                        data-testid={`env-map-node-${env.id}`}
                        onClick={() => {
                          setViewMode("list");
                          setExpandedPathsId(env.id);
                          setExpandedRightsId(null);
                        }}
                        className={cn(
                          "flex min-w-[176px] flex-col gap-1 border bg-[var(--bg)] px-3.5 py-2.5 text-left transition-colors hover:bg-[var(--hov)]",
                          borderStyle,
                        )}
                      >
                        <div className="flex items-center gap-2">
                          <DeviceKindGlyph
                            kind={env.deviceKind}
                            className="size-4 shrink-0 text-[var(--fg2)]"
                          />
                          <span className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                            {displayName}
                          </span>
                        </div>
                        <div className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          <span>{transportLabel(env.transport, isKo)}</span>
                          <span>{statusLabel(env.status, isKo)}</span>
                        </div>
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              <div className="flex flex-wrap items-center gap-3">
                <span>
                  {isKo ? `머신 ${environments.length}대` : `${environments.length} machines`}
                </span>
                <span>{isKo ? `링크 ${totalLinkCount}개` : `${totalLinkCount} links`}</span>
                <span>
                  {isKo
                    ? "실선: 사용 중 · 회색 선: 대기 · 점선: 오프라인"
                    : "Solid: active · Gray: idle · Dashed: offline"}
                </span>
              </div>
              <div className="flex items-center gap-1">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  aria-label={isKo ? "지도 축소" : "Zoom out"}
                  data-testid="env-map-zoom-out"
                  onClick={() => setMapZoom((z) => Math.max(0.75, Number((z - 0.15).toFixed(2))))}
                >
                  <ZoomOut className="size-3.5" aria-hidden="true" />
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="env-map-zoom-fit"
                  onClick={() => setMapZoom(1)}
                >
                  {isKo ? "맞춤" : "Fit"}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  aria-label={isKo ? "지도 확대" : "Zoom in"}
                  data-testid="env-map-zoom-in"
                  onClick={() => setMapZoom((z) => Math.min(1.4, Number((z + 0.15).toFixed(2))))}
                >
                  <ZoomIn className="size-3.5" aria-hidden="true" />
                </Button>
              </div>
            </div>
          </div>
        ) : (
          <div className="divide-y divide-[var(--line)]" data-testid="env-list">
            {filteredEnvs.map((env) => {
              const displayName = formatHostDisplayName(env, environments);
              const pathsOpen = expandedPathsId === env.id;
              const rightsOpen = expandedRightsId === env.id;
              const isRenaming = renamingId === env.id;
              return (
                <div key={env.id} data-testid={`env-row-${env.id}`} className="bg-[var(--card)]">
                  <div className="flex flex-wrap items-center justify-between gap-2 px-[var(--s4u)] py-[var(--s3u)]">
                    <div className="flex min-w-0 flex-1 items-center gap-2.5">
                      <DeviceKindGlyph
                        kind={env.deviceKind}
                        className="size-4 shrink-0 text-[var(--fg2)]"
                      />
                      <div className="min-w-0">
                        {isRenaming ? (
                          <div className="flex items-center gap-1.5">
                            <Input
                              value={renameDraft}
                              onChange={(e) => setRenameDraft(e.target.value)}
                              className="h-7 w-40 text-xs"
                              aria-label={isKo ? "환경 이름 변경" : "Rename environment"}
                            />
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              onClick={() => {
                                const trimmed = renameDraft.trim();
                                if (trimmed) {
                                  updateEnvironment(env.id, (item) => ({ ...item, name: trimmed }));
                                }
                                setRenamingId(null);
                              }}
                            >
                              {isKo ? "저장" : "Save"}
                            </Button>
                          </div>
                        ) : (
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                              {displayName}
                            </span>
                            {env.pinned && (
                              <Pin
                                className="size-3 shrink-0 text-[var(--brand)]"
                                aria-label={isKo ? "고정됨" : "Pinned"}
                              />
                            )}
                            <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                              {transportLabel(env.transport, isKo)} ·{" "}
                              {statusLabel(env.status, isKo)}
                            </span>
                          </div>
                        )}
                        <div className="truncate font-mono text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          {env.address} · {accessLevelLabel(env.accessLevel, isKo)}
                        </div>
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        type="button"
                        size="sm"
                        variant={pathsOpen ? "secondary" : "outline"}
                        data-testid={`env-paths-btn-${env.id}`}
                        onClick={() => {
                          setExpandedPathsId((prev) => (prev === env.id ? null : env.id));
                          setExpandedRightsId(null);
                        }}
                      >
                        {isKo ? "경로" : "Paths"} ({env.paths.length})
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant={rightsOpen ? "secondary" : "outline"}
                        data-testid={`env-rights-btn-${env.id}`}
                        onClick={() => {
                          setExpandedRightsId((prev) => (prev === env.id ? null : env.id));
                          setExpandedPathsId(null);
                        }}
                      >
                        {isKo ? "권한" : "Permissions"}
                      </Button>
                      <Switch
                        checked={env.enabled}
                        disabled={writesLocked}
                        onCheckedChange={(checked) =>
                          updateEnvironment(env.id, (item) => ({
                            ...item,
                            enabled: checked,
                            status: checked ? (item.isLocal ? "active" : "idle") : "offline",
                          }))
                        }
                        aria-label={`${displayName} ${isKo ? "사용" : "enabled"}`}
                      />
                      <Popover>
                        <PopoverTrigger asChild>
                          <Button
                            type="button"
                            size="icon"
                            variant="ghost"
                            className="size-8"
                            aria-label={isKo ? "더 보기" : "More actions"}
                            data-testid={`env-more-btn-${env.id}`}
                          >
                            <MoreHorizontal className="size-4" aria-hidden="true" />
                          </Button>
                        </PopoverTrigger>
                        <PopoverContent align="end" className="w-56 p-1.5">
                          <div className="flex flex-col gap-0.5 text-xs">
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              disabled={writesLocked}
                              className="justify-start"
                              onClick={() =>
                                updateEnvironment(env.id, (item) => ({
                                  ...item,
                                  pinned: !item.pinned,
                                }))
                              }
                            >
                              <Pin className="mr-1.5 size-3.5" aria-hidden="true" />
                              {env.pinned ? (isKo ? "고정 해제" : "Unpin") : isKo ? "고정" : "Pin"}
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              disabled={writesLocked}
                              className="justify-start"
                              onClick={() => {
                                setRenamingId(env.id);
                                setRenameDraft(env.name);
                              }}
                            >
                              {isKo ? "이름 변경" : "Rename"}
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              className="justify-start"
                              onClick={() => {
                                setExpandedPathsId(env.id);
                                setExpandedRightsId(null);
                              }}
                            >
                              {isKo ? "경로 열기" : "Open paths"}
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              className="justify-start"
                              onClick={() =>
                                void copyWithFeedback(
                                  env.mcpUrl,
                                  isKo ? "MCP URL을 복사했습니다." : "Copied MCP URL.",
                                )
                              }
                            >
                              <Copy className="mr-1.5 size-3.5" aria-hidden="true" />
                              {isKo ? "MCP URL 복사" : "Copy MCP URL"}
                            </Button>
                            <div className="border-t border-[var(--line)] pt-1.5 mt-1">
                              <div className="px-2 pb-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                {isKo ? "기기 아이콘" : "Device icon"}
                              </div>
                              <div className="grid grid-cols-2 gap-1 px-1">
                                {DEVICE_KIND_OPTIONS.map((opt) => (
                                  <Button
                                    key={opt.value}
                                    type="button"
                                    size="sm"
                                    variant={env.deviceKind === opt.value ? "secondary" : "ghost"}
                                    disabled={writesLocked}
                                    className="h-7 justify-start px-2 text-[length:var(--t-3xs)]"
                                    onClick={() =>
                                      updateEnvironment(env.id, (item) => ({
                                        ...item,
                                        deviceKind: opt.value,
                                      }))
                                    }
                                  >
                                    {isKo ? opt.ko : opt.en}
                                  </Button>
                                ))}
                              </div>
                            </div>
                            {!env.isLocal && (
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                disabled={writesLocked}
                                className="mt-1 justify-start text-[var(--bad)]"
                                onClick={() =>
                                  setEnvironments((prev) =>
                                    prev.filter((item) => item.id !== env.id),
                                  )
                                }
                              >
                                <Trash2 className="mr-1.5 size-3.5" aria-hidden="true" />
                                {isKo ? "이 기기에서 제거" : "Remove from this device"}
                              </Button>
                            )}
                          </div>
                        </PopoverContent>
                      </Popover>
                    </div>
                  </div>

                  {pathsOpen && (
                    <div
                      data-testid={`env-paths-panel-${env.id}`}
                      className="border-t border-[var(--line)] bg-[var(--s1)] px-[var(--s4u)] py-[var(--s3u)] space-y-2.5"
                    >
                      <div className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                        {isKo
                          ? `현재 경로: ${env.activePath} · 순서를 바꿔도 현재 경로는 유지됩니다.`
                          : `Current path: ${env.activePath} · Reordering keeps the current path.`}
                      </div>
                      <ul className="divide-y divide-[var(--line)] border border-[var(--line)] bg-[var(--bg)]">
                        {env.paths.map((pathItem, index) => (
                          <li
                            key={pathItem}
                            className="flex items-center justify-between gap-2 px-3 py-2 text-xs"
                          >
                            <button
                              type="button"
                              className="min-w-0 flex-1 truncate text-left font-mono text-[var(--fg)]"
                              onClick={() =>
                                updateEnvironment(env.id, (item) => ({
                                  ...item,
                                  activePath: pathItem,
                                }))
                              }
                            >
                              {pathItem}
                              {env.activePath === pathItem && (
                                <span className="ml-2 font-sans text-[length:var(--t-3xs)] font-medium text-[var(--brand)]">
                                  {isKo ? "현재" : "Current"}
                                </span>
                              )}
                            </button>
                            <div className="flex items-center gap-1">
                              <Button
                                type="button"
                                size="icon"
                                variant="ghost"
                                className="size-7"
                                disabled={writesLocked || index === 0}
                                aria-label={isKo ? "위로 이동" : "Move up"}
                                onClick={() => handleReorderPath(env.id, index, -1)}
                              >
                                <ArrowUp className="size-3.5" aria-hidden="true" />
                              </Button>
                              <Button
                                type="button"
                                size="icon"
                                variant="ghost"
                                className="size-7"
                                disabled={writesLocked || index === env.paths.length - 1}
                                aria-label={isKo ? "아래로 이동" : "Move down"}
                                onClick={() => handleReorderPath(env.id, index, 1)}
                              >
                                <ArrowDown className="size-3.5" aria-hidden="true" />
                              </Button>
                            </div>
                          </li>
                        ))}
                      </ul>
                      <div className="flex items-center gap-2">
                        <Input
                          value={newPathDraft[env.id] ?? ""}
                          onChange={(e) =>
                            setNewPathDraft((prev) => ({ ...prev, [env.id]: e.target.value }))
                          }
                          placeholder={
                            isKo ? "경로 추가 (예: ~/repos/app)" : "Add path (e.g. ~/repos/app)"
                          }
                          disabled={writesLocked}
                          className="h-8 text-xs font-mono"
                        />
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={writesLocked || !(newPathDraft[env.id] ?? "").trim()}
                          onClick={() => handleAddPath(env.id)}
                        >
                          {isKo ? "추가" : "Add"}
                        </Button>
                      </div>
                    </div>
                  )}

                  {rightsOpen && (
                    <div
                      data-testid={`env-rights-panel-${env.id}`}
                      className="border-t border-[var(--line)] bg-[var(--s1)] px-[var(--s4u)] py-[var(--s3u)] space-y-2.5"
                    >
                      <div
                        data-testid={`env-rights-notice-${env.id}`}
                        className="sticky top-0 z-10 border border-[var(--line)] bg-[var(--bg)] px-3 py-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
                      >
                        {isKo ? PERMISSION_PATH_NOTICE_KO : PERMISSION_PATH_NOTICE_EN}
                      </div>
                      <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                        {PERMISSIONS_17.map((perm) => {
                          const allowed = env.isLocal
                            ? perm.localAllowed
                            : perm.adminOnly
                              ? false
                              : env.accessLevel === "full"
                                ? true
                                : env.accessLevel === "read_only"
                                  ? perm.id.endsWith("_view") || perm.id === "file_read"
                                  : perm.remoteDefault;
                          return (
                            <div
                              key={perm.id}
                              className="flex items-center justify-between gap-2 border border-[var(--line)] bg-[var(--bg)] px-2.5 py-1.5 text-xs"
                            >
                              <span className="text-[var(--fg)]">{isKo ? perm.ko : perm.en}</span>
                              <span
                                className={cn(
                                  "shrink-0 text-[length:var(--t-3xs)] font-medium",
                                  allowed ? "text-[var(--ok)]" : "text-[var(--fg3)]",
                                )}
                              >
                                {allowed ? (isKo ? "허용" : "Allowed") : isKo ? "차단" : "Blocked"}
                              </span>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </SettingsSection>

      <section className="space-y-2.5" data-testid="env-policies-section">
        <div
          className="border border-[var(--line)] bg-[var(--card)]"
          data-testid="env-load-balance-card"
        >
          <button
            type="button"
            aria-expanded={loadBalanceOpen}
            data-testid="env-load-balance-toggle"
            onClick={() => setLoadBalanceOpen((prev) => !prev)}
            className="flex w-full items-center justify-between gap-2 px-[var(--s4u)] py-[var(--s3u)] text-left hover:bg-[var(--hov)]"
          >
            <div>
              <div className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                {isKo ? "부하 분산" : "Load balancing"}
              </div>
              <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {isKo
                  ? "머신별 실행 우선순위를 고릅니다. 현재 선택은 이 기기에만 적용됩니다."
                  : "Choose run priority per machine. Applies only to this device."}
              </div>
            </div>
            {loadBalanceOpen ? (
              <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            ) : (
              <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            )}
          </button>
          {loadBalanceOpen && (
            <div className="divide-y divide-[var(--line)] border-t border-[var(--line)]">
              {environments.map((env) => (
                <div
                  key={env.id}
                  className="flex flex-wrap items-center justify-between gap-2 px-[var(--s4u)] py-2.5"
                >
                  <span className="text-xs font-medium text-[var(--fg)]">
                    {formatHostDisplayName(env, environments)}
                  </span>
                  <Segmented
                    value={env.loadBalance}
                    onChange={(val) =>
                      updateEnvironment(env.id, (item) => ({ ...item, loadBalance: val }))
                    }
                    options={LOAD_BALANCE_OPTIONS.map((opt) => ({
                      value: opt.value,
                      label: isKo ? opt.ko : opt.en,
                      disabled: writesLocked,
                    }))}
                    wrap
                  />
                </div>
              ))}
            </div>
          )}
        </div>

        <div
          className="border border-[var(--line)] bg-[var(--card)]"
          data-testid="env-pr-sharing-card"
        >
          <button
            type="button"
            aria-expanded={prSharingOpen}
            data-testid="env-pr-sharing-toggle"
            onClick={() => setPrSharingOpen((prev) => !prev)}
            className="flex w-full items-center justify-between gap-2 px-[var(--s4u)] py-[var(--s3u)] text-left hover:bg-[var(--hov)]"
          >
            <div>
              <div className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                {isKo ? "풀 리퀘스트 공유" : "Pull request sharing"}
              </div>
              <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {isKo
                  ? "두 머신 모두 설정해야 하며 현재 선택은 이 기기에만 적용됩니다."
                  : "Both machines must enable sharing; this selection applies only to this device."}
              </div>
            </div>
            {prSharingOpen ? (
              <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            ) : (
              <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            )}
          </button>
          {prSharingOpen && (
            <div className="divide-y divide-[var(--line)] border-t border-[var(--line)]">
              {environments.map((env) => (
                <div
                  key={env.id}
                  className="flex flex-wrap items-center justify-between gap-2 px-[var(--s4u)] py-2.5"
                >
                  <span className="text-xs font-medium text-[var(--fg)]">
                    {formatHostDisplayName(env, environments)}
                  </span>
                  <Segmented
                    value={env.prSharing}
                    onChange={(val) =>
                      updateEnvironment(env.id, (item) => ({ ...item, prSharing: val }))
                    }
                    options={PR_SHARING_OPTIONS.map((opt) => ({
                      value: opt.value,
                      label: isKo ? opt.ko : opt.en,
                      disabled: writesLocked,
                    }))}
                    wrap
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      </section>

      <SettingsSection
        title={isKo ? "공유 및 액세스" : "Sharing & access"}
        description={
          isKo
            ? "단일 대상 환경을 선택해 기기 승인, 암호화 중계, 웹훅 보관과 권한을 관리합니다."
            : "Select a single target environment to manage device approvals, E2EE relay, webhook retention, and permissions."
        }
        testId="env-sharing-section"
      >
        <SettingRow
          label={isKo ? "변경 대상 환경" : "Target environment"}
          help={
            isKo
              ? "링크, 로그아웃, 공유 설정은 선택한 단일 환경에만 적용됩니다."
              : "Links, sign-out, and sharing toggles apply only to the selected environment."
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            <select
              aria-label={isKo ? "변경 대상 환경" : "Target environment"}
              data-testid="env-sharing-target-select"
              value={resolvedSharingTarget?.id ?? ""}
              onChange={(e) => {
                setSharingTargetId(e.target.value);
                setGeneratedLink(null);
              }}
              className="in nara-focus-inset h-8 max-w-full px-2.5 text-xs outline-none"
            >
              {environments.map((env) => (
                <option key={env.id} value={env.id}>
                  {formatHostDisplayName(env, environments)}
                </option>
              ))}
            </select>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="env-my-rights-btn"
              onClick={() => setMyRightsOpen(true)}
            >
              <Shield className="mr-1.5 size-3.5" aria-hidden="true" />
              {isKo ? "내 권한" : "My permissions"}
            </Button>
          </div>
        </SettingRow>

        <SettingRow label={isKo ? "새 기기 승인 필요" : "Require new device approval"}>
          <Switch
            checked={currentSharingPolicy.requireDeviceApproval}
            disabled={writesLocked}
            onCheckedChange={(checked) => handleUpdateSharing({ requireDeviceApproval: checked })}
            aria-label={isKo ? "새 기기 승인 필요" : "Require new device approval"}
          />
        </SettingRow>
        <SettingRow
          label={isKo ? "원격 E2EE 중계" : "Remote E2EE relay"}
          help={
            remoteEncryptedAvailable
              ? isKo
                ? "양쪽이 밖으로 연결하는 종단 간 암호화 중계(공인 인바운드 포트 0개)를 사용합니다."
                : "Outbound-only end-to-end encrypted relay with 0 public inbound ports."
              : isKo
                ? '서버 기능 표지 capabilities.items["remote.encrypted"]가 비활성이라 켤 수 없습니다.'
                : "Locked because server capability remote.encrypted is unavailable."
          }
        >
          <Switch
            checked={remoteEncryptedAvailable && currentSharingPolicy.encryptedRelay}
            disabled={writesLocked || !remoteEncryptedAvailable}
            onCheckedChange={(checked) => handleUpdateSharing({ encryptedRelay: checked })}
            aria-label={isKo ? "원격 E2EE 중계" : "Remote E2EE relay"}
            data-testid="env-sharing-e2ee-toggle"
          />
        </SettingRow>
        <SettingRow label={isKo ? "미리보기 터널" : "Preview tunnel"}>
          <Switch
            checked={currentSharingPolicy.previewTunnel}
            disabled={writesLocked}
            onCheckedChange={(checked) => handleUpdateSharing({ previewTunnel: checked })}
            aria-label={isKo ? "미리보기 터널" : "Preview tunnel"}
          />
        </SettingRow>
        <SettingRow label={isKo ? "에이전트 활동 게시" : "Publish agent activity"}>
          <Switch
            checked={currentSharingPolicy.publishAgentActivity}
            disabled={writesLocked}
            onCheckedChange={(checked) => handleUpdateSharing({ publishAgentActivity: checked })}
            aria-label={isKo ? "에이전트 활동 게시" : "Publish agent activity"}
          />
        </SettingRow>
        <SettingRow
          label={isKo ? "오프라인 동안 웹훅 보관" : "Buffer webhooks while offline"}
          help={
            isKo
              ? "오프라인 동안 웹훅을 최대 24시간 보관합니다."
              : "Retains webhooks for up to 24 hours while offline."
          }
        >
          <Switch
            checked={currentSharingPolicy.bufferOfflineWebhooks}
            disabled={writesLocked}
            onCheckedChange={(checked) => handleUpdateSharing({ bufferOfflineWebhooks: checked })}
            aria-label={isKo ? "오프라인 동안 웹훅 보관" : "Buffer webhooks while offline"}
          />
        </SettingRow>

        <SettingRow
          label={isKo ? "연결된 기기와 링크" : "Connected devices & links"}
          help={
            isKo
              ? `현재 연결된 외부 기기 ${remoteDevices.length}대`
              : `${remoteDevices.length} external devices connected`
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={writesLocked || !remoteEncryptedAvailable}
              data-testid="env-create-link-btn"
              onClick={() => {
                if (!resolvedSharingTarget) return;
                const code = String(Math.floor(1000 + Math.random() * 9000));
                setGeneratedLink(
                  `https://relay.local/pair?host=${encodeURIComponent(resolvedSharingTarget.address)}&code=${code}`,
                );
              }}
            >
              <Link2 className="mr-1.5 size-3.5" aria-hidden="true" />
              {isKo ? "링크 만들기" : "Create link"}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={writesLocked || remoteDevices.length === 0}
              onClick={() => {
                setSignedOutOtherDevices(true);
                toast.success(
                  isKo ? "다른 기기 세션을 정리했습니다." : "Signed out other devices.",
                );
              }}
            >
              {isKo ? "다른 기기 로그아웃" : "Sign out others"}
            </Button>
          </div>
        </SettingRow>

        {generatedLink && (
          <div className="flex flex-wrap items-center justify-between gap-2 bg-[var(--s1)] px-[var(--s4u)] py-2.5 text-xs">
            <span className="min-w-0 truncate font-mono text-[var(--fg)]">{generatedLink}</span>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() =>
                void copyWithFeedback(
                  generatedLink,
                  isKo ? "연결 링크를 복사했습니다." : "Copied link.",
                )
              }
            >
              <Copy className="mr-1 size-3.5" aria-hidden="true" />
              {isKo ? "복사" : "Copy"}
            </Button>
          </div>
        )}
      </SettingsSection>

      <SettingsSection
        title={isKo ? "프로젝트 작업" : "Project tasks"}
        description={
          isKo
            ? "대상 환경별 작업 명령과 워크트리·스레드 정리 실행 조건을 관리합니다."
            : "Configure task commands and worktree/cleanup lifecycle hooks per environment."
        }
        testId="env-project-tasks-section"
      >
        <SettingRow
          label={isKo ? "등록된 프로젝트 작업" : "Configured project tasks"}
          help={
            isKo
              ? "단축키는 환경 전체에 적용되며 같은 작업이 있는 프로젝트끼리 공유합니다."
              : "Shortcuts apply across the environment and are shared by matching projects."
          }
        >
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={writesLocked}
            data-testid="env-add-task-btn"
            onClick={() => {
              setTaskEnvId(resolvedSharingTarget?.id ?? localEnv?.id ?? "env-local");
              setTaskModalOpen(true);
            }}
          >
            <Wrench className="mr-1.5 size-3.5" aria-hidden="true" />
            {isKo ? "프로젝트 작업 추가" : "Add project task"}
          </Button>
        </SettingRow>
        {tasks.length === 0 ? (
          <div className="px-[var(--s4u)] py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {isKo ? "아직 등록한 프로젝트 작업이 없습니다." : "No project tasks configured yet."}
          </div>
        ) : (
          <div className="divide-y divide-[var(--line)]">
            {tasks.map((task) => {
              const env = environments.find((e) => e.id === task.envId);
              return (
                <div
                  key={task.id}
                  data-testid={`env-task-row-${task.id}`}
                  className="flex flex-wrap items-center justify-between gap-2 px-[var(--s4u)] py-2.5 text-xs"
                >
                  <div className="min-w-0">
                    <div className="font-medium text-[var(--fg)]">
                      [{task.icon}] {task.name}
                      {task.shortcut && (
                        <span className="ml-2 font-mono text-[length:var(--t-3xs)] text-[var(--fg3)]">
                          {task.shortcut}
                        </span>
                      )}
                    </div>
                    <div className="truncate font-mono text-[length:var(--t-3xs)] text-[var(--fg3)]">
                      {env ? formatHostDisplayName(env, environments) : task.envId} · {task.command}
                    </div>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={writesLocked}
                    onClick={() => setTasks((prev) => prev.filter((item) => item.id !== task.id))}
                  >
                    {isKo ? "삭제" : "Delete"}
                  </Button>
                </div>
              );
            })}
          </div>
        )}
      </SettingsSection>

      <Dialog open={addModalOpen} onOpenChange={setAddModalOpen}>
        <DialogContent className="sm:max-w-lg" data-testid="env-add-modal">
          <DialogHeader>
            <DialogTitle>{isKo ? "환경 추가" : "Add environment"}</DialogTitle>
            <DialogDescription>
              {isKo
                ? "원격 링크 또는 SSH로 새 환경을 연결합니다."
                : "Connect a new environment via remote link or SSH."}
            </DialogDescription>
          </DialogHeader>

          <Segmented
            value={addTab}
            onChange={setAddTab}
            testId="env-add-tabs"
            options={[
              { value: "remote", label: isKo ? "원격 링크" : "Remote link" },
              { value: "ssh", label: "SSH" },
            ]}
          />

          {addTab === "remote" ? (
            !remoteEncryptedAvailable ? (
              <div
                data-testid="env-remote-capability-locked"
                className="space-y-2 border border-[var(--line)] bg-[var(--s1)] p-3.5 text-xs text-[var(--fg2)]"
              >
                <div className="flex items-center gap-2 font-medium text-[var(--fg)]">
                  <Lock className="size-4 text-[var(--warn)]" aria-hidden="true" />
                  {isKo ? "원격 E2EE 중계 미개방" : "Encrypted remote relay unavailable"}
                </div>
                <p>
                  {isKo
                    ? '서버 기능 표지 capabilities.items["remote.encrypted"]가 켜져 있을 때만 페어링 코드와 인증 숫자(SAS) 비교를 엽니다.'
                    : 'Pairing codes and SAS verification open only when capabilities.items["remote.encrypted"] is enabled.'}
                </p>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-remote-host">
                    {isKo ? "원격 주소 또는 페어링 링크" : "Remote host or pairing link"}
                  </label>
                  <Input
                    id="env-remote-host"
                    data-testid="env-remote-host-input"
                    value={remoteHostInput}
                    onChange={(e) => handleRemoteHostChange(e.target.value)}
                    placeholder="https://relay.example/pair?host=studio.example&code=1212"
                  />
                </div>
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-remote-code">
                    {isKo ? "페어링 코드" : "Pairing code"}
                  </label>
                  <Input
                    id="env-remote-code"
                    data-testid="env-remote-code-input"
                    value={remoteCodeInput}
                    onChange={(e) => setRemoteCodeInput(e.target.value)}
                    placeholder="1212"
                  />
                </div>
                {sasPreview && (
                  <div
                    data-testid="env-remote-sas"
                    className="border border-[var(--line)] bg-[var(--s1)] px-3 py-2 text-xs"
                  >
                    <span className="text-[var(--fg3)]">
                      {isKo ? "인증 숫자(SAS) 비교: " : "SAS verification code: "}
                    </span>
                    <span className="font-mono font-semibold text-[var(--fg)]">{sasPreview}</span>
                  </div>
                )}
                <div className="space-y-1">
                  <span className="text-xs font-medium text-[var(--fg)]">
                    {isKo ? "권한 수준" : "Access level"}
                  </span>
                  <Segmented
                    value={remoteAccessLevel}
                    onChange={setRemoteAccessLevel}
                    options={ACCESS_LEVEL_OPTIONS.map((opt) => ({
                      value: opt.value,
                      label: isKo ? opt.ko : opt.en,
                    }))}
                    wrap
                  />
                </div>
                <ul className="space-y-1 border-t border-[var(--line)] pt-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  <li>
                    {isKo
                      ? "권한 상한: 선택한 권한은 호출한 스레드의 권한 이하로 제한됩니다."
                      : "Permission cap: cannot exceed the calling thread's permission."}
                  </li>
                  <li>
                    {isKo
                      ? "변경 범위: 전체 액세스 미만에서는 링크로 시작한 세션만 변경할 수 있습니다."
                      : "Scope: below Full access, only sessions started by this link can change."}
                  </li>
                  <li>
                    {isKo
                      ? "취소 위치: 대상 호스트의 공유 및 액세스에서 언제든 취소할 수 있습니다."
                      : "Revocation: revoke anytime from Sharing & access on the target host."}
                  </li>
                </ul>
                {remoteConnectError && (
                  <div
                    role="alert"
                    data-testid="env-remote-connect-error"
                    className="space-y-2 border border-[color-mix(in_srgb,var(--bad)_40%,var(--line))] bg-[var(--bad-soft)] p-2.5 text-xs text-[var(--fg)]"
                  >
                    <p>{remoteConnectError}</p>
                    <div className="flex gap-2">
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={handleAddRemoteSubmit}
                      >
                        {isKo ? "다시 시도" : "Retry"}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        onClick={() => setRemoteConnectError(null)}
                      >
                        {isKo ? "주소 수정" : "Edit address"}
                      </Button>
                    </div>
                  </div>
                )}
              </div>
            )
          ) : (
            <div className="space-y-3">
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-ssh-alias">
                    {isKo ? "별칭 또는 호스트" : "Alias or host"}
                  </label>
                  <Input
                    id="env-ssh-alias"
                    data-testid="env-ssh-alias-input"
                    value={sshAliasInput}
                    onChange={(e) => setSshAliasInput(e.target.value)}
                    placeholder="studio-server"
                  />
                </div>
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-ssh-user">
                    {isKo ? "사용자" : "User"}
                  </label>
                  <Input
                    id="env-ssh-user"
                    data-testid="env-ssh-user-input"
                    value={sshUserInput}
                    onChange={(e) => setSshUserInput(e.target.value)}
                    placeholder="dev"
                  />
                </div>
              </div>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-ssh-port">
                    {isKo ? "포트" : "Port"}
                  </label>
                  <Input
                    id="env-ssh-port"
                    data-testid="env-ssh-port-input"
                    value={sshPortInput}
                    onChange={(e) => setSshPortInput(e.target.value)}
                    inputMode="numeric"
                  />
                </div>
                <div className="space-y-1">
                  <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-ssh-kind">
                    {isKo ? "기기 종류" : "Device kind"}
                  </label>
                  <select
                    id="env-ssh-kind"
                    value={sshDeviceKind}
                    onChange={(e) => setSshDeviceKind(e.target.value as DeviceKind)}
                    className="in h-9 w-full px-2.5 text-xs outline-none"
                  >
                    {DEVICE_KIND_OPTIONS.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        {isKo ? opt.ko : opt.en}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
              <div className="space-y-1">
                <span className="text-xs font-medium text-[var(--fg)]">
                  {isKo ? "권한 수준" : "Access level"}
                </span>
                <Segmented
                  value={sshAccessLevel}
                  onChange={setSshAccessLevel}
                  options={ACCESS_LEVEL_OPTIONS.map((opt) => ({
                    value: opt.value,
                    label: isKo ? opt.ko : opt.en,
                  }))}
                  wrap
                />
              </div>
            </div>
          )}

          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setAddModalOpen(false)}>
              {isKo ? "취소" : "Cancel"}
            </Button>
            {addTab === "remote" ? (
              <Button
                type="button"
                disabled={writesLocked || !remoteEncryptedAvailable}
                data-testid="env-add-remote-submit"
                onClick={handleAddRemoteSubmit}
              >
                {isKo ? "연결" : "Connect"}
              </Button>
            ) : (
              <Button
                type="button"
                disabled={writesLocked || !sshAliasInput.trim()}
                data-testid="env-add-ssh-submit"
                onClick={handleAddSshSubmit}
              >
                {isKo ? "SSH 연결" : "Connect SSH"}
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog
        open={sshKeyMismatchHost !== null}
        onOpenChange={(open) => {
          if (!open) setSshKeyMismatchHost(null);
        }}
      >
        <DialogContent className="sm:max-w-md" data-testid="env-ssh-key-mismatch-modal">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-[var(--bad)]">
              <KeyRound className="size-4" aria-hidden="true" />
              {isKo ? "SSH 호스트 키가 일치하지 않습니다" : "SSH host key mismatch"}
            </DialogTitle>
            <DialogDescription>
              {isKo
                ? `${sshKeyMismatchHost ?? ""}의 호스트 키가 알려진 키와 달라 연결을 중단했습니다. 보안상 우회 연결은 지원하지 않습니다.`
                : `Connection to ${sshKeyMismatchHost ?? ""} was stopped because the host key changed. Bypassing host-key verification is not allowed.`}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setSshKeyMismatchHost(null)}>
              {isKo ? "닫기" : "Close"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={myRightsOpen} onOpenChange={setMyRightsOpen}>
        <DialogContent
          className="flex max-h-[82vh] flex-col overflow-hidden sm:max-w-xl"
          data-testid="env-my-rights-modal"
        >
          <DialogHeader>
            <DialogTitle>{isKo ? "내 권한" : "My permissions"}</DialogTitle>
            <DialogDescription>
              {isKo
                ? "로컬 환경과 선택한 원격 환경의 17가지 권한을 비교합니다."
                : "Compare all 17 permissions between local and a selected remote environment."}
            </DialogDescription>
          </DialogHeader>
          {remoteEnvs.length > 0 && (
            <div className="flex items-center gap-2">
              <label htmlFor="env-compare-remote" className="text-xs font-medium text-[var(--fg2)]">
                {isKo ? "비교할 원격 환경" : "Compare remote"}
              </label>
              <select
                id="env-compare-remote"
                value={resolvedCompareRemote?.id ?? ""}
                onChange={(e) => setCompareRemoteId(e.target.value)}
                className="in h-8 px-2 text-xs outline-none"
              >
                {remoteEnvs.map((env) => (
                  <option key={env.id} value={env.id}>
                    {formatHostDisplayName(env, environments)}
                  </option>
                ))}
              </select>
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-y-auto border border-[var(--line)]">
            <div
              data-testid="env-my-rights-sticky-notice"
              className="sticky top-0 z-20 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
            >
              {isKo ? PERMISSION_PATH_NOTICE_KO : PERMISSION_PATH_NOTICE_EN}
            </div>
            <table className="w-full border-collapse text-xs">
              <thead className="sticky top-[33px] z-10 bg-[var(--bg)]">
                <tr className="border-b border-[var(--line)] text-left text-[length:var(--t-3xs)] text-[var(--fg3)]">
                  <th className="px-3 py-2 font-medium">
                    {isKo ? "권한 (17)" : "Permission (17)"}
                  </th>
                  <th className="px-3 py-2 font-medium">{isKo ? "로컬" : "Local"}</th>
                  <th className="px-3 py-2 font-medium">
                    {resolvedCompareRemote
                      ? formatHostDisplayName(resolvedCompareRemote, environments)
                      : isKo
                        ? "원격 기본"
                        : "Remote default"}
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--line)]">
                {PERMISSIONS_17.map((perm) => {
                  const remoteAllowed = perm.adminOnly
                    ? false
                    : resolvedCompareRemote?.accessLevel === "full"
                      ? true
                      : resolvedCompareRemote?.accessLevel === "read_only"
                        ? perm.id.endsWith("_view") || perm.id === "file_read"
                        : perm.remoteDefault;
                  return (
                    <tr key={perm.id} data-testid={`env-perm-row-${perm.id}`}>
                      <td className="px-3 py-2 text-[var(--fg)]">{isKo ? perm.ko : perm.en}</td>
                      <td className="px-3 py-2 font-medium text-[var(--ok)]">
                        {isKo ? "허용" : "Allowed"}
                      </td>
                      <td
                        className={cn(
                          "px-3 py-2 font-medium",
                          remoteAllowed ? "text-[var(--ok)]" : "text-[var(--fg3)]",
                        )}
                      >
                        {remoteAllowed ? (isKo ? "허용" : "Allowed") : isKo ? "차단" : "Blocked"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setMyRightsOpen(false)}>
              {isKo ? "닫기" : "Close"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={taskModalOpen} onOpenChange={setTaskModalOpen}>
        <DialogContent
          className="flex max-h-[85vh] flex-col overflow-hidden sm:max-w-lg"
          data-testid="env-project-task-modal"
        >
          <DialogHeader>
            <DialogTitle>{isKo ? "프로젝트 작업" : "Project task"}</DialogTitle>
            <DialogDescription>
              {isKo
                ? "대상 환경, 명령과 다섯 가지 실행 조건을 설정합니다."
                : "Set target environment, command, and five lifecycle hooks."}
            </DialogDescription>
          </DialogHeader>
          <div className="min-h-0 flex-1 space-y-3 overflow-y-auto pr-1">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <div className="space-y-1">
                <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-env">
                  {isKo ? "대상 환경" : "Target environment"}
                </label>
                <select
                  id="env-task-env"
                  value={taskEnvId}
                  onChange={(e) => setTaskEnvId(e.target.value)}
                  className="in h-9 w-full px-2.5 text-xs outline-none"
                >
                  {environments.map((env) => (
                    <option key={env.id} value={env.id}>
                      {formatHostDisplayName(env, environments)}
                    </option>
                  ))}
                </select>
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-icon">
                  {isKo ? "아이콘" : "Icon"}
                </label>
                <select
                  id="env-task-icon"
                  value={taskIcon}
                  onChange={(e) =>
                    setTaskIcon(e.target.value as (typeof TASK_ICON_OPTIONS)[number])
                  }
                  className="in h-9 w-full px-2.5 text-xs outline-none"
                >
                  {TASK_ICON_OPTIONS.map((icon) => (
                    <option key={icon} value={icon}>
                      {icon}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <div className="space-y-1">
                <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-name">
                  {isKo ? "이름" : "Name"}
                </label>
                <Input
                  id="env-task-name"
                  data-testid="env-task-name-input"
                  value={taskName}
                  onChange={(e) => setTaskName(e.target.value)}
                  placeholder={isKo ? "개발 서버 시작" : "Start dev server"}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-shortcut">
                  {isKo ? "단축키" : "Shortcut"}
                </label>
                <Input
                  id="env-task-shortcut"
                  value={taskShortcut}
                  onChange={(e) => setTaskShortcut(e.target.value)}
                  placeholder="Cmd+Shift+R"
                />
              </div>
            </div>
            <div className="space-y-1">
              <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-cmd">
                {isKo ? "명령" : "Command"}
              </label>
              <Input
                id="env-task-cmd"
                data-testid="env-task-command-input"
                value={taskCommand}
                onChange={(e) => setTaskCommand(e.target.value)}
                placeholder="pnpm dev"
                className="font-mono text-xs"
              />
            </div>
            <div className="space-y-1">
              <label className="text-xs font-medium text-[var(--fg)]" htmlFor="env-task-preview">
                {isKo ? "미리 보기 URL (선택)" : "Preview URL (optional)"}
              </label>
              <Input
                id="env-task-preview"
                value={taskPreviewUrl}
                onChange={(e) => setTaskPreviewUrl(e.target.value)}
                placeholder="http://127.0.0.1:5173"
              />
            </div>
            <div className="divide-y divide-[var(--line)] border border-[var(--line)]">
              <div className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                <span>
                  {isKo ? "워크트리를 만들 때 자동 실행" : "Run automatically on worktree creation"}
                </span>
                <Switch
                  checked={taskAutoOnWorktreeCreate}
                  onCheckedChange={setTaskAutoOnWorktreeCreate}
                />
              </div>
              <div className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                <span>
                  {isKo
                    ? "에이전트가 시작하기 전에 완료될 때까지 대기"
                    : "Wait to finish before agent starts"}
                </span>
                <Switch
                  checked={taskWaitBeforeAgentStart}
                  onCheckedChange={setTaskWaitBeforeAgentStart}
                />
              </div>
              <div className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                <span>
                  {isKo
                    ? "스레드가 정리되면 스레드의 워크트리에서 실행"
                    : "Run in thread worktree when thread cleans up"}
                </span>
                <Switch
                  checked={taskRunInWorktreeOnCleanup}
                  onCheckedChange={setTaskRunInWorktreeOnCleanup}
                />
              </div>
              <div className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                <span>
                  {isKo ? "스레드가 정리되면 이 작업 중지" : "Stop this task on thread cleanup"}
                </span>
                <Switch
                  checked={taskStopOnThreadCleanup}
                  onCheckedChange={setTaskStopOnThreadCleanup}
                />
              </div>
              <div className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                <span>
                  {isKo
                    ? "이 작업이 실행되면 자동으로 미리 보기 열기"
                    : "Automatically open preview when task runs"}
                </span>
                <Switch checked={taskOpenPreviewOnRun} onCheckedChange={setTaskOpenPreviewOnRun} />
              </div>
            </div>
          </div>
          <DialogFooter className="sticky bottom-0 border-t border-[var(--line)] bg-[var(--popover)] pt-3">
            <Button type="button" variant="outline" onClick={() => setTaskModalOpen(false)}>
              {isKo ? "취소" : "Cancel"}
            </Button>
            <Button
              type="button"
              disabled={writesLocked || !taskName.trim() || !taskCommand.trim()}
              data-testid="env-task-save-btn"
              onClick={handleSaveTask}
            >
              {isKo ? "저장" : "Save"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
