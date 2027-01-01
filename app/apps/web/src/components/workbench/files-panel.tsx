import type { Snapshot } from "@codeden/contracts";
import { File as FileView } from "@pierre/diffs/react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronRight,
  File,
  Files,
  Folder,
  FolderGit2,
  FolderOpen,
  GitBranch,
  Grid2x2,
  Paperclip,
  Search,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { ExecutableFileAlert } from "@/components/common/executable-file-alert";
import { filesToAttachments } from "@/components/composer/attachments";
import { CodeIntelPanel, type ContentState } from "@/components/lsp/code-intel-panel";
import {
  Badge,
  Button,
  Card,
  Chip,
  FileViewer,
  FilterChip,
  MediaLightbox,
  type MediaLightboxItem,
} from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiRequestError, useClient, useFileViewerClient } from "@/lib/api";
import type { FileNode } from "@/lib/api/types";
import { isExecutableFile } from "@/lib/executable-file";
import { buildFileTree } from "@/lib/file-tree";
import { useFileViewerState } from "@/lib/file-viewer-api";
import { isActive } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLivePollInterval } from "@/lib/live-poll";
import { snapshotKey, useProject, useProjectArchived, useSession } from "@/lib/queries";
import { isNotGitRepo } from "@/lib/session-workspace";
import { cn } from "@/lib/utils";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useResolvedTheme } from "@/stores/theme";

type GitChangeLetter = "M" | "A" | "D" | "R";

function formatBadgeCount(count: number): string {
  return count > 99 ? "99+" : String(count);
}

const GIT_C_ESCAPES: Record<string, number> = {
  '"': 34,
  "\\": 92,
  a: 7,
  b: 8,
  t: 9,
  n: 10,
  v: 11,
  f: 12,
  r: 13,
};

function decodeGitQuotedPath(raw: string): string {
  if (raw.length < 2 || !raw.startsWith('"') || !raw.endsWith('"')) {
    return raw;
  }
  const inner = raw.slice(1, -1);
  const bytes: number[] = [];
  const encoder = new TextEncoder();
  for (let i = 0; i < inner.length; i++) {
    const ch = inner[i] ?? "";
    if (ch === "\\" && i + 1 < inner.length) {
      const oct = inner.slice(i + 1, i + 4);
      if (/^[0-3][0-7]{2}$/.test(oct)) {
        bytes.push(Number.parseInt(oct, 8));
        i += 3;
        continue;
      }
      const next = inner[i + 1] ?? "";
      const escapedByte = GIT_C_ESCAPES[next];
      if (escapedByte !== undefined) {
        bytes.push(escapedByte);
        i += 1;
        continue;
      }
    }
    const cp = inner.codePointAt(i);
    if (cp === undefined) continue;
    for (const b of encoder.encode(String.fromCodePoint(cp))) {
      bytes.push(b);
    }
    if (cp > 0xffff) i += 1;
  }
  return new TextDecoder("utf-8", { fatal: false }).decode(new Uint8Array(bytes));
}

type ChangedFileOpenTarget = { origin: "project" | "session"; path: string };

function resolveChangedFileOpenTarget(
  item: { sessionPath?: string; projectPath?: string },
  canUseProjectFilesApi: boolean,
): ChangedFileOpenTarget | null {
  if (canUseProjectFilesApi && item.projectPath) {
    return { origin: "project", path: item.projectPath };
  }
  if (item.sessionPath) {
    return { origin: "session", path: item.sessionPath };
  }
  return null;
}

function parseGitStatusPath(
  raw: string,
  pathEncoding?: "raw" | "git-quoted",
): {
  name: string;
  dir: string;
  isDir: boolean;
  normalizedPath: string;
} {
  const normalized = pathEncoding === "raw" ? raw : decodeGitQuotedPath(raw);
  const isDir = normalized.endsWith("/");
  const stripped = normalized.replace(/\/+$/, "");
  const idx = stripped.lastIndexOf("/");
  if (idx === -1) {
    return {
      name: isDir ? `${stripped}/` : stripped,
      dir: "",
      isDir,
      normalizedPath: stripped,
    };
  }
  const base = stripped.slice(idx + 1);
  return {
    name: isDir ? `${base}/` : base,
    dir: stripped.slice(0, idx),
    isDir,
    normalizedPath: stripped,
  };
}

function literalBasename(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx === -1 ? path : path.slice(idx + 1);
}

function gitChangeMeta(rawStatus: string): {
  letter: GitChangeLetter;
  colorClass: string;
} {
  const code = rawStatus.trim().toUpperCase();
  if (code.includes("R")) {
    return { letter: "R", colorClass: "text-[var(--running,var(--primary))]" };
  }
  if (code === "??" || code.includes("A")) {
    return { letter: "A", colorClass: "text-[var(--diff-add,var(--done))]" };
  }
  if (code.includes("D")) {
    return { letter: "D", colorClass: "text-[var(--diff-del,var(--failed))]" };
  }
  return { letter: "M", colorClass: "text-[var(--needs,var(--status-waiting))]" };
}

function collectDirtyDirs(nodes: FileNode[]): Set<string> {
  const dirty = new Set<string>();
  const visit = (node: FileNode): boolean => {
    if (node.kind === "file") return Boolean(node.status);
    let hasDirtyDescendant = false;
    for (const child of node.children ?? []) {
      if (visit(child)) hasDirtyDescendant = true;
    }
    if (hasDirtyDescendant) dirty.add(node.path);
    return hasDirtyDescendant;
  };
  for (const node of nodes) visit(node);
  return dirty;
}

