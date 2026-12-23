import { useI18n } from "../I18nContext";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  ArrowDown,
  ArrowDownToLine,
  ArrowRightLeft,
  ArrowUp,
  ArrowUpFromLine,
  Check,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  Copy,
  File,
  FileSymlink,
  Folder,
  FolderPlus,
  FolderSearch,
  HardDrive,
  History,
  Home,
  LayoutGrid,
  List,
  Plug,
  RefreshCw,
  Search,
  Server,
  Trash2,
  Unplug,
  X,
} from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import type { Host } from "../types";
import { sameHostConnection } from "../hostIdentity";
import { detectPlatform } from "../platform";
import {
  displayLocalFilePath,
  finishTransfers,
  formatFileDate,
  formatFileSize,
  isFinishedTransfer,
  pointInPane,
  selectFilePaths,
  sortedFiles,
  type DirectoryListing,
  type FileEntry,
  type FileEvent,
  type FileSort,
  type TransferJob,
  type TransferOutcome,
} from "../fileTransfer";
import { Modal } from "./Modal";
import { CardMenu } from "./CardMenu";
import { SshAuthDialog } from "./SshAuthDialog";
import { HostPicker } from "./HostPicker";
import type { DataDirectoryInfo } from "./StorageSettings";
import "./FileTransferView.css";
import type { HostIconId } from "../hostIcons";
type Side = "local" | "remote";
type Direction = TransferJob["direction"];
type FileMutationAction =
  | { kind: "create" }
  | { kind: "delete"; entries: FileEntry[] };
type FileMenuAction =
  | FileMutationAction
  | { kind: "transfer"; entries: FileEntry[] }
  | { kind: "reveal"; path: string }
  | { kind: "copy"; path: string };
type FileMutation = FileMutationAction & {
  side: Side;
  listing: DirectoryListing;
  connectionId: string | null;
  directoryRevision: number;
};
type FileProgress = Extract<
  FileEvent,
  {
    type: "progress";
  }
>;
type AuthChallenge = Extract<
  FileEvent,
  {
    type: "auth";
  }