function filterFileTree(nodes: FileNode[], query: string, changedOnly: boolean): FileNode[] {
  const q = query.trim().toLowerCase();
  if (!q && !changedOnly) return nodes;
  const filterNode = (node: FileNode): FileNode | null => {
    if (node.kind === "file") {
      if (changedOnly && !node.status) return null;
      if (q && !node.path.toLowerCase().includes(q) && !node.name.toLowerCase().includes(q)) {
        return null;
      }
      return node;
    }
    const filteredChildren = (node.children ?? [])
      .map(filterNode)
      .filter((child): child is FileNode => child !== null);
    if (filteredChildren.length > 0) {
      return { ...node, children: filteredChildren };
    }
    if (
      !changedOnly &&
      q &&
      (node.path.toLowerCase().includes(q) || node.name.toLowerCase().includes(q))
    ) {
      return { ...node, children: [] };
    }
    return null;
  };
  return nodes.map(filterNode).filter((node): node is FileNode => node !== null);
}

function isMarkdownPath(path: string | null): boolean {
  return Boolean(path && /\.(md|mdx)$/i.test(path));
}

const IMAGE_EXT_RE = /\.(png|jpe?g|webp|gif)$/i;

function isImagePath(path: string | null): boolean {
  return Boolean(path && IMAGE_EXT_RE.test(path));
}

function parentDir(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx <= 0 ? "" : path.slice(0, idx);
}

function normalizeRootPath(value: string | null | undefined): string | null {
  if (!value) return null;
  const trimmed = value.replace(/\/+$/, "");
  return trimmed.length > 0 ? trimmed : value;
}

const RICH_VIEWER_EXT_RE =
  /\.(html?|svg|json|jsonl|ipynb|csv|tsv|png|jpe?g|webp|gif|pdf|mp3|wav|ogg|flac|m4a|mp4|m4v|mov|webm|sh|bash|zsh|command|bat|cmd|ps1|exe|dmg|pkg|appimage|msi|bin|run)$/i;

function isRichViewerPath(path: string | null): boolean {
  return Boolean(path && RICH_VIEWER_EXT_RE.test(path));
}

function clearSelectedFileForSession(sessionId: string, keepPath?: string) {
  useLayoutStore.setState((s) =>
    s.selectedFile?.sessionId === sessionId &&
    (keepPath === undefined || s.selectedFile.path !== keepPath)
      ? { selectedFile: null }
      : s,
  );
}

function repoNameFromPath(path: string | undefined): string | undefined {
  if (!path) return undefined;
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.at(-1);
}

function TreeNode({
  node,
  depth,
  selected,
  revealedDir,
  dirtyDirs,
  gitMetaByPath,
  forceExpand,
  onSelect,
}: {
  node: FileNode;
  depth: number;
  selected: string | null;
  revealedDir: { path: string; seq: number } | null;
  dirtyDirs: Set<string>;
  gitMetaByPath: Map<string, { letter: GitChangeLetter; colorClass: string }>;
  forceExpand: boolean;
  onSelect: (p: string) => void;
}) {
  const [open, setOpen] = useState(depth < 1 && (node.children?.length ?? 0) < 40);
  const isDir = node.kind === "dir";
  const isDirtyDir = isDir && dirtyDirs.has(node.path);
  const fileMeta = !isDir ? gitMetaByPath.get(node.path) : undefined;
  const fallbackStatusClass =
    node.status === "added"
      ? "text-[var(--diff-add,var(--done))]"
      : node.status === "deleted"
        ? "text-[var(--diff-del,var(--failed))]"
        : node.status === "modified"
          ? "text-[var(--needs,var(--status-waiting))]"
          : undefined;
  const statusClass = fileMeta?.colorClass ?? fallbackStatusClass;
  const statusLetter = fileMeta?.letter ?? node.status?.[0]?.toUpperCase();

  useEffect(() => {
    if (forceExpand && isDir) setOpen(true);
  }, [forceExpand, isDir]);

  useEffect(() => {
    if (!isDir) return;
    const prefix = `${node.path}/`;
    const revealedPath = revealedDir?.path ?? null;
    if (
      selected?.startsWith(prefix) ||
      (revealedPath !== null && (node.path === revealedPath || revealedPath.startsWith(prefix)))
    ) {
      setOpen(true);
    }
  }, [isDir, node.path, selected, revealedDir]);

  return (
    <>
      <button
        type="button"
        onClick={() => (isDir ? setOpen((v) => !v) : onSelect(node.path))}
        style={{ paddingLeft: 8 + depth * 14 }}
        className={cn(
          "flex h-[var(--sz-control-sm)] w-full items-center gap-1.5 rounded-[var(--r-sm)] pr-2 text-left text-[length:var(--t-ui)] text-[var(--fg2,var(--foreground))] hover:bg-[var(--s2,var(--accent))]/70",
          selected === node.path &&
            "bg-[var(--s2,var(--accent))] text-[var(--fg,var(--foreground))]",
        )}
      >
        {isDir ? (
          <ChevronRight
            className={cn(
              "size-3 shrink-0 text-[var(--fg4,var(--muted-foreground))] transition-transform",
              open && "rotate-90",
            )}
          />
        ) : (
          <span className="w-3 shrink-0" />
        )}
        {isDir ? (
          open ? (
            <FolderOpen className="size-3.5 shrink-0 text-[var(--fg3,var(--primary))]" />
          ) : (
            <Folder className="size-3.5 shrink-0 text-[var(--fg3,var(--primary))]" />
          )
        ) : (
          <File className="size-3.5 shrink-0 text-[var(--fg4,var(--muted-foreground))]" />
        )}
        <span className={cn("truncate", statusClass)}>{node.name}</span>
        {isDirtyDir && (
          <span
            data-testid={`dir-dirty-dot-${node.path}`}
            aria-hidden="true"
            className="ml-auto size-1.5 shrink-0 rounded-full bg-[var(--needs,var(--status-waiting))]"
          />
        )}
        {!isDir && statusLetter && (
          <span className={cn("ml-auto font-mono text-3xs font-semibold", statusClass)}>
            {statusLetter}
          </span>
        )}
      </button>
      {isDir &&
        open &&
        node.children?.map((c) => (
          <TreeNode
            key={c.path}
            node={c}
            depth={depth + 1}
            selected={selected}
            revealedDir={revealedDir}
            dirtyDirs={dirtyDirs}
            gitMetaByPath={gitMetaByPath}
            forceExpand={forceExpand}
            onSelect={onSelect}
          />
        ))}
    </>
  );
}

function matchingLines(content: string, query: string) {
  const lines: { number: number; excerpt: string }[] = [];
  if (!query) return lines;
  let number = 1;
  let start = 0;
  const literal = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  while (start < content.length) {
    literal.lastIndex = start;
    const match = literal.exec(content);
    if (!match) break;
    const index = match.index;
    for (let cursor = start; cursor < index; cursor++) {
      if (content[cursor] === "\n") number++;
    }
    const end = content.indexOf("\n", index);
    const left = Math.max(content.lastIndexOf("\n", index) + 1, index - 24);
    const right = Math.min(end < 0 ? content.length : end, index + query.length + 40);
    lines.push({ number, excerpt: content.slice(left, right) });
    if (end === -1 || lines.length > 10) break;
    start = end + 1;
    number++;
  }
  return lines;
}

export function FilesPanel({ sessionId }: { sessionId: string }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const client = useClient();
  const fileViewerClient = useFileViewerClient();
  const theme = useResolvedTheme();
  const session = useSession(sessionId);
  const project = useProject(session?.projectId);
  const queryClient = useQueryClient();
  const archived = useProjectArchived(session?.projectId);
  const canAttach = session?.role === "agent" && !archived;
  const [selected, setSelected] = useState<string | null>(null);
  const [selectedOrigin, setSelectedOrigin] = useState<"project" | "session" | null>(null);
  const [execGuard, setExecGuard] = useState<{
    path: string;
    origin: "project" | "session" | null;
  } | null>(null);
  const [confirmedExecKey, setConfirmedExecKey] = useState<string | null>(null);
  const [revealedDir, setRevealedDir] = useState<{ path: string; seq: number } | null>(null);
  const revealDir = (path: string) => {
    setRevealedDir((prev) => ({ path, seq: (prev?.seq ?? 0) + 1 }));
  };
  const [searchQuery, setSearchQuery] = useState("");
  const [changedOnly, setChangedOnly] = useState(false);
  const [attaching, setAttaching] = useState(false);
  const [followChanges, setFollowChanges] = useState(true);
  const [mdMode, setMdMode] = useState<"preview" | "code">("preview");
  const [focus, setFocus] = useState<{ path: string; line: number } | null>(null);
  const [galleryMode, setGalleryMode] = useState<"off" | "list" | "grid">("off");
  const [lightboxOpen, setLightboxOpen] = useState(false);
  const projectId = session?.projectId ?? null;
  const list = useQuery({
    queryKey: ["files", sessionId],
    queryFn: () => client.listFiles(sessionId),
  });
  const serverExecByPath = useMemo(() => {
    const map = new Map<string, boolean>();
    for (const entry of list.data?.entries ?? []) {
      if (typeof entry.isExecutable === "boolean") {
        map.set(entry.path, entry.isExecutable);
      }
    }
    return map;
  }, [list.data]);
  const hasSeparateWorktree = Boolean(
    session?.worktreePath &&
      (!project?.path ||
        normalizeRootPath(session.worktreePath) !== normalizeRootPath(project.path)),
  );
  const canUseProjectFilesApi = Boolean(projectId && !hasSeparateWorktree);
  const selectedFileEntry = useMemo(
    () =>
      selected
        ? (list.data?.entries.find((entry) => entry.kind === "file" && entry.path === selected) ??
          null)
        : null,
    [list.data, selected],
  );
  const selectedServerExec = selected ? serverExecByPath.get(selected) : undefined;
  const isSelectedConfirmedNonExecutable = selectedServerExec === false;
  const isSelectedRichExt = isRichViewerPath(selected);
  const isSelectedExecutable = Boolean(
    selected && (selectedServerExec === true || isExecutableFile(selected, selectedServerExec)),
  );
  const effectiveProjectApi = canUseProjectFilesApi && selectedOrigin !== "session";
  const useRichViewer = Boolean(
    selected && effectiveProjectApi && (isSelectedRichExt || !isSelectedConfirmedNonExecutable),
  );
  const needsWorktreeExecGate = Boolean(
    selected &&
      session &&
      !effectiveProjectApi &&
      list.data &&
      confirmedExecKey !== `${sessionId}:${selected}` &&
      (isSelectedExecutable || !selectedFileEntry),
  );
  const enableSessionReadFile = Boolean(
    selected &&
      session &&
      !useRichViewer &&
      (effectiveProjectApi
        ? !isSelectedRichExt && isSelectedConfirmedNonExecutable
        : Boolean(list.data) && !needsWorktreeExecGate),
  );
  const isSelectedImage = Boolean(useRichViewer && isImagePath(selected));
  const galleryDir = selected ? parentDir(selected) : "";

  const viewerState = useFileViewerState({
    viewerId: `files-panel:${sessionId}`,
    projectId: useRichViewer ? projectId : null,
    path: useRichViewer ? selected : null,
    client: fileViewerClient,
  });

  const galleryQuery = useQuery({
    queryKey: ["file-viewer-gallery", projectId, galleryDir],
    queryFn: ({ signal }) => fileViewerClient.getGallery(projectId ?? "", galleryDir, signal),
    enabled: canUseProjectFilesApi && (galleryMode !== "off" || isSelectedImage),
    retry: false,
  });
  const galleryForbidden =
    galleryQuery.error instanceof ApiRequestError &&
    (galleryQuery.error.status === 401 || galleryQuery.error.status === 403);
  const galleryItems = galleryQuery.error ? [] : (galleryQuery.data?.items ?? []);
  const galleryTruncated = galleryQuery.error ? false : Boolean(galleryQuery.data?.truncated);
  const siblingLightboxItems = useMemo<MediaLightboxItem[]>(() => {
    if (!projectId) return [];
    const activeMeta = viewerState.data?.meta;
    const activeUrl = viewerState.data?.objectUrl;
    const fromGallery = galleryItems
      .filter((item) => item.viewerKind === "image")
      .map((item) => ({
        id: item.path,
        src: activeMeta?.path === item.path && activeUrl ? activeUrl : "",
        name: item.name,
        downloadName: item.name,
        mediaKind: "image" as const,
        mimeType:
          activeMeta?.path === item.path && viewerState.data?.verifiedMime
            ? viewerState.data.verifiedMime
            : item.mimeType,
      }));
    if (
      activeMeta?.viewerKind === "image" &&
      activeUrl &&
      !fromGallery.some((item) => item.id === activeMeta.path)
    ) {
      return [
        {
          id: activeMeta.path,
          src: activeUrl,
          name: activeMeta.name,
          downloadName: activeMeta.name,
          mediaKind: "image",
          mimeType: viewerState.data?.verifiedMime ?? activeMeta.mimeType,
        },
        ...fromGallery,
      ];
    }
    return fromGallery;
  }, [galleryItems, projectId, viewerState.data]);
  const activeLightboxIndex = useMemo(() => {
    if (!selected) return 0;
    const idx = siblingLightboxItems.findIndex((item) => item.id === selected);
    return idx >= 0 ? idx : 0;
  }, [selected, siblingLightboxItems]);
  const lightboxBlocked =
    viewerState.status === "forbidden" ||
    viewerState.status === "changed" ||
    viewerState.status === "unsupported" ||
    viewerState.status === "not_found" ||
    viewerState.status === "too_large" ||
    viewerState.status === "error";
  if (lightboxOpen && lightboxBlocked) {
    setLightboxOpen(false);
  }
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const gitPollMs = useLivePollInterval(15_000, Boolean(session && isActive(session.status)));
  const git = useQuery({
    queryKey: ["git-status", sessionId],
    queryFn: () => client.gitStatus(sessionId),
    enabled: !hostOriginExpired,
    staleTime: 10_000,
    retry: false,
    refetchInterval: (query) => (isNotGitRepo(query.state.error) ? false : gitPollMs),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: () =>
      useConnectionStore.getState().hostOriginExpired ? false : "always",
  });

  const prevSessionRef = useRef(sessionId);
  const seenChangedRef = useRef<Set<string> | null>(null);
  const attachAttemptRef = useRef(0);
  const activeAttachTargetRef = useRef({ sessionId, selected });
  activeAttachTargetRef.current.sessionId = sessionId;
  activeAttachTargetRef.current.selected = selected;

  const openFileRequest = useLayoutStore((s) =>
    s.selectedFile?.sessionId === sessionId ? s.selectedFile : null,
  );
  const lastHandledFileSeqRef = useRef<number>(0);

  useEffect(() => {
    if (prevSessionRef.current !== sessionId) {
      prevSessionRef.current = sessionId;
      seenChangedRef.current = null;
      attachAttemptRef.current += 1;
      lastHandledFileSeqRef.current = 0;
      setSelected(null);
      setSelectedOrigin(null);
      setExecGuard(null);
      setConfirmedExecKey(null);
      setRevealedDir(null);
      setSearchQuery("");
      setChangedOnly(false);
      setAttaching(false);
      setMdMode("preview");
      setFocus(null);
      setGalleryMode("off");
      setLightboxOpen(false);
      useLayoutStore.setState((s) =>
        s.selectedFile && s.selectedFile.sessionId !== sessionId ? { selectedFile: null } : s,
      );
    }
    if (openFileRequest && openFileRequest.seq !== lastHandledFileSeqRef.current) {
      lastHandledFileSeqRef.current = openFileRequest.seq;
      setSelected(openFileRequest.path);
      setSelectedOrigin(null);
      setConfirmedExecKey(null);
      setMdMode("preview");
      setFocus(null);
    }
    return () => {
      attachAttemptRef.current += 1;
    };
  }, [sessionId, openFileRequest]);

  const pathEncoding = git.data?.pathEncoding;

  useEffect(() => {
    if (!git.data) return;
    const verifiedPaths = git.data.files.flatMap((f) => (f.sessionPath ? [f.sessionPath] : []));
    if (seenChangedRef.current === null) {
      seenChangedRef.current = new Set(verifiedPaths);
      return;
    }
    const prev = seenChangedRef.current;
    const addedFiles = verifiedPaths.filter((p) => !prev.has(p));
    seenChangedRef.current = new Set(verifiedPaths);
    if (followChanges && addedFiles.length > 0) {
      const nextItem = git.data.files.find(
        (f) => f.sessionPath === addedFiles[addedFiles.length - 1],
      );
      const target = nextItem
        ? resolveChangedFileOpenTarget(nextItem, canUseProjectFilesApi)
        : null;
      if (target) {
        clearSelectedFileForSession(activeAttachTargetRef.current.sessionId, target.path);
        setSelected(target.path);
        setSelectedOrigin(target.origin);
        setConfirmedExecKey(null);
        setMdMode("preview");
      }
    }
  }, [git.data, canUseProjectFilesApi, followChanges]);

  const changedFiles = git.data?.files ?? [];
  const decodedGitFiles = useMemo(
    () =>
      git.data?.files.flatMap((f) => {
        if (!f.sessionPath) return [];
        return [{ ...f, path: f.sessionPath }];
      }),
    [git.data?.files],
  );
  const gitMetaByPath = useMemo(() => {
    const map = new Map<string, { letter: GitChangeLetter; colorClass: string }>();
    for (const f of changedFiles) {
      if (f.sessionPath) {
        map.set(f.sessionPath, gitChangeMeta(f.status));
      }
    }
    return map;
  }, [changedFiles]);

  const tree = useMemo(
    () => (list.data ? buildFileTree(list.data.entries, decodedGitFiles) : []),
    [list.data, decodedGitFiles],
  );
  const dirtyDirs = useMemo(() => collectDirtyDirs(tree), [tree]);
  const filteredTree = useMemo(
    () => filterFileTree(tree, searchQuery, changedOnly),
    [tree, searchQuery, changedOnly],
  );
  const isFiltering = Boolean(searchQuery.trim()) || changedOnly;

  const file = useQuery({
    queryKey: ["file", sessionId, selected],
    queryFn: () => client.readFile(sessionId, selected ?? ""),
    enabled: enableSessionReadFile,
    retry: false,
  });

  const preview =
    enableSessionReadFile && !file.error && file.data?.path === selected && !file.data.binary
      ? file.data
      : null;
  const attachableFile =
    useRichViewer &&
    viewerState.status === "ready" &&
    viewerState.data &&
    !viewerState.data.meta.isExecutable &&
    viewerState.data.meta.viewerKind !== "binary" &&
    viewerState.data.textContent !== null
      ? {
          path: viewerState.data.meta.path,
          content: viewerState.data.textContent,
          sizeBytes: viewerState.data.meta.sizeBytes,
          truncated: false,
        }
      : preview;
  const needle = searchQuery.trim();
  const matches = useMemo(
    () => (preview && needle ? matchingLines(preview.content, needle) : null),
    [preview, needle],
  );
  const attachPreview = async () => {
    if (!canAttach || !attachableFile || attaching || attachableFile.truncated) return;
    const targetSessionId = sessionId;
    const targetPath = attachableFile.path;
    const name = literalBasename(targetPath);
    const source = new window.File([attachableFile.content], name);
    if (source.size !== attachableFile.sizeBytes || attachableFile.content.includes("\uFFFD")) {
      toast.error("원본 텍스트를 확인할 수 없어 첨부하지 않았습니다.");
      return;
    }
    const existing = getDraft(useComposerStore.getState(), targetSessionId).attachments;
    const attemptId = ++attachAttemptRef.current;
    setAttaching(true);
    try {
      const { attachments, errors } = await filesToAttachments([source], existing);
      if (
        attachAttemptRef.current !== attemptId ||
        activeAttachTargetRef.current.sessionId !== targetSessionId ||
        activeAttachTargetRef.current.selected !== targetPath
      ) {
        return;
      }
      if (errors.length) {
        toast.error(errors[0]);
        return;
      }
      const snapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
      if (session.projectId && !snapshot?.projects.some((item) => item.id === session.projectId)) {
        return;
      }
      const store = useComposerStore.getState();
      if (getDraft(store, targetSessionId).attachments !== existing) {
        toast.error("첨부 목록이 바뀌었습니다. 다시 시도해 주세요.");
        return;
      }
      const nextAttachments = attachments.map((item) =>
        item.type === "file" ? { ...item, path: targetPath } : item,
      );
      const firstAttachment = nextAttachments[0];
      if (
        firstAttachment &&
        existing.some((item) =>
          item.type === "file" && firstAttachment.type === "file"
            ? item.path === firstAttachment.path && item.data === firstAttachment.data
            : item.name === firstAttachment.name && item.data === firstAttachment.data,
        )
      ) {
        toast.info("같은 파일이 이미 첨부되어 있습니다.");
        return;
      }
      store.addAttachments(targetSessionId, nextAttachments);
    } finally {
      if (attachAttemptRef.current === attemptId) {
        setAttaching(false);
      }
    }
  };

  const openFilePreview = (
    path: string,
    opts?: { confirmExec?: boolean; origin?: "project" | "session" | null },
  ) => {
    clearSelectedFileForSession(sessionId, path);
    setSelected(path);
    setSelectedOrigin(opts?.origin ?? null);
    setConfirmedExecKey(opts?.confirmExec ? `${sessionId}:${path}` : null);
    setMdMode("preview");
    setFocus(null);
  };

  const selectFile = (path: string, origin?: "project" | "session" | null) => {
    if (path.endsWith("/")) {
      const dirPath = path.replace(/\/+$/, "");
      if (dirPath) revealDir(dirPath);
      return;
    }
    if (isExecutableFile(path, serverExecByPath.get(path))) {
      setExecGuard({ path, origin: origin ?? null });
      return;
    }
    openFilePreview(path, { origin: origin ?? null });
  };

  const navigateTo = (path: string, line: number) => {
    clearSelectedFileForSession(sessionId, path);
    setSelected(path);
    setSelectedOrigin(null);
    setConfirmedExecKey(null);
    setMdMode("code");
    setFocus({ path, line });
  };
  const focusedLine = focus && focus.path === selected ? focus.line : null;
  const worktreeRoot = list.data?.root ?? null;
  const codeIntelContentState: ContentState =
    useRichViewer || needsWorktreeExecGate
      ? "unreadable"
      : preview
        ? preview.truncated
          ? "truncated"
          : "ready"
        : file.isPending
          ? "loading"
          : "unreadable";

  const repoLabel =
    project?.name ??
    repoNameFromPath(list.data?.root) ??
    repoNameFromPath(session?.cwd) ??
    "저장소";
  const branchLabel = git.data?.branch ?? session?.branch ?? null;
  const worktreeSubtitle = session?.worktreePath
    ? isKo
      ? "worktree에서 작업 중"
      : "Working in a worktree"
    : isKo
      ? "worktree 없이 저장소에서 바로 작업 중"
      : "Working directly in the repository";
  const topChanged = changedFiles.slice(0, 5);
  const extraChangedCount = Math.max(0, changedFiles.length - 5);
  const showMarkdownPreview = isMarkdownPath(selected) && mdMode === "preview";

  return (
    <div
      data-part="view"
      data-view-kind="code"
      className="flex h-full flex-col bg-[var(--s1,var(--panel))]"
    >
      <div className="flex shrink-0 flex-col gap-1 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/70 px-3 py-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <FolderGit2 className="size-3.5 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
          <span className="min-w-0 truncate text-xs font-semibold text-[var(--fg,var(--foreground))]">
            {repoLabel}
          </span>
          {branchLabel && (
            <Chip className="ml-auto shrink-0 py-0.5 text-3xs">
              <GitBranch className="size-3" />
              <span className="max-w-32 truncate font-mono">{branchLabel}</span>
            </Chip>
          )}
          {git.data && (git.data.ahead > 0 || git.data.behind > 0) && (
            <span className="shrink-0 font-mono text-3xs text-[var(--fg3,var(--muted-foreground))] tabular-nums">
              ↑{git.data.ahead} ↓{git.data.behind}
            </span>
          )}
        </div>
        <div className="truncate text-2xs text-[var(--fg3,var(--muted-foreground))]">
          {worktreeSubtitle}
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-1.5 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--panel))] px-2.5 py-2">
        <div className="relative min-w-0 flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-[var(--fg4,var(--muted-foreground))]" />
          <Input
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={preview ? "이름 · 열린 파일 내용" : "파일 찾기"}
            aria-label="파일 찾기"
            title="파일 이름과 열린 파일의 표시된 내용에서 찾기"
            className="h-7 bg-[var(--sunk,var(--muted))] pr-6 pl-7 text-xs"
          />
          {searchQuery && (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              aria-label="검색 지우기"
              className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-0.5 text-[var(--fg4)] hover:text-[var(--fg)]"
            >
              <X className="size-3" />
            </button>
          )}
        </div>
        <FilterChip
          pressed={changedOnly}
          onClick={() => setChangedOnly((v) => !v)}
          className="shrink-0 py-1 text-2xs"
        >
          변경만
        </FilterChip>
        <FilterChip
          pressed={followChanges}
          onClick={() => setFollowChanges((v) => !v)}
          className="shrink-0 py-1 text-2xs"
        >
          따라가기
        </FilterChip>
        {canUseProjectFilesApi && (
          <FilterChip
            pressed={!selected && galleryMode !== "off"}
            aria-label="갤러리 보기"
            onClick={() => {
              if (!selected && galleryMode !== "off") {
                setGalleryMode("off");
              } else {
                clearSelectedFileForSession(sessionId);
                setSelected(null);
                setSelectedOrigin(null);
                setConfirmedExecKey(null);
                setGalleryMode("grid");
              }
            }}
            className="shrink-0 py-1 text-2xs"
          >
            <Grid2x2 className="size-3" aria-hidden="true" />
          </FilterChip>
        )}
      </div>

      <div
        data-panel-scroll="files-tree"
        className="max-h-[48%] shrink-0 overflow-y-auto border-b border-[var(--line,var(--border))] p-2 scroll-thin"
      >
        {changedFiles.length > 0 && (
          <Card
            flat
            className="mb-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--card))] p-2"
            data-testid="changed-files-card"
          >
            <div className="mb-1.5 flex items-center justify-between gap-2 px-1">
              <span className="text-2xs font-semibold text-[var(--fg,var(--foreground))]">
                이 에이전트가 고친 파일
              </span>
              <Badge tone="needs">{formatBadgeCount(changedFiles.length)}</Badge>
            </div>
            <div className="space-y-0.5">
              {topChanged.map((item) => {
                const { name, dir, isDir, normalizedPath } = parseGitStatusPath(
                  item.path,
                  pathEncoding,
                );
                const openTarget = isDir
                  ? null
                  : resolveChangedFileOpenTarget(item, canUseProjectFilesApi);
                const meta = gitChangeMeta(item.status);
                const displayName = name || normalizedPath || item.path;
                const isActiveItem = isDir
                  ? revealedDir?.path === normalizedPath
                  : Boolean(openTarget && selected === openTarget.path);
                return (
                  <button
                    key={item.path}
                    type="button"
                    disabled={!isDir && !openTarget}
                    data-changed-kind={isDir ? "dir" : "file"}
                    data-changed-path={isDir ? `${normalizedPath}/` : normalizedPath || item.path}
                    data-open-origin={openTarget?.origin}
                    data-open-path={openTarget?.path}
                    onClick={() => {
                      if (isDir) {
                        if (normalizedPath) revealDir(normalizedPath);
                      } else if (openTarget) {
                        selectFile(openTarget.path, openTarget.origin);
                      }
                    }}
                    className={cn(
                      "flex w-full items-center gap-1.5 rounded-[var(--r-sm)] px-1.5 py-1 text-left text-xs",
                      isDir || openTarget
                        ? "hover:bg-[var(--s3,var(--accent))]"
                        : "cursor-not-allowed opacity-60",
                      isActiveItem && "bg-[var(--s3,var(--accent))]",
                    )}
                  >
                    <span
                      className={cn(
                        "w-3.5 shrink-0 font-mono text-2xs font-semibold",
                        meta.colorClass,
                      )}
                    >
                      {meta.letter}
                    </span>
                    {isDir && (
                      <Folder
                        className="size-3 shrink-0 text-[var(--fg3,var(--primary))]"
                        aria-hidden="true"
                      />
                    )}
                    <span className="min-w-0 truncate font-medium text-[var(--fg,var(--foreground))]">
                      {displayName}
                    </span>
                    {dir && (
                      <span className="ml-auto min-w-0 truncate font-mono text-3xs text-[var(--fg4,var(--muted-foreground))]">
                        {dir}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
            {extraChangedCount > 0 && (
              <Button
                type="button"
                variant="ghost"
                size="xs"
                className="mt-1.5 w-full justify-center text-[var(--fg2,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]"
                onClick={() => useLayoutStore.getState().openRightTab("diff")}
              >
                +{extraChangedCount}개 더 · 변경 탭에서 보기
              </Button>
            )}
          </Card>
        )}

        {list.error ? (
          <div className="p-2 text-xs text-[var(--failed,var(--status-failed))]">
            {list.error.message}
          </div>
        ) : list.isLoading ? (
          <div className="space-y-1.5 p-2">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} className="h-4 w-3/4" />
            ))}
          </div>
        ) : filteredTree.length === 0 ? (
          <div className="px-2 py-4 text-center text-2xs text-[var(--fg3,var(--muted-foreground))]">
            {needle
              ? "일치하는 파일 이름이 없습니다"
              : changedOnly
                ? "변경된 파일이 없습니다"
                : "작업 공간에 파일이 없습니다"}
          </div>
        ) : (
          <div data-testid="files-tree">
            {filteredTree.map((n) => (
              <TreeNode
                key={n.path}
                node={n}
                depth={0}
                selected={selected}
                revealedDir={revealedDir}
                dirtyDirs={dirtyDirs}
                gitMetaByPath={gitMetaByPath}
                forceExpand={isFiltering}
                onSelect={selectFile}
              />
            ))}
          </div>
        )}
      </div>

      <div className="flex min-h-0 flex-1 flex-col">
        {selected && (
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/60 px-3 py-1.5">
            <span
              className="min-w-0 truncate font-mono text-2xs text-[var(--fg2,var(--foreground))]"
              title={selected}
            >
              {selected}
            </span>
            {canAttach &&
              attachableFile &&
              !attachableFile.truncated &&
              attachableFile.sizeBytes > 0 && (
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  className="shrink-0"
                  disabled={attaching}
                  onClick={attachPreview}
                  aria-label={`${selected} 첨부`}
                >
                  <Paperclip className="size-3.5" />
                  첨부
                </Button>
              )}
            {isMarkdownPath(selected) && (
              <fieldset
                aria-label="마크다운 보기 전환"
                className="inline-flex shrink-0 items-center rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] p-0.5"
              >
                <button
                  type="button"
                  aria-pressed={mdMode === "preview"}
                  onClick={() => setMdMode("preview")}
                  className={cn(
                    "rounded-[var(--r-sm)] px-2 py-0.5 text-3xs font-medium transition-colors",
                    mdMode === "preview"
                      ? "bg-[var(--s1,var(--background))] text-[var(--fg,var(--foreground))] shadow-[var(--lift-1)]"
                      : "text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]",
                  )}
                >
                  미리보기
                </button>
                <button
                  type="button"
                  aria-pressed={mdMode === "code"}
                  onClick={() => setMdMode("code")}
                  className={cn(
                    "rounded-[var(--r-sm)] px-2 py-0.5 text-3xs font-medium transition-colors",
                    mdMode === "code"
                      ? "bg-[var(--s1,var(--background))] text-[var(--fg,var(--foreground))] shadow-[var(--lift-1)]"
                      : "text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]",
                  )}
                >
                  코드
                </button>
              </fieldset>
            )}
          </div>
        )}

        {selected && worktreeRoot && (
          <CodeIntelPanel
            key={`${sessionId}:${worktreeRoot}`}
            sessionId={sessionId}
            worktreeRoot={worktreeRoot}
            path={selected}
            content={preview && !preview.truncated ? preview.content : null}
            contentState={codeIntelContentState}
            onNavigate={navigateTo}
          />
        )}
        {focusedLine !== null && (
          <div
            role="status"
            className="shrink-0 border-b border-[var(--line,var(--border))] px-3 py-1 font-mono text-2xs text-[var(--fg2,var(--foreground))]"
          >
            {selected} {focusedLine}행으로 이동했습니다.
          </div>
        )}

        <div
          key={selected ?? "none"}
          data-panel-scroll={selected ? `files-preview:${selected}` : undefined}
          className="flex min-h-0 flex-1 flex-col overflow-auto pb-8 scroll-pb-8 scroll-thin"
        >
          {matches && (
            <div
              data-testid="files-content-matches"
              className="border-b border-[var(--line,var(--border))] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg,var(--foreground))]"
            >
              <div role="status" className="text-[var(--fg3,var(--muted-foreground))]">
                {preview?.truncated ? "열린 파일 미리보기" : "열린 파일 내용"} ·{" "}
                {matches.length > 10 ? "처음 10줄 표시" : `${matches.length}줄 일치`}
              </div>
              {matches.slice(0, 10).map(({ number, excerpt }) => (
                <div key={number} className="mt-[var(--s1u)] break-all font-mono">
                  <span className="mr-[var(--s2u)] text-[var(--fg3,var(--muted-foreground))]">
                    {number}행
                  </span>
                  {excerpt}
                </div>
              ))}
            </div>
          )}
          {useRichViewer || (!selected && galleryMode !== "off") ? (
            <FileViewer
              status={
                useRichViewer
                  ? viewerState.status
                  : galleryForbidden
                    ? "forbidden"
                    : galleryQuery.error
                      ? "error"
                      : "idle"
              }
              meta={viewerState.data?.meta}
              textContent={viewerState.data?.textContent}
              previewMarkup={viewerState.data?.previewMarkup}
              objectUrl={viewerState.data?.objectUrl}
              verifiedMime={viewerState.data?.verifiedMime}
              errorMessage={
                useRichViewer
                  ? viewerState.errorMessage
                  : galleryQuery.error instanceof Error
                    ? galleryQuery.error.message
                    : null
              }
              galleryItems={
                !selected && galleryMode !== "off" && !galleryQuery.error ? galleryItems : undefined
              }
              galleryTruncated={galleryTruncated}
              galleryViewMode={galleryMode === "list" ? "list" : "grid"}
              onGalleryViewModeChange={(nextMode) => setGalleryMode(nextMode)}
              onSelectGalleryItem={(item) => {
                setGalleryMode("off");
                setSelected(item.path);
                setConfirmedExecKey(null);
                setFocus(null);
              }}
              onOpenLightbox={() => {
                setLightboxOpen(true);
              }}
              onReload={
                useRichViewer
                  ? viewerState.reload
                  : () => {
                      void galleryQuery.refetch();
                    }
              }
              onCancelExecutable={() => {
                clearSelectedFileForSession(sessionId);
                setConfirmedExecKey(null);
                setSelected(null);
                setSelectedOrigin(null);
              }}
              onAllowExecutable={viewerState.allowExecutableRead}
              onDownload={() => void viewerState.downloadCurrent()}
            />
          ) : needsWorktreeExecGate && selected ? (
            <FileViewer
              status="executable_gate"
              meta={{
                exists: true,
                path: selected,
                name: literalBasename(selected),
                sizeBytes: selectedFileEntry?.sizeBytes ?? 0,
                etag: "",
                viewerKind: "executable",
                mimeType: "application/octet-stream",
                isExecutable: true,
                previewable: false,
                maxPreviewBytes: 1024 * 1024,
              }}
              allowDownload={false}
              onCancelExecutable={() => {
                clearSelectedFileForSession(sessionId);
                setConfirmedExecKey(null);
                setSelected(null);
                setSelectedOrigin(null);
              }}
              onAllowExecutable={() => setConfirmedExecKey(`${sessionId}:${selected}`)}
            />
          ) : !selected ? (
            <EmptyState icon={<Files />} title="파일을 선택하세요" className="h-full">
              작업 폴더의 파일을 탐색하거나 검색하세요.
            </EmptyState>
          ) : !enableSessionReadFile ? (
            <div className="space-y-2 p-3">
              {[0, 1, 2, 3, 4].map((i) => (
                <Skeleton key={i} className="h-3.5" style={{ width: `${50 + ((i * 17) % 45)}%` }} />
              ))}
            </div>
          ) : file.error ? (
            <EmptyState icon={<Files />} title="파일을 표시할 수 없습니다" className="h-full">
              {file.error.message}
            </EmptyState>
          ) : file.data?.binary ? (
            <EmptyState icon={<Files />} title="바이너리 파일" className="h-full">
              {file.data.path} 파일은 텍스트로 표시할 수 없습니다.
            </EmptyState>
          ) : file.data ? (
            showMarkdownPreview ? (
              <div className="flex min-h-0 flex-1 flex-col" data-testid="files-markdown-preview">
                <FileViewer
                  status="ready"
                  allowDownload={false}
                  meta={{
                    exists: true,
                    path: file.data.path,
                    name: literalBasename(file.data.path),
                    sizeBytes: file.data.sizeBytes,
                    etag: "",
                    viewerKind: "markdown",
                    mimeType: "text/markdown",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024 * 1024,
                  }}
                  textContent={file.data.content}
                />
              </div>
            ) : /\.ipynb$/i.test(file.data.path) ? (
              <FileViewer
                status={file.data.truncated ? "too_large" : "ready"}
                allowDownload={false}
                meta={{
                  exists: true,
                  path: file.data.path,
                  name: literalBasename(file.data.path),
                  sizeBytes: file.data.sizeBytes,
                  etag: "",
                  viewerKind: "code",
                  mimeType: "application/x-ipynb+json",
                  isExecutable: false,
                  previewable: !file.data.truncated,
                  maxPreviewBytes: 2 * 1024 * 1024,
                }}
                textContent={file.data.truncated ? null : file.data.content}
              />
            ) : (
              <FileView
                file={{ name: file.data.path, contents: file.data.content }}
                selectedLines={
                  focusedLine !== null ? { start: focusedLine, end: focusedLine } : null
                }
                options={{
                  theme: { dark: "pierre-dark", light: "pierre-light" },
                  themeType: theme,
                  overflow: "scroll",
                  stickyHeader: true,
                }}
              />
            )
          ) : (
            <div className="space-y-2 p-3">
              {[0, 1, 2, 3, 4].map((i) => (
                <Skeleton key={i} className="h-3.5" style={{ width: `${50 + ((i * 17) % 45)}%` }} />
              ))}
            </div>
          )}
        </div>
      </div>
      <MediaLightbox
        items={siblingLightboxItems}
        index={activeLightboxIndex}
        open={lightboxOpen && !lightboxBlocked && siblingLightboxItems.length > 0}
        onIndexChange={(nextIdx) => {
          const nextItem = siblingLightboxItems[nextIdx];
          if (nextItem?.id && nextItem.id !== selected) {
            setSelected(nextItem.id);
            setConfirmedExecKey(null);
          }
        }}
        onOpenChange={setLightboxOpen}
        onDownload={() => void viewerState.downloadCurrent()}
      />
      <ExecutableFileAlert
        open={execGuard !== null}
        fileName={execGuard ? literalBasename(execGuard.path) : null}
        onClose={() => setExecGuard(null)}
        onViewContent={() => {
          if (execGuard) {
            const confirmExec = !(canUseProjectFilesApi && execGuard.origin !== "session");
            openFilePreview(execGuard.path, {
              confirmExec,
              origin: execGuard.origin,
            });
            setExecGuard(null);
          }
        }}
      />
    </div>
  );
}