> & {
  connectionId: string;
};
type Connection = {
  id: string;
  host: Host;
  directoryRevision: number;
} & (
  | { status: "connecting" | "reconnecting" | "disconnecting" }
  | { status: "connected"; directory: string }
);
type PointerDrag = {
  side: Side;
  paths: string[];
  x: number;
  y: number;
  pointerId: number;
  started: boolean;
  clickedPath: string;
};
interface Props {
  hosts: Host[];
  active: boolean;
  directoryRevision: number;
  requestedHostId: string | null;
  onHostRequestHandled(id: string): void;
  notify(message: string): void;
  onConnected(host: Host): void;
  onHostSystem(host: Host, icon: HostIconId): void;
}
export function FileTransferView({
  hosts: sshHosts,
  active,
  directoryRevision,
  requestedHostId,
  onHostRequestHandled,
  notify,
  onConnected,
  onHostSystem,
}: Props) {
  const { t } = useI18n();
  const hosts = useMemo(
    () => sshHosts.filter((host) => host.jumpserverMenu !== true),
    [sshHosts],
  );
  const desktop = isTauri();
  const platform = detectPlatform(import.meta.env.TAURI_ENV_PLATFORM, desktop, navigator);
  const mac = platform === "macos";
  const revealLabel = !desktop ? undefined
    : mac ? t("在 Finder 中显示")
    : platform === "windows" ? t("在文件资源管理器中显示")
    : platform === "linux" ? t("在文件管理器中显示")
    : undefined;
  const [hostId, setHostId] = useState("");
  const [switchHostId, setSwitchHostId] = useState<string | null>(null);
  const selectedHost = hosts.find((host) => host.id === hostId);
  const [connection, setConnection] = useState<Connection | null>(null);
  const [local, setLocal] = useState<DirectoryListing | null>(null);
  const [remote, setRemote] = useState<DirectoryListing | null>(null);
  const [localBusy, setLocalBusy] = useState(false);
  const [remoteBusy, setRemoteBusy] = useState(false);
  const [localError, setLocalError] = useState("");
  const [remoteError, setRemoteError] = useState("");
  const [localSelected, setLocalSelected] = useState(new Set<string>());
  const [remoteSelected, setRemoteSelected] = useState(new Set<string>());
  const [jobs, setJobs] = useState<TransferJob[]>([]);
  const [queueOpen, setQueueOpen] = useState(false);
  const queueId = useId();
  const queueTrigger = useRef<HTMLButtonElement>(null);
  const queuePanel = useRef<HTMLElement>(null);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [mutation, setMutation] = useState<FileMutation | null>(null);
  const [folderName, setFolderName] = useState("");
  const [mutationError, setMutationError] = useState("");
  const [mutationBusy, setMutationBusy] = useState(false);
  const mutationRunning = useRef(false);
  const [challenges, setChallenges] = useState<AuthChallenge[]>([]);
  const [dragPreview, setDragPreview] = useState<{
    side: Side;
    count: number;
    x: number;
    y: number;
  } | null>(null);
  const [dropTarget, setDropTarget] = useState<Side | null>(null);
  const localPane = useRef<HTMLDivElement>(null);
  const remotePane = useRef<HTMLDivElement>(null);
  const alive = useRef(true);
  const initialized = useRef(false);
  const connectionRef = useRef<Connection | null>(null);
  const hostSwitchClose = useRef<Promise<boolean> | null>(null);
  const localRef = useRef<DirectoryListing | null>(null);
  const remoteRef = useRef<DirectoryListing | null>(null);
  const remoteHome = useRef<string | null>(null);
  const localDesired = useRef<string | undefined>(undefined);
  const remoteDesired = useRef<string | null>(null);
  const localGeneration = useRef(0);
  const remoteGeneration = useRef(0);
  const localQueue = useRef(Promise.resolve());
  const remoteQueue = useRef(Promise.resolve());
  const running = useRef<string | null>(null);
  const preparing = useRef<string | null>(null);
  const pointerDrag = useRef<PointerDrag | null>(null);
  const progressUpdates = useRef(new Map<string, FileProgress>());
  const progressTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const auth = challenges[0];
  const conflict = jobs.find((job) => job.status === "conflict");
  const needsDecision = auth !== undefined || conflict !== undefined;
  const historyVisible = active && historyOpen && !needsDecision;
  const mutationListing = mutation?.side === "local" ? local : remote;
  const transferRunning = running.current !== null;
  const mutationVisible =
    active &&
    !needsDecision &&
    mutation !== null &&
    mutation.directoryRevision === directoryRevision &&
    (mutation.kind === "create"
      ? mutationListing?.path === mutation.listing.path
      : mutationListing === mutation.listing &&
        !(mutation.side === "local" ? localBusy : remoteBusy)) &&
    (mutation.side === "local" ||
      (connection?.status === "connected" && connection.id === mutation.connectionId));
  const modalPending = historyVisible || needsDecision || mutationVisible;
  const latest = useRef({ active, hosts, enqueue, notify, modalPending, directoryRevision });
  latest.current = { active, hosts, enqueue, notify, modalPending, directoryRevision };
  function showLocal(listing: DirectoryListing) {
    localRef.current = listing;
    localDesired.current = listing.path;
    setLocal(listing);
    setLocalSelected(new Set());
  }
  function showRemote(listing: DirectoryListing) {
    remoteRef.current = listing;
    remoteDesired.current = listing.path;
    setRemote(listing);
    setRemoteSelected(new Set());
  }
  function readLocal(path?: string): Promise<void> {
    const generation = ++localGeneration.current;
    localDesired.current = path;
    setLocalBusy(true);
    setLocalError("");
    const task = localQueue.current.then(async () => {
      if (!alive.current || generation !== localGeneration.current) return;
      try {
        const listing = await invoke<DirectoryListing>("list_local_files", {
          path,
        });
        if (alive.current && generation === localGeneration.current)
          showLocal(listing);
      } catch (error) {
        if (alive.current && generation === localGeneration.current) {
          localDesired.current =
            localRef.current === null ? undefined : localRef.current.path;
          setLocalError(String(error));
        }
      } finally {
        if (alive.current && generation === localGeneration.current)
          setLocalBusy(false);
      }
    });
    localQueue.current = task;
    return task;
  }
  function readRemote(path: string): Promise<void> {
    const current = connectionRef.current;
    if (current === null || current.status !== "connected")
      return Promise.resolve();
    const generation = ++remoteGeneration.current;
    remoteDesired.current = path;
    setRemoteBusy(true);
    setRemoteError("");
    const task = remoteQueue.current.then(async () => {
      if (
        !alive.current ||
        generation !== remoteGeneration.current ||
        connectionRef.current?.id !== current.id
      )
        return;
      try {
        const listing = await invoke<DirectoryListing>("list_remote_files", {
          id: current.id,
          path,
        });
        if (
          alive.current &&
          generation === remoteGeneration.current &&
          connectionRef.current?.id === current.id
        )
          showRemote(listing);
      } catch (error) {
        if (
          alive.current &&
          generation === remoteGeneration.current &&
          connectionRef.current?.id === current.id
        ) {
          try {
            if (await ensureRemote(current, path) !== current) return;
          } catch (probeError) {
            error = probeError;
          }
          if (connectionRef.current === current && generation === remoteGeneration.current) {
            remoteDesired.current = remoteRef.current === null ? null : remoteRef.current.path;
            setRemoteError(String(error));
          }
        }
      } finally {
        if (
          alive.current &&
          generation === remoteGeneration.current &&
          connectionRef.current?.id === current.id
        )
          setRemoteBusy(false);
      }
    });
    remoteQueue.current = task;
    return task;
  }
  useEffect(() => {
    if (active && desktop && !initialized.current) {
      initialized.current = true;
      void readLocal();
    }
  }, [active, desktop]);
  useEffect(() => {
    if (!active || needsDecision) setHistoryOpen(false);
  }, [active, needsDecision]);
  useEffect(() => {
    if (!mutationVisible) setMutation(null);
  }, [mutationVisible]);
  useEffect(
    () => () => {
      alive.current = false;
      localGeneration.current++;
      remoteGeneration.current++;
      if (progressTimer.current !== null) clearTimeout(progressTimer.current);
      const current = connectionRef.current;
      connectionRef.current = null;
      if (current !== null)
        void invoke("disconnect_files", { id: current.id }).catch((error) =>
          latest.current.notify(
            t("关闭文件连接失败：{value0}", { value0: String(error) }),
          ),
        );
    },
    [],
  );
  function receiveEvent(id: string, event: FileEvent) {
    if (!alive.current || connectionRef.current?.id !== id) return;
    if (event.type === "hostSystem") {
      onHostSystem(connectionRef.current.host, event.icon);
      return;
    }
    if (event.type === "hostSystemError") {
      notify(t("系统识别未完成：{error}", { error: event.message }));
      return;
    }
    if (event.type === "auth") {
      setChallenges((previous) => [
        ...previous,
        { ...event, connectionId: id },
      ]);
      return;
    }
    progressUpdates.current.set(event.transferId, event);
    if (progressTimer.current !== null) return;
    progressTimer.current = setTimeout(() => {
      progressTimer.current = null;
      if (!alive.current) return;
      const updates = new Map(progressUpdates.current);
      progressUpdates.current.clear();
      setJobs((previous) =>
        previous.map((job) =>
          !isFinishedTransfer(job.status) && updates.has(job.id)
            ? { ...job, progress: updates.get(job.id) }
            : job,
        ),
      );
    }, 100);
  }
  async function connect(
    host: Host,
    restorePath?: string,
    expectedDirectory?: string,
  ): Promise<Connection | null> {
    if (
      !alive.current ||
      !latest.current.active ||
      connectionRef.current !== null
    )
      return null;
    if (!desktop) {
      setRemoteError(t("请在 Termfaro 桌面应用中连接远程文件系统。"));
      return null;
    }
    const next: Connection = {
      id: crypto.randomUUID(),
      host,
      directoryRevision,
      status: restorePath === undefined ? "connecting" : "reconnecting",
    };
    connectionRef.current = next;
    setConnection(next);
    setRemoteError("");
    const channel = new Channel<FileEvent>();
    channel.onmessage = (event) => receiveEvent(next.id, event);
    const current = () => alive.current && connectionRef.current === next;
    let opened = false;
    try {
      const directory = expectedDirectory === undefined
        ? (await invoke<DataDirectoryInfo>("get_data_directory")).directory
        : expectedDirectory;
      const checkTarget = () => {
        if (directoryRevision !== latest.current.directoryRevision)
          throw new Error(t("数据目录已切换，请从当前主机列表重新连接。"));
        const saved = latest.current.hosts.find((item) => item.id === host.id);
        if (saved === undefined || !sameHostConnection(saved, host))
          throw new Error(t("所选连接已变化，请重新选择。"));
      };
      if (!current()) return null;
      checkTarget();
      const home = await invoke<DirectoryListing>("connect_files", {
        id: next.id,
        host,
        expectedDirectory: directory,
        onEvent: channel,
      });
      opened = true;
      if (!current()) {
        await invoke("disconnect_files", { id: next.id }).catch((error) =>
          latest.current.notify(t("关闭文件连接失败：{value0}", { value0: String(error) })),
        );
        return null;
      }
      const listing = restorePath === undefined || restorePath === home.path
        ? home
        : await invoke<DirectoryListing>("list_remote_files", { id: next.id, path: restorePath });
      if (!current()) return null;
      checkTarget();
      const connected: Connection = { ...next, status: "connected", directory };
      connectionRef.current = connected;
      setConnection(connected);
      remoteHome.current = home.path;
      showRemote(listing);
      onConnected(host);
      return connected;
    } catch (error) {
      if (!current()) return null;
      if (opened && !(await disconnect())) return null;
      connectionRef.current = null;
      setConnection(null);
      setRemoteError(String(error));
      setChallenges([]);
      return null;
    }
  }
  async function disconnect(recovering = false) {
    const current = connectionRef.current;
    if (current === null || current.status === "disconnecting") return false;
    const closing: Connection = { ...current, status: "disconnecting" };
    connectionRef.current = closing;
    setConnection(closing);
    let closeError = "";
    try {
      await invoke("disconnect_files", { id: current.id });
    } catch (error) {
      closeError = t("关闭连接时发生错误：{value0}", { value0: String(error) });
    }
    if (!alive.current || connectionRef.current?.id !== current.id)
      return false;
    // The backend removes this connection before attempting process cleanup.
    connectionRef.current = null;
    setConnection(null);
    setChallenges([]);
    remoteGeneration.current++;
    remoteRef.current = null;
    remoteDesired.current = null;
    remoteHome.current = null;
    setRemote(null);
    setRemoteSelected(new Set());
    setRemoteBusy(false);
    if (closeError) setRemoteError(closeError);
    if (recovering && !closeError) return true;
    setJobs((previous) =>
      finishTransfers(previous, (job) => {
        if (job.connectionId !== current.id) return;
        if (
          closeError &&
          (job.status === "running" || job.status === "cancelling")
        )
          return { status: "error", error: closeError };
        return { status: "cancelled" };
      }),
    );
    return closeError === "";
  }
  async function ensureRemote(current: Connection, path: string) {
    if (connectionRef.current !== current || current.status !== "connected") return null;
    const healthy = await invoke<boolean>("file_connection_alive", { id: current.id });
    if (connectionRef.current !== current) return null;
    if (healthy) return current;
    if (!(await disconnect(true))) return null;
    let restored: Connection | null = null;
    if (directoryRevision !== current.directoryRevision) {
      setRemoteError(t("数据目录已切换，请从当前主机列表重新连接。"));
    } else if (latest.current.active) {
      restored = await connect(current.host, path, current.directory);
    } else {
      setRemoteError(t("文件连接已断开，请重新连接。"));
    }
    if (!alive.current) return null;
    // Only jobs that haven't started may follow a fresh connection to the same host.
    const next = restored;
    setJobs((previous) => next === null
      ? finishTransfers(previous, (job) => job.connectionId === current.id
          ? { status: "cancelled" } : undefined)
      : previous.map((job) => job.connectionId === current.id && job.status === "queued"
          ? { ...job, connectionId: next.id, overwrite: false } : job));
    return next;
  }
  function enqueue(direction: Direction, paths: string[], destination: string) {
    const current = connectionRef.current;
    if (
      !latest.current.active ||
      latest.current.modalPending ||
      current === null ||
      current.status !== "connected" ||
      paths.length === 0
    )
      return;
    setJobs((previous) => [
      ...previous,
      {
        id: crypto.randomUUID(),
        connectionId: current.id,
        direction,
        paths,
        destination,
        overwrite: false,
        status: "queued",
      },
    ]);
  }
  function currentListing(side: Side, listing: DirectoryListing) {
    return side === "local"
      ? localRef.current === listing && localDesired.current === listing.path
      : remoteRef.current === listing &&
        remoteDesired.current === listing.path &&
        connectionRef.current?.status === "connected";
  }
  async function copyPath(path: string) {
    try {
      await navigator.clipboard.writeText(path);
    } catch (error) {
      if (alive.current)
        notify(t("无法复制路径：{error}", { error: String(error) }));
    }
  }
  function fileAction(side: Side, listing: DirectoryListing, action: FileMenuAction) {
    if (
      !latest.current.active ||
      latest.current.modalPending ||
      mutationRunning.current ||
      !currentListing(side, listing)
    ) return;
    if (action.kind === "copy") {
      void copyPath(action.path);
      return;
    }
    if (action.kind === "reveal") {
      if (side !== "local" || revealLabel === undefined) return;
      void invoke("reveal_local_entry", { path: action.path }).catch((error) => {
        if (alive.current)
          notify(t("无法在文件管理器中显示：{error}", { error: String(error) }));
      });
      return;
    }
    if (action.kind === "transfer") {
      const target = side === "local" ? "remote" : "local";
      const destination = target === "local" ? localRef.current : remoteRef.current;
      if (destination !== null && currentListing(target, destination))
        enqueue(
          side === "local" ? "upload" : "download",
          action.entries.map((entry) => entry.path),
          destination.path,
        );
      return;
    }
    if (action.kind === "delete" && running.current !== null) {
      notify(t("传输进行中，完成后可以删除文件。"));
      return;
    }
    setFolderName("");
    setMutationError("");
    setMutation({
      ...action,
      side,
      listing,
      connectionId: side === "remote" ? connectionRef.current!.id : null,
      directoryRevision: latest.current.directoryRevision,
    });
  }
  async function submitFileMutation(action: FileMutation) {
    const { side, listing } = action;
    let id = action.connectionId;
    const sameContext = () =>
      alive.current &&
      latest.current.directoryRevision === action.directoryRevision &&
      (id === null ||
        (connectionRef.current?.id === id && connectionRef.current.status === "connected"));
    const displayed = side === "local" ? localRef.current : remoteRef.current;
    if (
      !mutationVisible ||
      mutationRunning.current ||
      !sameContext() ||
      displayed === null ||
      displayed.path !== listing.path ||
      !currentListing(side, displayed) ||
      (action.kind === "delete" && displayed !== listing)
    ) return;
    // A running transfer can replace one of the confirmed paths.
    if (action.kind === "delete" && running.current !== null) {
      notify(t("传输进行中，完成后可以删除文件。"));
      return;
    }
    mutationRunning.current = true;
    setMutationBusy(true);
    setMutationError("");
    try {
      if (id !== null) {
        const ready = await ensureRemote(connectionRef.current!, listing.path);
        if (ready === null) return;
        if (ready.id !== id) {
          if (action.kind === "delete" || remoteRef.current?.path !== listing.path) {
            notify(t("连接已恢复，请重新确认文件操作。"));
            return;
          }
          id = ready.id;
        }
        if (!sameContext()) return;
      }
      if (action.kind === "create") {
        try {
          await invoke("create_file_directory", {
            id,
            path: listing.path,
            name: folderName,
          });
        } catch (error) {
          if (!sameContext()) return;
          const message = t("无法新建文件夹：{error}", { error: String(error) });
          if (id !== null) {
            const current = connectionRef.current!;
            if (await ensureRemote(current, listing.path) !== current) {
              notify(message);
              return;
            }
          }
          setMutationError(message);
          return;
        }
      } else {
        let failures = 0;
        let firstError = "";
        for (const entry of action.entries) {
          if (!sameContext()) return;
          try {
            await invoke("delete_file_entry", {
              id,
              path: entry.path,
              recursive: entry.kind === "directory",
            });
          } catch (error) {
            failures++;
            firstError ||= t("无法删除 {name}：{error}", {
              name: entry.name,
              error: String(error),
            });
            if (id !== null && sameContext()) {
              const current = connectionRef.current!;
              if (await ensureRemote(current, listing.path) !== current) {
                notify(firstError);
                return;
              }
            }
          }
        }
        if (sameContext() && failures > 0)
          notify(
            failures === 1
              ? firstError
              : t("有 {count} 项未删除：{error}", {
                  count: failures,
                  error: firstError,
                }),
          );
      }
      if (!sameContext()) return;
      setMutation(null);
      if (side === "local" && localDesired.current === listing.path)
        await readLocal(listing.path);
      else if (side === "remote" && remoteDesired.current === listing.path)
        await readRemote(listing.path);
    } catch (error) {
      if (alive.current) notify(String(error));
    } finally {
      mutationRunning.current = false;
      if (alive.current) setMutationBusy(false);
    }
  }
  async function runTransfer(job: TransferJob) {
    let target = connectionRef.current;
    try {
      if (target?.id !== job.connectionId || remoteRef.current === null) return;
      preparing.current = job.id;
      target = await ensureRemote(target, remoteRef.current.path);
      if (target === null || preparing.current !== job.id || connectionRef.current !== target)
        return;
      preparing.current = null;
      setJobs((previous) =>
        previous.map((item) =>
          item.id === job.id
            ? { ...item, status: "running", error: undefined }
            : item,
        ),
      );
      const outcome = await invoke<TransferOutcome>("transfer_files", {
        id: target.id,
        transferId: job.id,
        direction: job.direction,
        paths: job.paths,
        destination: job.destination,
        overwrite: job.overwrite && target.id === job.connectionId,
      });
      if (!alive.current || connectionRef.current !== target)
        return;
      if (outcome.status === "conflict") {
        setJobs((previous) =>
          previous.map((item) =>
            item.id === job.id
              ? { ...item, status: "conflict", conflicts: outcome.paths }
              : item,
          ),
        );
      } else {
        const { status } = outcome;
        setJobs((previous) =>
          finishTransfers(previous, (item) =>
            item.id === job.id ? { status } : undefined,
          ),
        );
        if (
          job.direction === "upload" &&
          remoteDesired.current === job.destination
        )
          await readRemote(job.destination);
        if (
          job.direction === "download" &&
          localDesired.current === job.destination
        )
          await readLocal(job.destination);
      }
    } catch (error) {
      if (alive.current && target !== null && connectionRef.current === target) {
        setJobs((previous) =>
          finishTransfers(previous, (item) =>
            item.id === job.id
              ? { status: "error", error: String(error) }
              : undefined,
          ),
        );
        // The server may already have committed data. Restore browsing, never replay the job.
        if (preparing.current === null && remoteRef.current !== null)
          await ensureRemote(target, remoteRef.current.path).catch((probeError) =>
            notify(String(probeError)),
          );
      }
    } finally {
      preparing.current = null;
      if (running.current === job.id) running.current = null;
      if (alive.current) setJobs((previous) => [...previous]);
    }
  }
  useEffect(() => {
    if (
      running.current !== null ||
      mutationRunning.current ||
      remoteBusy ||
      connection?.status !== "connected" ||
      connectionRef.current !== connection ||
      jobs.some((job) => job.status === "conflict")
    )
      return;
    const next = jobs.find(
      (job) => job.status === "queued" && job.connectionId === connection.id,
    );
    if (next === undefined) return;
    running.current = next.id;
    void runTransfer(next);
  }, [jobs, connection, mutationBusy, remoteBusy]);
  async function cancelTransfer(job: TransferJob) {
    if (
      (job.status === "queued" || job.status === "conflict") &&
      (running.current !== job.id || preparing.current === job.id)
    ) {
      if (preparing.current === job.id) preparing.current = null;
      setJobs((previous) =>
        finishTransfers(previous, (item) =>
          item.id === job.id &&
          (item.status === "queued" || item.status === "conflict")
            ? { status: "cancelled" }
            : undefined,
        ),
      );
      return;
    }
    setJobs((previous) =>
      previous.map((item) =>
        item.id === job.id && item.status === "running"
          ? { ...item, status: "cancelling" }
          : item,
      ),
    );
    try {
      await invoke("cancel_file_transfer", {
        id: job.connectionId,
        transferId: job.id,
      });
    } catch (error) {
      if (!alive.current) return;
      setJobs((previous) =>
        previous.map((item) =>
          item.id === job.id && item.status === "cancelling"
            ? { ...item, status: "running" }
            : item,
        ),
      );
      notify(t("取消传输失败：{value0}", { value0: String(error) }));
    }
  }
  function destinationAt(side: Side, x: number, y: number): string | null {
    const pane = side === "local" ? localPane.current : remotePane.current;
    const listing = side === "local" ? localRef.current : remoteRef.current;
    if (
      pane === null ||
      listing === null ||
      !pointInPane({ x, y }, pane.getBoundingClientRect())
    )
      return null;
    const hit = document.elementFromPoint(x, y);
    if (hit?.closest(".ft-queue")) return null;
    const folder = hit?.closest<HTMLElement>("[data-directory-path]");
    if (folder !== null && folder !== undefined && pane.contains(folder))
      return folder.dataset.directoryPath!;
    return listing.path;
  }
  const dragCallbacks = useRef({ destinationAt, enqueue });
  dragCallbacks.current = { destinationAt, enqueue };
  useEffect(() => {
    function move(event: PointerEvent) {
      const drag = pointerDrag.current;
      if (drag === null || drag.pointerId !== event.pointerId) return;
      if (
        !drag.started &&
        Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 6
      )
        return;
      drag.started = true;
      const target = drag.side === "local" ? "remote" : "local";
      const destination = dragCallbacks.current.destinationAt(
        target,
        event.clientX,
        event.clientY,
      );
      setDropTarget(destination === null ? null : target);
      setDragPreview({
        side: drag.side,
        count: drag.paths.length,
        x: event.clientX,
        y: event.clientY,
      });
    }
    function finish(event: PointerEvent) {
      const drag = pointerDrag.current;
      if (drag === null || drag.pointerId !== event.pointerId) return;
      pointerDrag.current = null;
      setDropTarget(null);
      setDragPreview(null);
      if (!latest.current.active) return;
      if (!drag.started) {
        if (drag.paths.length > 1) {
          if (drag.side === "local")
            setLocalSelected(new Set([drag.clickedPath]));
          else setRemoteSelected(new Set([drag.clickedPath]));
        }
        return;
      }
      const target = drag.side === "local" ? "remote" : "local";
      const destination = dragCallbacks.current.destinationAt(
        target,
        event.clientX,
        event.clientY,
      );
      if (destination !== null)
        dragCallbacks.current.enqueue(
          drag.side === "local" ? "upload" : "download",
          drag.paths,
          destination,
        );
    }
    function cancel() {
      pointerDrag.current = null;
      setDropTarget(null);
      setDragPreview(null);
    }
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
    };
  }, []);
  useEffect(() => {
    if (!active || !desktop) {
      pointerDrag.current = null;
      setDragPreview(null);
      setDropTarget(null);
      return;
    }
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (
          disposed ||
          !latest.current.active ||
          latest.current.modalPending ||
          pointerDrag.current !== null
        )
          return;
        const drop = event.payload;
        if (drop.type === "leave") {
          setDropTarget(null);
          return;
        }
        // Wry forwards AppKit and GTK coordinates as points. Windows uses device pixels.
        const scale = platform === "windows" ? window.devicePixelRatio : 1;
        const destination = dragCallbacks.current.destinationAt(
          "remote",
          drop.position.x / scale,
          drop.position.y / scale,
        );
        const connected = connectionRef.current?.status === "connected";
        if (drop.type === "drop") {
          setDropTarget(null);
          if (destination !== null && connected)
            dragCallbacks.current.enqueue("upload", drop.paths, destination);
        } else setDropTarget(destination !== null && connected ? "remote" : null);
      })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error) =>
        latest.current.notify(
          t("无法监听系统文件拖放：{value0}", { value0: String(error) }),
        ),
      );
    return () => {
      disposed = true;
      if (unlisten !== undefined) unlisten();
    };
  }, [active, desktop, platform]);
  function beginDrag(
    side: Side,
    paths: string[],
    path: string,
    event: ReactPointerEvent<HTMLElement>,
  ) {
    if (
      event.button !== 0 ||
      event.shiftKey ||
      event.metaKey ||
      event.ctrlKey ||
      connectionRef.current?.status !== "connected"
    )
      return;
    event.currentTarget.setPointerCapture(event.pointerId);
    pointerDrag.current = {
      side,
      paths,
      clickedPath: path,
      x: event.clientX,
      y: event.clientY,
      pointerId: event.pointerId,
      started: false,
    };
  }
  const connected = connection?.status === "connected";
  const pendingJobs = jobs.filter((job) => !isFinishedTransfer(job.status));
  const pendingCount = pendingJobs.length;
  const finishedJobs = jobs.filter((job) => isFinishedTransfer(job.status));
  const failedCount = finishedJobs.filter((job) => job.status === "error").length;
  const currentTransfer = pendingJobs.find((job) => job.status === "running");
  const summaryProgress = currentTransfer?.progress;
  const summarySource = currentTransfer === undefined
    ? ""
    : summaryProgress?.path || currentTransfer.paths[0];
  const uploading = currentTransfer?.direction === "upload";
  const summaryPath = uploading ? displayLocalFilePath(summarySource) : summarySource;
  const lastSeparator = platform === "windows" && uploading
      ? Math.max(summaryPath.lastIndexOf("/"), summaryPath.lastIndexOf("\\"))
      : summaryPath.lastIndexOf("/");
  const summaryName = summaryPath.slice(lastSeparator + 1) || summaryPath;
  const queueAvailable = active && !modalPending && pendingCount > 0;
  const queueVisible = queueAvailable && queueOpen;
  const canSwitchHost = active && connected && pendingCount === 0 &&
    !modalPending && !mutationBusy && !remoteBusy;
  const switchTrigger = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!canSwitchHost) setSwitchHostId(null);
  }, [canSwitchHost, connection?.id]);
  useEffect(() => {
    if (!queueAvailable) setQueueOpen(false);
  }, [queueAvailable]);
  useEffect(() => {
    if (!queueVisible) return;
    function closeOutside(event: PointerEvent) {
      const target = event.target;
      if (
        target instanceof Node &&
        !queueTrigger.current?.contains(target) &&
        !queuePanel.current?.contains(target)
      ) {
        setQueueOpen(false);
      }
    }
    document.addEventListener("pointerdown", closeOutside, true);
    return () => document.removeEventListener("pointerdown", closeOutside, true);
  }, [queueVisible]);

  function closeQueue() {
    setQueueOpen(false);
    queueTrigger.current?.focus();
  }

  async function openRequestedHost(id: string, isCurrent: () => boolean) {
    const host = hosts.find((item) => item.id === id);
    if (host === undefined) {
      notify(t("主机已被删除，请重新选择。"));
      return;
    }
    setHostId(host.id);
    const current = connectionRef.current;
    if (current === null) {
      void connect(host);
      return;
    }
    if (
      current.status !== "disconnecting" &&
      current.directoryRevision === directoryRevision &&
      current.host.id === host.id &&
      sameHostConnection(current.host, host)
    )
      return;
    if (
      pendingCount > 0 || mutationRunning.current ||
      (current.status !== "connected" && hostSwitchClose.current === null)
    ) {
      notify(
        t("请先结束当前文件连接或传输，再连接 {name}。", { name: host.name }),
      );
      return;
    }
    hostSwitchClose.current ??= disconnect().finally(() => {
      hostSwitchClose.current = null;
    });
    if (!(await hostSwitchClose.current) || !isCurrent() ||
        latest.current.directoryRevision !== directoryRevision) return;
    const next = latest.current.hosts.find((item) => item.id === id);
    if (next === undefined) {
      notify(t("主机已被删除，请重新选择。"));
      return;
    }
    if (!sameHostConnection(host, next)) {
      notify(t("所选连接已变化，请重新选择。"));
      return;
    }
    void connect(next);
  }

  useLayoutEffect(() => {
    if (requestedHostId === null) return;
    if (!active) {
      onHostRequestHandled(requestedHostId);
      return;
    }
    let cancelled = false;
    void openRequestedHost(requestedHostId, () => !cancelled)
      .catch((error) => {
        if (!cancelled) notify(String(error));
      })
      .finally(() => {
        if (!cancelled) onHostRequestHandled(requestedHostId);
      });
    return () => {
      cancelled = true;
    };
  }, [requestedHostId, active, directoryRevision]);

  return (
    <section className="file-transfer" aria-label={t("双栏文件管理器")}>
      <div className="ft-panes">
        <FilePane
          side="local"
          paneRef={localPane}
          title={t("本地文件")}
          subtitle={t("此设备")}
          listing={local}
          busy={localBusy}
          error={localError}
          selection={localSelected}
          onSelection={setLocalSelected}
          onNavigate={(path) => void readLocal(path)}
          onHome={() => void readLocal()}
          onRefresh={() =>
            void readLocal(local === null ? undefined : local.path)
          }
          onDragStart={beginDrag}
          menuEnabled={active && !modalPending && !mutationBusy}
          canTransfer={connected && remote !== null && !remoteBusy}
          canDelete={!transferRunning}
          onFileAction={fileAction}
          revealLabel={revealLabel}
          mac={mac}
          dropTarget={dropTarget === "local"}
          available={desktop}
          emptyMessage={
            desktop
              ? t("正在读取本地目录…")
              : t("本地文件仅在 Termfaro 桌面应用中读取。")
          }
        />
        <div className="ft-divider" aria-hidden="true" />
        <FilePane
          side="remote"
          paneRef={remotePane}
          title={connection === null ? t("远程文件") : connection.host.name}
          titleAction={connected && (
            <div
              className="ft-host-switch"
              onBlur={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget)) setSwitchHostId(null);
              }}
              onKeyDownCapture={(event) => {
                if (event.key !== "Escape" || event.nativeEvent.isComposing) return;
                event.stopPropagation();
                setSwitchHostId(null);
                switchTrigger.current!.focus();
              }}
            >
              <button
                ref={switchTrigger}
                type="button"
                className="icon-button"
                title={t("切换主机")}
                aria-label={t("切换主机")}
                aria-expanded={switchHostId !== null}
                disabled={!canSwitchHost}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => setSwitchHostId(switchHostId === null ? "" : null)}
              >
                <ArrowRightLeft size={14} />
              </button>
              {canSwitchHost && switchHostId !== null && (
                <div className="ft-host-options">
                  <HostPicker
                    hosts={hosts}
                    value={switchHostId}
                    active={active}
                    autoFocus
                    onChange={setSwitchHostId}
                  />
                  <button
                    type="button"
                    className="button primary small"
                    disabled={switchHostId === connection.host.id ||
                      !hosts.some((host) => host.id === switchHostId)}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => {
                      setSwitchHostId(null);
                      void openRequestedHost(switchHostId, () => latest.current.active)
                        .catch((error) => notify(String(error)));
                    }}
                  >
                    {t("连接主机")}
                  </button>
                </div>
              )}
            </div>
          )}
          subtitle={connection === null ? t("未连接") : undefined}
          listing={remote}
          busy={remoteBusy}
          error={remoteError}
          selection={remoteSelected}
          onSelection={setRemoteSelected}
          onNavigate={(path) => void readRemote(path)}
          onHome={() => {
            if (remoteHome.current !== null)
              void readRemote(remoteHome.current);
          }}
          onRefresh={() => {
            if (remote !== null) void readRemote(remote.path);
          }}
          onDragStart={beginDrag}
          menuEnabled={active && !modalPending && !mutationBusy}
          canTransfer={local !== null && !localBusy}
          canDelete={!transferRunning}
          onFileAction={fileAction}
          mac={mac}
          dropTarget={dropTarget === "remote"}
          available={connected}
          emptyMessage=""
        >
          {connection === null ? (
            <div className="ft-connect">
              <Server size={32} strokeWidth={1.25} />
              <h2>{t("连接远程文件系统")}</h2>
              <p>{t("选择已保存的主机，通过 SFTP 浏览与传输文件。")}</p>
              <HostPicker
                hosts={hosts}
                value={hostId}
                active={active}
                onChange={setHostId}
              />
              <button
                className="button primary"
                disabled={selectedHost === undefined || !desktop}
                onClick={() => {
                  if (selectedHost !== undefined) void connect(selectedHost);
                }}
              >
                <Plug size={14} />
                {t("连接主机")}
              </button>
              {hosts.length === 0 && <span>{t("请先在首页添加主机。")}</span>}
              {!desktop && <span>{t("远程连接仅在桌面应用中可用。")}</span>}
            </div>
          ) : connection.status !== "connected" ? (
            <div className="ft-connect">
              <LighthouseLoader size={25} />
              <h2>
                {connection.status === "connecting"
                  ? t("正在连接…")
                  : connection.status === "reconnecting" ? t("正在重新连接…") : t("正在断开…")}
              </h2>
              <p>{connection.host.name}</p>
              <button
                className="button secondary"
                disabled={connection.status === "disconnecting"}
                onClick={() =>
                  void disconnect().catch((error) => notify(String(error)))
                }
              >
                {t("取消连接")}
              </button>
            </div>
          ) : null}
        </FilePane>
      </div>
      <div className="ft-connection-bar">
        <span className="ft-connection-label">
          <span className={`ft-state-dot ${connected ? "connected" : ""}`} />
          <span className="ft-connection-name">
            {connection === null
              ? t("远程未连接")
              : connection.status === "connected"
                ? `SFTP · ${connection.host.name}`
                : connection.status === "connecting"
                  ? t("正在连接 {value0}", { value0: connection.host.name })
                  : connection.status === "reconnecting" ? t("正在重新连接…") : t("正在断开连接")}
          </span>
        </span>
        <div
          className="ft-connection-center"
          onKeyDown={(event) => {
            if (
              event.key === "Escape" && queueVisible &&
              !event.nativeEvent.isComposing && event.keyCode !== 229
            ) {
              event.preventDefault();
              event.stopPropagation();
              closeQueue();
            }
          }}
        >
          {pendingCount > 0 ? (
            <button
              ref={queueTrigger}
              type="button"
              className="ft-transfer-summary"
              title={t("传输队列")}
              aria-expanded={queueVisible}
              aria-controls={queueVisible ? queueId : undefined}
              disabled={!queueAvailable}
              onClick={(event) => {
                setQueueOpen(!queueVisible);
                if (!queueVisible) event.currentTarget.focus();
              }}
            >
              {currentTransfer ? (
                <>
                  <span className="ft-summary-direction">
                    {uploading ? (
                      <ArrowUpFromLine size={13} aria-hidden="true" />
                    ) : (
                      <ArrowDownToLine size={13} aria-hidden="true" />
                    )}
                    {uploading ? t("上传") : t("下载")}
                  </span>
                  <span className="ft-summary-path" title={summaryPath}>
                    {summaryName}
                  </span>
                  {summaryProgress && summaryProgress.total > 0 && (
                    <progress
                      aria-hidden="true"
                      max={summaryProgress.total}
                      value={summaryProgress.transferred}
                    />
                  )}
                  <span className="ft-summary-bytes">
                    {summaryProgress
                      ? `${formatFileSize(summaryProgress.transferred)} / ${formatFileSize(summaryProgress.total)}`
                      : t("正在传输")}
                  </span>
                </>
              ) : (
                <span className="ft-summary-path">
                  {t("传输队列")}
                  {t(" · {value0} 项待完成", { value0: pendingCount })}
                </span>
              )}
              <ChevronUp size={13} aria-hidden="true" />
            </button>
          ) : (
            <span className="ft-status-hint">
              {t("支持文件与目录 · ⌘ / Ctrl 多选 · Shift 连选")}
            </span>
          )}
          {queueVisible && (
            <section
              ref={queuePanel}
              id={queueId}
              className="ft-queue"
              aria-label={t("传输队列")}
            >
              <header>
                <strong>
                  {t("传输队列")}
                  {t(" · {value0} 项待完成", { value0: pendingCount })}
                </strong>
                <button
                  type="button"
                  className="icon-button"
                  title={t("关闭")}
                  aria-label={t("关闭")}
                  onClick={closeQueue}
                >
                  <X size={14} aria-hidden="true" />
                </button>
              </header>
              <div className="ft-queue-list">
                {pendingJobs.map((job) => (
                  <TransferRow
                    key={job.id}
                    job={job}
                    onCancel={() => void cancelTransfer(job)}
                  />
                ))}
              </div>
            </section>
          )}
        </div>
        <div className="ft-connection-actions">
          <button
            type="button"
            className="button secondary small"
            aria-haspopup="dialog"
            onClick={() => setHistoryOpen(true)}
          >
            <History size={13} aria-hidden="true" />
            {t("传输记录")}
            {failedCount > 0 && (
              <span className="ft-history-failures">
                {t("{value0} 项失败", { value0: failedCount })}
              </span>
            )}
          </button>
          {connection !== null && (
            <button
              className="button secondary small"
              disabled={connection.status === "disconnecting"}
              onClick={() =>
                void disconnect().catch((error) => notify(String(error)))
              }
            >
              <Unplug size={13} />
              {connected ? t("断开") : t("取消连接")}
            </button>
          )}
        </div>
      </div>
      {mutationVisible && (
        <Modal
          labelledBy="ft-mutation-title"
          describedBy={
            mutation.kind === "delete" ? "ft-delete-description" : undefined
          }
          preventClose={mutationBusy}
          onClose={() => setMutation(null)}
        >
          <form
            className="modal ft-conflict-modal ft-mutation-modal"
            onSubmit={(event) => {
              event.preventDefault();
              void submitFileMutation(mutation);
            }}
          >
            <h2 id="ft-mutation-title">
              {mutation.kind === "create" ? t("新建文件夹") : t("删除所选项目？")}
            </h2>
            {mutation.kind === "create" ? (
              <>
                <p><code>{mutation.listing.path}</code></p>
                <label>
                  <span>{t("文件夹名称")}</span>
                  <input
                    value={folderName}
                    onChange={(event) => setFolderName(event.target.value)}
                    required
                    disabled={mutationBusy}
                    spellCheck={false}
                  />
                </label>
                {mutationError && (
                  <div className="ft-error" role="alert">{mutationError}</div>
                )}
              </>
            ) : (
              <>
                <p id="ft-delete-description">
                  {mutation.entries.some((entry) => entry.kind === "directory")
                    ? t("删除文件夹时，里面的文件和子文件夹也会一并删除。此操作无法撤销。")
                    : t("删除后无法恢复。")}
                </p>
                <ul>
                  {mutation.entries.map((entry) => (
                    <li key={entry.path}>
                      <code>{entry.path}</code>
                    </li>
                  ))}
                </ul>
              </>
            )}
            <footer className="modal-actions">
              <button
                type="button"
                className="button secondary"
                onClick={() => setMutation(null)}
                disabled={mutationBusy}
              >
                {t("取消")}
              </button>
              <button
                type="submit"
                className={`button ${mutation.kind === "create" ? "primary" : "danger"}`}
                disabled={mutationBusy || (mutation.kind === "delete" && transferRunning)}
                title={mutation.kind === "delete" && transferRunning
                  ? t("传输进行中，完成后可以删除文件。")
                  : undefined}
              >
                {mutation.kind === "create" ? t("创建") : t("删除")}
              </button>
            </footer>
          </form>
        </Modal>
      )}
      {historyVisible && (
        <Modal labelledBy="ft-history-title" onClose={() => setHistoryOpen(false)}>
          <section className="modal ft-history-modal">
            <header className="modal-heading">
              <h2 id="ft-history-title">{t("传输记录")}</h2>
              <button
                type="button"
                className="icon-button"
                aria-label={t("关闭")}
                title={t("关闭")}
                onClick={() => setHistoryOpen(false)}
              >
                <X size={16} />
              </button>
            </header>
            {finishedJobs.length === 0 ? (
              <p className="ft-history-empty">{t("暂无传输记录")}</p>
            ) : (
              <div className="ft-queue-list ft-history-list">
                {finishedJobs.reverse().map((job) => (
                  <TransferRow key={job.id} job={job} />
                ))}
              </div>
            )}
            <footer className="modal-actions">
              <button
                type="button"
                className="button secondary"
                disabled={finishedJobs.length === 0}
                onClick={() =>
                  setJobs((previous) =>
                    previous.filter((job) => !isFinishedTransfer(job.status)),
                  )
                }
              >
                {t("清除已结束")}
              </button>
            </footer>
          </section>
        </Modal>
      )}
      {dragPreview !== null && (
        <div
          className="ft-drag-preview"
          style={{ left: dragPreview.x + 14, top: dragPreview.y + 16 }}
        >
          <File size={14} />
          {dragPreview.count}
          {t("项")}
          {dragPreview.side === "local" ? t("上传") : t("下载")}
        </div>
      )}
      {active && auth !== undefined && (
        <SshAuthDialog
          key={auth.promptId}
          challenge={auth}
          hostName={connection === null ? t("远程主机") : connection.host.name}
          onAnswer={async (answer, useCredential) => {
            if (answer === null && !useCredential) {
              await disconnect();
              return;
            }
            await invoke("answer_file_auth", {
              id: auth.connectionId,
              promptId: auth.promptId,
              answer,
              useCredential,
            });
            if (alive.current)
              setChallenges((previous) =>
                previous.filter((item) => item.promptId !== auth.promptId),
              );
          }}
        />
      )}
      {active && auth === undefined && conflict !== undefined && (
        <Modal
          labelledBy="ft-conflict-title"
          onClose={() => void cancelTransfer(conflict)}
        >
          <section className="modal ft-conflict-modal">
            <h2 id="ft-conflict-title">{t("目标位置已有同名项目")}</h2>
            <p>{t("继续会覆盖以下项目。取消将保留目标文件。")}</p>
            <ul>
              {conflict.conflicts!.map((path) => (
                <li key={path}>
                  <code>{path}</code>
                </li>
              ))}
            </ul>
            <footer className="modal-actions">
              <button
                className="button secondary"
                onClick={() => void cancelTransfer(conflict)}
              >
                {t("取消传输")}
              </button>
              <button
                className="button danger"
                onClick={() =>
                  setJobs((previous) =>
                    previous.map((job) =>
                      job.id === conflict.id
                        ? {
                            ...job,
                            status: "queued",
                            overwrite: true,
                            conflicts: undefined,
                          }
                        : job,
                    ),
                  )
                }
              >
                {t("覆盖并继续")}
              </button>
            </footer>
          </section>
        </Modal>
      )}
    </section>
  );
}
const fileColumns = [
  ["name", "名称"],
  ["size", "大小"],
  ["modified", "修改时间"],
] as const;

interface PaneProps {
  side: Side;
  paneRef: RefObject<HTMLDivElement | null>;
  title: string;
  titleAction?: ReactNode;
  subtitle?: string;
  listing: DirectoryListing | null;
  busy: boolean;
  error: string;
  selection: Set<string>;
  onSelection(selection: Set<string>): void;
  onNavigate(path: string): void;
  onHome(): void;
  onRefresh(): void;
  onDragStart(
    side: Side,
    paths: string[],
    path: string,
    event: ReactPointerEvent<HTMLElement>,
  ): void;
  menuEnabled: boolean;
  canTransfer: boolean;
  canDelete: boolean;
  onFileAction(side: Side, listing: DirectoryListing, action: FileMenuAction): void;
  revealLabel?: string;
  mac: boolean;
  dropTarget: boolean;
  available: boolean;
  emptyMessage: string;
  children?: ReactNode;
}
function FilePane({
  side,
  paneRef,
  title,
  titleAction,
  subtitle,
  listing,
  busy,
  error,
  selection,
  onSelection,
  onNavigate,
  onHome,
  onRefresh,
  onDragStart,
  menuEnabled,
  canTransfer,
  canDelete,
  onFileAction,
  revealLabel,
  mac,
  dropTarget,
  available,
  emptyMessage,
  children,
}: PaneProps) {
  const { t } = useI18n();
  const [path, setPath] = useState("");
  const [view, setView] = useState<"list" | "grid">("list");
  const [sort, setSort] = useState<FileSort>({
    key: "name",
    direction: "ascending",
  });
  const [searchOpen, setSearchOpen] = useState(false);
  const [query, setQuery] = useState("");
  const searchToggle = useRef<HTMLButtonElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const orderedEntries = useMemo(
    () => sortedFiles(listing === null ? [] : listing.entries, sort),
    [listing, sort],
  );
  const searchTerm = query.toLocaleLowerCase();
  const entries = useMemo(
    () =>
      searchTerm.length === 0
        ? orderedEntries
        : orderedEntries.filter((entry) =>
            entry.name.toLocaleLowerCase().includes(searchTerm),
          ),
    [orderedEntries, searchTerm],
  );
  const anchor = useRef<string | null>(null);
  const menuTrigger = useRef<HTMLElement>(null);
  const [menu, setMenu] = useState<{
    listing: DirectoryListing;
    point?: { x: number; y: number };
    entry: FileEntry | null;
    entries: FileEntry[];
  } | null>(null);
  const canOpenMenu = menuEnabled && available && !busy;
  const menuOpen = canOpenMenu && menu !== null && menu.listing === listing;
  const revealPath = menu?.entry?.path;
  useEffect(() => {
    setMenu(null);
  }, [canOpenMenu, listing, view]);
  useEffect(() => {
    setPath(
      listing === null
        ? ""
        : side === "local"
          ? displayLocalFilePath(listing.path)
          : listing.path,
    );
    anchor.current = null;
    setQuery("");
  }, [listing?.path, side]);
  useLayoutEffect(() => {
    if (searchOpen) searchInput.current?.focus();
  }, [searchOpen]);
  useEffect(() => {
    if (error && listing !== null)
      setPath(
        side === "local" ? displayLocalFilePath(listing.path) : listing.path,
      );
  }, [error, listing, side]);
  function changeSearch(value: string) {
    setQuery(value);
    anchor.current = null;
    setMenu(null);
    if (selection.size === 0 || value.length === 0) return;
    const term = value.toLocaleLowerCase();
    const visibleSelection = new Set(
      orderedEntries
        .filter(
          (entry) =>
            selection.has(entry.path) &&
            entry.name.toLocaleLowerCase().includes(term),
        )
        .map((entry) => entry.path),
    );
    if (visibleSelection.size !== selection.size) onSelection(visibleSelection);
  }
  function closeSearch() {
    changeSearch("");
    setSearchOpen(false);
    searchToggle.current?.focus();
  }
  function columnControls([key, label]: (typeof fileColumns)[number]) {
    const current = sort.key === key;
    const SortArrow = sort.direction === "ascending" ? ArrowUp : ArrowDown;
    return (
      <div className="ft-column-controls">
        <button
          type="button"
          className="ft-sort-button"
          aria-label={
            view === "grid" && current
              ? `${t(label)} · ${t(sort.direction === "ascending" ? "升序" : "降序")}`
              : undefined
          }
          aria-pressed={view === "grid" ? current : undefined}
          disabled={busy || !available}
          onClick={() =>
            setSort((previous) => ({
              key,
              direction:
                previous.key === key && previous.direction === "ascending"
                  ? "descending"
                  : "ascending",
            }))
          }
        >
          <span>{t(label)}</span>
          <SortArrow
            size={11}
            aria-hidden="true"
            visibility={current ? "visible" : "hidden"}
          />
        </button>
        {key === "name" && (
          <>
            <button
              ref={searchToggle}
              type="button"
              className="icon-button ft-search-toggle"
              aria-expanded={searchOpen}
              aria-controls={searchOpen ? `ft-${side}-search` : undefined}
              aria-label={t(searchOpen ? "关闭搜索" : "搜索文件名")}
              title={t(searchOpen ? "关闭搜索" : "搜索文件名")}
              disabled={busy || !available}
              onClick={() => {
                if (searchOpen) closeSearch();
                else setSearchOpen(true);
              }}
            >
              <Search size={14} aria-hidden="true" />
            </button>
            {searchOpen && (
              <input
                ref={searchInput}
                id={`ft-${side}-search`}
                className="ft-search-input"
                type="search"
                aria-label={t("搜索文件名")}
                placeholder={t("搜索文件名")}
                value={query}
                spellCheck={false}
                onChange={(event) => changeSearch(event.target.value)}
                onContextMenu={(event) => event.stopPropagation()}
                onKeyDown={(event) => {
                  event.stopPropagation();
                  if (
                    event.key === "Escape" &&
                    !event.nativeEvent.isComposing &&
                    event.keyCode !== 229
                  ) {
                    event.preventDefault();
                    closeSearch();
                  }
                }}
              />
            )}
          </>
        )}
      </div>
    );
  }
  function choose(entry: FileEntry, event: ReactPointerEvent<HTMLElement>) {
    if (event.button !== 0 || (mac && event.ctrlKey) || busy || !available)
      return;
    event.currentTarget.focus();
    const additive = event.metaKey || event.ctrlKey;
    const keepSelection =
      !additive && !event.shiftKey && selection.has(entry.path);
    const next = keepSelection
      ? selection
      : selectFilePaths(
          entries,
          selection,
          entry.path,
          anchor.current,
          event.shiftKey,
          additive,
        );
    if (!event.shiftKey) anchor.current = entry.path;
    onSelection(next);
    onDragStart(side, [...next], entry.path, event);
  }
  function openMenu(
    trigger: HTMLElement,
    entry: FileEntry | null,
    point?: { x: number; y: number },
  ) {
    if (!canOpenMenu || listing === null) return;
    let targets: FileEntry[] = [];
    if (entry !== null) {
      if (selection.has(entry.path))
        targets = entries.filter((item) => selection.has(item.path));
      else {
        targets = [entry];
        anchor.current = entry.path;
        onSelection(new Set([entry.path]));
      }
    }
    menuTrigger.current = trigger;
    trigger.focus({ preventScroll: true });
    setMenu({ listing, point, entry, entries: targets });
  }
  function pointerMenu(
    event: ReactMouseEvent<HTMLElement>,
    entry: FileEntry | null,
  ) {
    event.preventDefault();
    event.stopPropagation();
    openMenu(event.currentTarget, entry, { x: event.clientX, y: event.clientY });
  }
  function keyboardMenu(
    event: ReactKeyboardEvent<HTMLElement>,
    entry: FileEntry | null,
  ) {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))
      return false;
    event.preventDefault();
    event.stopPropagation();
    const bounds = event.currentTarget.getBoundingClientRect();
    openMenu(event.currentTarget, entry, { x: bounds.left, y: bounds.top });
    return true;
  }
  function performMenuAction(action: FileMenuAction) {
    if (!menuOpen) return;
    menuTrigger.current!.focus({ preventScroll: true });
    setMenu(null);
    onFileAction(side, menu.listing, action);
  }
  function openEntry(entry: FileEntry) {
    if (
      available &&
      !busy &&
      (entry.kind === "directory" || entry.kind === "symlink")
    )
      onNavigate(entry.path);
  }
  function handleEntryKey(
    entry: FileEntry,
    index: number,
    event: ReactKeyboardEvent<HTMLElement>,
  ) {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (busy || !available) {
      event.preventDefault();
      return;
    }
    if (keyboardMenu(event, entry)) return;
    if (event.key === "Enter") {
      event.preventDefault();
      openEntry(entry);
    }
    if (event.key === " ") {
      event.preventDefault();
      onSelection(
        selectFilePaths(
          entries,
          selection,
          entry.path,
          anchor.current,
          event.shiftKey,
          true,
        ),
      );
      if (!event.shiftKey) anchor.current = entry.path;
    }
    const vertical = event.key === "ArrowDown" || event.key === "ArrowUp";
    const horizontal =
      view === "grid" &&
      (event.key === "ArrowRight" || event.key === "ArrowLeft");
    if (!vertical && !horizontal) return;
    event.preventDefault();
    const items =
      event.currentTarget.parentElement!.querySelectorAll<HTMLElement>(
        "[data-entry]",
      );
    let step = 1;
    if (view === "grid" && vertical) {
      const top = items[0].getBoundingClientRect().top;
      step = 0;
      for (const item of items) {
        if (item.getBoundingClientRect().top !== top) break;
        step++;
      }
    }
    const forward = event.key === "ArrowDown" || event.key === "ArrowRight";
    if (view === "grid" && vertical) {
      const row = Math.floor(index / step);
      const lastRow = Math.floor((entries.length - 1) / step);
      if ((!forward && row === 0) || (forward && row === lastRow)) return;
    }
    const next = Math.max(
      0,
      Math.min(entries.length - 1, index + (forward ? step : -step)),
    );
    if (anchor.current === null) anchor.current = entry.path;
    onSelection(
      selectFilePaths(
        entries,
        selection,
        entries[next].path,
        anchor.current,
        event.shiftKey,
        event.ctrlKey || event.metaKey,
      ),
    );
    if (!event.shiftKey) anchor.current = entries[next].path;
    items[next].focus();
  }
  return (
    <div
      ref={paneRef}
      className={`ft-pane ${dropTarget ? "drop-target" : ""}`}
      aria-label={title}
    >
      <header className="ft-pane-header">
        <div className="ft-pane-title">
          {side === "local" ? <HardDrive size={16} /> : <Server size={16} />}
          <strong title={title}>{title}</strong>
          {titleAction}
          {subtitle !== undefined && <span>{subtitle}</span>}
        </div>
        <span className="ft-pane-count">
          {listing === null
            ? ""
            : t("{value0} 项", { value0: entries.length })}
          {selection.size > 0 &&
            ` · ${t("已选 {value0} 项", { value0: selection.size })}`}
        </span>
      </header>
      <div className="ft-pathbar">
        <button
          className="icon-button"
          aria-label={t("{value0}上一级", { value0: title })}
          title={t("上一级")}
          disabled={
            !available || busy || listing?.parent === null || listing === null
          }
          onClick={() => {
            if (listing !== null && listing.parent !== null)
              onNavigate(listing.parent);
          }}
        >
          <ArrowUp size={15} />
        </button>
        <button
          className="icon-button"
          aria-label={t("{value0}主目录", { value0: title })}
          title={t("主目录")}
          disabled={!available || busy}
          onClick={onHome}
        >
          <Home size={15} />
        </button>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (available && !busy && path.length > 0) {
              // An unchanged display must retain the native path, including long-path semantics.
              onNavigate(
                side === "local" &&
                  listing !== null &&
                  path === displayLocalFilePath(listing.path)
                  ? listing.path
                  : path,
              );
            }
          }}
        >
          <input
            aria-label={t("{value0}路径", { value0: title })}
            value={path}
            disabled={!available || busy}
            onChange={(event) => setPath(event.target.value)}
            placeholder={
              side === "local" ? t("本地目录路径") : t("远程目录路径")
            }
            spellCheck={false}
          />
        </form>
        <button
          className="icon-button"
          aria-label={t("刷新{value0}", { value0: title })}
          title={t("刷新")}
          disabled={!available || busy}
          onClick={onRefresh}
        >
          {busy ? (
            <LighthouseLoader size={15} />
          ) : (
            <RefreshCw size={15} />
          )}
        </button>
        <div
          className="ft-view-switch"
          role="group"
          aria-label={t("{value0}视图", { value0: title })}
        >
          <button
            type="button"
            className="icon-button"
            aria-label={t("列表视图")}
            title={t("列表视图")}
            aria-pressed={view === "list"}
            disabled={!available || busy}
            onClick={() => setView("list")}
          >
            <List size={14} />
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label={t("宫格视图")}
            title={t("宫格视图")}
            aria-pressed={view === "grid"}
            disabled={!available || busy}
            onClick={() => setView("grid")}
          >
            <LayoutGrid size={14} />
          </button>
        </div>
      </div>
      {error && (
        <div className="ft-error" role="alert">
          <CircleAlert size={14} />
          <span>{error}</span>
        </div>
      )}
      {listing !== null ? (
        <div
          className={`ft-table-scroll ${busy ? "loading" : ""}`}
          tabIndex={0}
          onContextMenu={(event) => pointerMenu(event, null)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (keyboardMenu(event, null)) return;
            if (
              (event.metaKey || event.ctrlKey) &&
              event.key.toLowerCase() === "a"
            ) {
              event.preventDefault();
              if (available && !busy)
                onSelection(new Set(entries.map((entry) => entry.path)));
            }
            if (event.key === "Escape" && available && !busy)
              onSelection(new Set());
          }}
        >
          {view === "list" ? (
            <table
              className="ft-file-table"
              role="grid"
              aria-label={title}
              aria-multiselectable="true"
            >
              <thead>
                <tr>
                  {fileColumns.map((column) => (
                    <th
                      key={column[0]}
                      scope="col"
                      aria-sort={
                        sort.key === column[0] ? sort.direction : undefined
                      }
                    >
                      {columnControls(column)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {entries.map((entry, index) => (
                  <tr
                    key={entry.path}
                    data-directory-path={
                      entry.kind === "directory" ? entry.path : undefined
                    }
                    data-entry="true"
                    className={selection.has(entry.path) ? "selected" : ""}
                    aria-selected={selection.has(entry.path)}
                    aria-haspopup="menu"
                    tabIndex={selection.has(entry.path) || index === 0 ? 0 : -1}
                    onPointerDown={(event) => choose(entry, event)}
                    onContextMenu={(event) => pointerMenu(event, entry)}
                    onDoubleClick={() => openEntry(entry)}
                    onKeyDown={(event) => handleEntryKey(entry, index, event)}
                  >
                    <td>
                      <span className="ft-filename">
                        {entry.kind === "directory" ? (
                          <Folder size={16} />
                        ) : entry.kind === "symlink" ? (
                          <FileSymlink size={16} />
                        ) : (
                          <File size={16} />
                        )}
                        <span title={entry.name}>{entry.name}</span>
                        {entry.kind === "directory" && (
                          <ChevronRight size={12} />
                        )}
                      </span>
                    </td>
                    <td>
                      {entry.kind === "directory"
                        ? "—"
                        : formatFileSize(entry.size)}
                    </td>
                    <td>{formatFileDate(entry.modified)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <>
              <div
                className="ft-grid-columns"
                role="group"
                aria-label={t("排序方式")}
              >
                {fileColumns.map((column) => (
                  <div key={column[0]}>{columnControls(column)}</div>
                ))}
              </div>
              <div
                className="ft-file-grid"
                role="listbox"
                aria-label={title}
                aria-multiselectable="true"
              >
                {entries.map((entry, index) => (
                  <div
                    key={entry.path}
                    role="option"
                    data-directory-path={
                      entry.kind === "directory" ? entry.path : undefined
                    }
                    data-entry="true"
                    className={`ft-file-tile ${selection.has(entry.path) ? "selected" : ""}`}
                    aria-selected={selection.has(entry.path)}
                    aria-haspopup="menu"
                    tabIndex={selection.has(entry.path) || index === 0 ? 0 : -1}
                    title={entry.name}
                    onPointerDown={(event) => choose(entry, event)}
                    onContextMenu={(event) => pointerMenu(event, entry)}
                    onDoubleClick={() => openEntry(entry)}
                    onKeyDown={(event) => handleEntryKey(entry, index, event)}
                  >
                    {entry.kind === "directory" ? (
                      <Folder size={28} aria-hidden="true" />
                    ) : entry.kind === "symlink" ? (
                      <FileSymlink size={28} aria-hidden="true" />
                    ) : (
                      <File size={28} aria-hidden="true" />
                    )}
                    <span>{entry.name}</span>
                  </div>
                ))}
              </div>
            </>
          )}
          {entries.length === 0 && (
            <div className="ft-folder-empty">
              <Folder size={28} strokeWidth={1.2} />
              <span>
                {t(listing.entries.length === 0
                  ? "此目录为空"
                  : "没有匹配的文件或文件夹。")}
              </span>
            </div>
          )}
        </div>
      ) : (
        <div className="ft-pane-empty">
          {children}
          {emptyMessage && (
            <>
              <Folder size={32} strokeWidth={1.2} />
              <p>{emptyMessage}</p>
              {error && (
                <button
                  className="button secondary"
                  disabled={busy || !available}
                  onClick={onRefresh}
                >
                  {t("重新读取")}
                </button>
              )}
            </>
          )}
        </div>
      )}
      {menuOpen && (
        <CardMenu
          anchor={menuTrigger}
          point={menu.point}
          id={`ft-${side}-menu`}
          label={t("文件操作")}
          onClose={() => setMenu(null)}
        >
          <button
            type="button"
            role="menuitem"
            onClick={() => performMenuAction({ kind: "create" })}
          >
            <FolderPlus size={15} aria-hidden="true" />
            {t("新建文件夹")}
          </button>
          {menu.entries.length > 0 && (
            <button
              type="button"
              role="menuitem"
              disabled={!canTransfer || menu.entries.some(
                (entry) => entry.kind !== "file" && entry.kind !== "directory",
              )}
              onClick={() => performMenuAction({ kind: "transfer", entries: menu.entries })}
            >
              {side === "local"
                ? <ArrowUpFromLine size={15} aria-hidden="true" />
                : <ArrowDownToLine size={15} aria-hidden="true" />}
              {side === "local" ? t("上传") : t("下载")}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            onClick={() => performMenuAction({
              kind: "copy",
              path: menu.entry === null ? menu.listing.path : menu.entry.path,
            })}
          >
            <Copy size={15} aria-hidden="true" />
            {t("复制路径")}
          </button>
          {revealLabel !== undefined && revealPath !== undefined && (
            <button
              type="button"
              role="menuitem"
              onClick={() => performMenuAction({ kind: "reveal", path: revealPath })}
            >
              <FolderSearch size={15} aria-hidden="true" />
              {revealLabel}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              menuTrigger.current!.focus({ preventScroll: true });
              setMenu(null);
              onRefresh();
            }}
          >
            <RefreshCw size={15} aria-hidden="true" />
            {t("刷新")}
          </button>
          {menu.entries.length > 0 && (
            <button
              type="button"
              role="menuitem"
              className="danger-text"
              disabled={!canDelete}
              title={canDelete ? undefined : t("传输进行中，完成后可以删除文件。")}
              onClick={() => performMenuAction({ kind: "delete", entries: menu.entries })}
            >
              <Trash2 size={15} aria-hidden="true" />
              {t("删除")}
            </button>
          )}
        </CardMenu>
      )}
      {dropTarget && (
        <div className="ft-drop-label">
          {side === "remote" ? (
            <ArrowUpFromLine size={17} />
          ) : (
            <ArrowDownToLine size={17} />
          )}
          {side === "remote"
            ? t("释放以上传到此目录")
            : t("释放以下载到此目录")}
        </div>
      )}
    </div>
  );
}
function TransferRow({
  job,
  onCancel,
}: {
  job: TransferJob;
  onCancel?(): void;
}) {
  const { t } = useI18n();
  const labels: Record<TransferJob["status"], string> = {
    queued: t("等待中"),
    running: t("正在传输"),
    cancelling: t("正在取消…"),
    completed: t("已完成"),
    cancelled: t("已取消"),
    conflict: t("等待确认覆盖"),
    error: t("失败"),
  };
  const progress = job.progress;
  const percentage =
    progress === undefined || progress.total === 0
      ? 0
      : Math.min(
          100,
          Math.round((progress.transferred / progress.total) * 100),
        );
  const cancellable = ["queued", "running", "conflict"].includes(job.status);
  const destination =
    job.direction === "download"
      ? displayLocalFilePath(job.destination)
      : job.destination;
  return (
    <article className={`ft-job ${job.status}`}>
      <span className="ft-job-icon">
        {job.status === "completed" ? (
          <Check size={15} />
        ) : job.status === "error" ? (
          <CircleAlert size={15} />
        ) : job.direction === "upload" ? (
          <ArrowUpFromLine size={15} />
        ) : (
          <ArrowDownToLine size={15} />
        )}
      </span>
      <div className="ft-job-details">
        <div>
          <strong>
            {job.direction === "upload" ? t("上传") : t("下载")}{" "}
            {job.paths.length}
            {t("项")}
          </strong>
          <span title={destination}>{destination}</span>
        </div>
        {job.error ? (
          <p className="ft-job-error">{job.error}</p>
        ) : progress !== undefined &&
          ["running", "cancelling"].includes(job.status) ? (
          <>
            <span
              className="ft-job-path"
              title={
                job.direction === "upload"
                  ? displayLocalFilePath(progress.path)
                  : progress.path
              }
            >
              {job.direction === "upload"
                ? displayLocalFilePath(progress.path)
                : progress.path}
            </span>
            <progress
              max={100}
              value={percentage}
              aria-label={t("当前文件进度")}
            />
          </>
        ) : null}
      </div>
      <span className="ft-job-state">
        {labels[job.status]}
        {job.status === "running" && progress !== undefined
          ? ` · ${formatFileSize(progress.transferred)} / ${formatFileSize(progress.total)}`
          : ""}
      </span>
      {cancellable && onCancel !== undefined && (
        <button
          className="icon-button"
          title={t("取消传输")}
          aria-label={t("取消传输")}
          onClick={onCancel}
        >
          <X size={14} />
        </button>
      )}
    </article>
  );
}
