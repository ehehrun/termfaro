import { CardMenu } from "./components/CardMenu";
import { version as appVersion } from "../package.json";
import p256License from "../public/licenses/p256-MIT.txt?raw";
import ifAddrsLicense from "../public/licenses/if-addrs-MIT.txt?raw";
import qrCodeLicense from "../public/licenses/qrcode-MIT.txt?raw";
import ringLicense from "../public/licenses/ring-LICENSE.txt?raw";
import ringBoringSslLicense from "../public/licenses/ring-BoringSSL.txt?raw";
import ringOtherLicense from "../public/licenses/ring-other-bits.txt?raw";
import desApacheLicense from "../public/licenses/des-APACHE.txt?raw";
import desMitLicense from "../public/licenses/des-MIT.txt?raw";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useId,
  useMemo,
  useReducer,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { detectPlatform, usesMetaKey } from "./platform";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { listen } from "@tauri-apps/api/event";
import type { SessionWindowClaim, SessionWindowPayload } from "./SessionWindow";
import {
  ArrowDownToLine,
  ArrowDownWideNarrow,
  ArrowUpNarrowWide,
  ArrowUpFromLine,
  Check,
  ChevronDown,
  PanelRightClose,
  PanelRightOpen,
  ChevronRight,
  CircleHelp,
  Cable,
  Cloud,
  Code2,
  Copy,
  Ellipsis,
  FileKey2,
  Fingerprint,
  Folder,
  History,
  Activity,
  LayoutGrid,
  List,
  LockKeyhole,
  Monitor,
  Palette,
  Plus,
  QrCode,
  RadioTower,
  Search,
  Send,
  Server,
  Settings2,
  ShieldCheck,
  Terminal,
  Trash2,
  Unplug,
  UsersRound,
  X,
} from "lucide-react";
import { LighthouseLoader } from "./components/LighthouseLoader";
import { HostEditor } from "./components/HostEditor";
import { ConnectionSortMenu } from "./components/ConnectionSortMenu";
import { GroupEditor } from "./components/GroupEditor";
import { HostGroupCards } from "./components/HostGroupCards";
import { connectionIconColor } from "./connectionIconColor";
import { HostIcon } from "./components/HostIcon";
import type { HostIconId } from "./hostIcons";
import { isDirectSsh, sameHostConnection } from "./hostIdentity";
import {
  defaultConnectionSortField,
  sortedConnections,
  type ConnectionSortDirection,
  type ConnectionSortField,
} from "./connectionSort";
import { LocalTerminalEditor } from "./components/LocalTerminalEditor";
import { LocalTerminalCard } from "./components/LocalTerminalCard";
import { SavedWorkspaceCard } from "./components/SavedWorkspaceCard";
import { SavedWorkspaceEditor } from "./components/SavedWorkspaceEditor";
import {
  createSavedWorkspaceRoot,
  restoreSavedWorkspace,
} from "./savedWorkspace";
import { SerialConnectionEditor } from "./components/SerialConnectionEditor";
import { SerialConnectionCard } from "./components/SerialConnectionCard";
import { hostGroupNames, putHostGroup, removeHostGroup } from "./hostGroups";
import {
  moveConnectionsToGroup,
  removeConnections,
  selectedConnections,
} from "./hostSelection";
import { useHostSelection } from "./useHostSelection";
import { QuickConnectView } from "./components/QuickConnectView";
import { parseQuickConnect } from "./quickConnect";
import { Modal } from "./components/Modal";
import { CloudSyncView } from "./components/CloudSyncView";
import { FileTransferView } from "./components/FileTransferView";
import { SnippetsView, TunnelsView } from "./components/LibraryViews";
import { SnippetEditor } from "./components/SnippetEditor";
import { SnippetRunDialog } from "./components/SnippetRunDialog";
import { snippetAppliesToHost, snippetTerminalCommandError } from "./snippets";
import { CredentialsView } from "./components/CredentialsView";
import { KnownHostsView } from "./components/KnownHostsView";
import { ConnectionLogsView } from "./components/ConnectionLogsView";
import { HealthScansView } from "./components/HealthScansView";
import { BroadcastCommandPanel } from "./components/BroadcastCommandPanel";
import { broadcastCommandError, broadcastTargets } from "./broadcastCommand";
import {
  StorageSettings,
  type DataDirectoryInfo,
  type StorageSettingsInput,
} from "./components/StorageSettings";
import { WorkspaceUnlockDialog } from "./components/WorkspaceUnlockDialog";
import { WorkspaceImportDialog } from "./components/WorkspaceImportDialog";
import { DeviceTransferDialog } from "./components/DeviceTransferDialog";
import {
  ProfileManagerDialog,
  ProfileSendDialog,
  type ProfileCatalog,
  type ProfileInboxItem,
  type ProfileSelection,
  type ProfileSendRequest,
} from "./components/ProfileDialogs";
import { AppSecurityGate } from "./components/AppSecurityGate";
import { AppearanceSettings } from "./components/AppearanceSettings";
import {
  resolveAppAppearance,
  resolveAppTheme,
  type CustomTheme,
} from "./appTheme";
import { sessionTheme, updateHostThemes } from "./sessionTheme";
import { useSystemTheme } from "./useSystemTheme";
import {
  defaultMouseHighlight,
  type MouseHighlightSettings,
} from "./mouseHighlight";
import { isImeKeyEvent } from "./terminalKeyboard";
import {
  TerminalSidebar,
  type TerminalSidebarTab,
} from "./components/TerminalSidebar";
import { I18nProvider, useI18n } from "./I18nContext";
import {
  translate,
  loadLanguage,
  resolveLanguage,
  type MessageKey,
  type TranslationValues,
} from "./i18n";
import {
  fontFamily,
  loadFont,
  releaseUnusedFonts,
  type FontSelection,
  type UiPreferences,
} from "./fonts";
import {
  TerminalWorkspace,
  type DragSource,
  type SplitDrop,
  type TerminalWorkspaceHandle,
} from "./components/TerminalWorkspace";
import { SessionTabMenu } from "./components/SessionTabMenu";
import { SessionTitleEditor } from "./components/SessionTitleEditor";
import type {
  SessionRequest,
  TerminalController,
  TerminalEvent,
} from "./components/TerminalPane";
import {
  emptyWorkspace,
  newHost,
  newLocalTerminal,
  newSerialConnection,
} from "./types";
import type {
  Credential,
  Host,
  HostGroup,
  HostProtocol,
  LocalTerminal,
  SerialConnection,
  SavedWorkspace,
  Snippet,
  Workspace,
} from "./types";
import { initialNavigation, isHomePage, navigationReducer } from "./navigation";
import type { Page, ToolPage } from "./navigation";
import type { Session, SessionAttachment, SessionUnlockMethods, SessionWindowController } from "./sessionTypes";
import { sessionStatusText } from "./sessionStatus";
import {
  restoreSessionTabs,
  snapshotSessionTabs,
  type StoredSessionRestore,
} from "./sessionRestore";
import { useSessionRestoreWriter } from "./sessionRestoreWriter";
import {
  initialSessionLayout,
  sessionLayoutReducer,
  findSessionGroup,
  getActiveSessionKey,
  collectSessionKeys,
  type SessionLayoutAction,
  type DropEdge,
} from "./sessionLayout";
type PendingImport = {
  workspace: Workspace;
  source: string;
  warnings: string[];
  cloud?: boolean;
  onAccepted?: () => void;
};
interface WorkspaceImportFile {
  id: string;
  name: string;
}
interface CredentialStorageInfo {
  storage: "file" | "keychain";
  warning?: string;
}
interface PendingSnippetRun {
  snippet: Snippet;
  host: Host;
  key: string;
  directoryRevision: number;
  dispatching: boolean;
  resolve(): void;
  reject(error: unknown): void;
}
type HostListKind = HostProtocol | "jumpserver" | "local";

const platform = detectPlatform(
  import.meta.env.TAURI_ENV_PLATFORM,
  isTauri(),
  navigator,
);
const desktop =
  isTauri() &&
  (platform === "macos" || platform === "windows" || platform === "linux");
const isMac = platform === "macos";
const metaKey = usesMetaKey(platform);
const commandKey = metaKey ? "⌘" : "Ctrl";
const pageTitles = {
  hosts: "主机",
  sessions: "终端会话",
  transfer: "文件传输",
  keys: "凭据库",
  knownHosts: "已知主机",
  logs: "日志",
  health: "健康扫描",
  snippets: "命令片段",
  tunnels: "端口转发",
  vault: "云端同步",
  about: "关于与隐私",
  settings: "系统设置",
} as const satisfies Record<Page, string>;

const workspaceInitials =
  typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
    : null;

export function App({
  initialLanguages,
}: {
  initialLanguages: readonly string[];
}) {
  const [workspace, setWorkspace] = useState<Workspace>(emptyWorkspace);
  const workspaceRef = useRef(workspace);
  const usageQueue = useRef<Promise<void>>(Promise.resolve());
  const [ready, setReady] = useState(false);
  const [workspaceChecked, setWorkspaceChecked] = useState(false);
  const [workspaceLocked, setWorkspaceLocked] = useState(true);
  const [credentials, setCredentials] = useState<Credential[]>([]);
  const credentialsRef = useRef<Credential[]>([]);
  const [credentialStorage, setCredentialStorage] =
    useState<CredentialStorageInfo["storage"]>("file");
  const [credentialError, setCredentialError] = useState("");
  const [credentialsLoading, setCredentialsLoading] = useState(false);
  const credentialsLoaded = useRef(false);
  const credentialRequest = useRef<Promise<void> | null>(null);
  const [unlocking, setUnlocking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [mouseHighlightSaving, setMouseHighlightSaving] = useState(false);
  const [startupError, setStartupError] = useState("");
  const [{ page, toolTabs, openedHomePages }, dispatchNavigation] = useReducer(
    navigationReducer,
    initialNavigation,
  );
  const homeActive = isHomePage(page);
  const [fileTransferVisited, setFileTransferVisited] = useState(false);
  const [fileTransferHostId, setFileTransferHostId] = useState<string | null>(
    null,
  );
  const [connectDialogOpen, setConnectDialogOpen] = useState(false);
  const [sshImportOpen, setSshImportOpen] = useState(false);
  const [sshImportBusy, setSshImportBusy] = useState(false);
  const [sshImportError, setSshImportError] = useState("");
  const [healthPreselection, setHealthPreselection] = useState<string[]>();
  const [connectInput, setConnectInput] = useState("");
  const [workspaceMenuOpen, setWorkspaceMenuOpen] = useState(false);
  const workspaceMenuTrigger = useRef<HTMLButtonElement>(null);
  const workspaceMenuId = useId();
  const [profileCatalog, setProfileCatalog] = useState<ProfileCatalog | null>(
    null,
  );
  const [profileManagerOpen, setProfileManagerOpen] = useState(false);
  const [profileSelection, setProfileSelection] =
    useState<ProfileSelection | null>(null);
  const activeProfile = profileCatalog?.profiles.find(
    (profile) =>
      profile.id === profileCatalog.activeId && profile.id !== "default",
  );
  const profileDestinations =
    profileCatalog === null
      ? []
      : profileCatalog.profiles.filter(
          (profile) =>
            profile.id !== "default" && profile.id !== profileCatalog.activeId,
        );
  const profileDialogOpen = profileManagerOpen || profileSelection !== null;
  const [deviceTransferHostIds, setDeviceTransferHostIds] = useState<
    readonly string[] | null
  >(null);
  const deviceTransferOpen = deviceTransferHostIds !== null;
  const canOpenDeviceTransfer =
    desktop && ready && !workspaceLocked && !saving && !unlocking;
  const canSendToProfile =
    canOpenDeviceTransfer && profileDestinations.length > 0;
  const storageSettingsOpen = page === "settings";
  const [appearanceSettingsOpen, setAppearanceSettingsOpen] = useState(false);
  const [nativeSettingsRequested, setNativeSettingsRequested] = useState(false);
  const connectDialogVisible =
    connectDialogOpen &&
    !workspaceLocked &&
    !storageSettingsOpen &&
    !appearanceSettingsOpen;
  const [storageProtection, setStorageProtection] =
    useState<DataDirectoryInfo["protection"]>("unconfigured");
  const [legacyDirectory, setLegacyDirectory] = useState<string>();
  const [passwordUnlockOpen, setPasswordUnlockOpen] = useState(false);
  const [dataDirectoryRevision, setDataDirectoryRevision] = useState(0);
  const dataDirectoryRevisionRef = useRef(0);
  const [query, setQuery] = useState("");
  const [group, setGroup] = useState<string | null>(null);
  const [hostListFilter, setHostListFilter] =
    useState<"all" | HostListKind>("all");
  const [hostDeletion, setHostDeletion] = useState<{
    ids: string[];
    directoryRevision: number;
  } | null>(null);
  const [hostDeletionError, setHostDeletionError] = useState("");
  const [view, setView] = useState<"grid" | "list">("grid");
  const [sortField, setSortField] = useState<ConnectionSortField>(
    defaultConnectionSortField,
  );
  const [sortDirection, setSortDirection] =
    useState<ConnectionSortDirection>("desc");
  const [editor, setEditor] = useState<Host | null>(null);
  const [editingExisting, setEditingExisting] = useState(false);
  const [groupEditor, setGroupEditor] = useState<HostGroup | null>(null);
  const [originalGroupName, setOriginalGroupName] = useState<string | null>(
    null,
  );
  const [localEditor, setLocalEditor] = useState<LocalTerminal | null>(null);
  const [editingLocalExisting, setEditingLocalExisting] = useState(false);
  const [serialEditor, setSerialEditor] = useState<SerialConnection | null>(
    null,
  );
  const [editingSerialExisting, setEditingSerialExisting] = useState(false);
  const [snippetEditor, setSnippetEditor] = useState<{
    snippet: Snippet;
    page: Page;
    directoryRevision: number;
  } | null>(null);
  const [workspaceEditor, setWorkspaceEditor] = useState<{
    profile: SavedWorkspace;
    editing: boolean;
    page: "hosts" | "sessions";
    directoryRevision: number;
    hosts: Host[];
    localTerminals: LocalTerminal[];
    serialConnections: SerialConnection[];
  } | null>(null);
  const workspaceCaptureInFlight = useRef(false);
  const workspaceCaptureRevision = useRef(0);
  const [localEditorPage, setLocalEditorPage] = useState<"hosts" | "sessions">(
    "hosts",
  );
  const [localEditorSessionKey, setLocalEditorSessionKey] = useState<
    string | null
  >(null);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [sessionLayout, setSessionLayout] = useState(initialSessionLayout);
  const layoutRef = useRef(initialSessionLayout);
  const restoreDirectories = useRef(new Map<number, string>());
  const [restoreScope, setRestoreScope] = useState<{
    revision: number;
    directory: string;
  } | null>(null);
  const activeSession = getActiveSessionKey(sessionLayout);
  const [broadcast, setBroadcast] = useState<{
    groupId: string;
    directoryRevision: number;
  } | null>(null);
  const [broadcastSending, setBroadcastSending] = useState(false);
  const broadcastInFlight = useRef(false);
  const broadcastEpoch = useRef(0);
  const snippetRunInFlight = useRef(false);
  const snippetRunRevision = useRef(0);
  const pendingSnippetRun = useRef<PendingSnippetRun | null>(null);
  const [snippetRunKey, setSnippetRunKey] = useState<string | null>(null);
  const [snippetRunTarget, setSnippetRunTarget] = useState<{
    id: string;
    directoryRevision: number;
  } | null>(null);
  const broadcastContext = useRef({ page, ready, workspaceLocked, sessions });
  broadcastContext.current = { page, ready, workspaceLocked, sessions };
  useLayoutEffect(() => {
    snippetRunRevision.current++;
  }, [
    page,
    activeSession,
    dataDirectoryRevision,
    workspaceLocked,
    connectDialogOpen,
  ]);
  useLayoutEffect(() => {
    workspaceCaptureRevision.current++;
  }, [
    page,
    sessionLayout.activeGroupId,
    dataDirectoryRevision,
    workspaceLocked,
    appearanceSettingsOpen,
    storageSettingsOpen,
    connectDialogOpen,
    editor,
    localEditor,
    serialEditor,
    groupEditor,
    workspaceEditor,
    snippetEditor,
  ]);
  const [transferDialog, setTransferDialog] = useState<
    "export" | "export-hosts" | WorkspaceImportFile | null
  >(null);
  const importPicking = useRef(false);
  const nativeImportRequested = useRef(false);
  const [nativeImportSignal, wakeNativeImport] = useReducer(
    (signal: number) => signal + 1,
    0,
  );
  const requestNativeImport = useCallback(() => {
    nativeImportRequested.current = true;
    wakeNativeImport();
  }, []);
  const [pendingImport, setPendingImport] = useState<PendingImport | null>(
    null,
  );
  const cloudSyncEnabledRef = useRef(false);
  const [notice, setNotice] = useState<{ text: string; error: boolean } | null>(
    null,
  );
  const [preferences, setPreferences] = useState<UiPreferences>({
    theme: "system",
  });
  const preferencesRef = useRef(preferences);
  const mouseHighlightDirectoryRevision = dataDirectoryRevisionRef.current;
  const appearance = preferences.appearance ?? "system";
  const mouseHighlight = preferences.mouseHighlight ?? defaultMouseHighlight;
  const terminalTheme = preferences.theme;
  const customThemes =
    preferences.customThemes === undefined ? [] : preferences.customThemes;
  const language =
    preferences.language === undefined ? "system" : preferences.language;
  const [resolvedLanguage, setResolvedLanguage] = useState(() =>
    resolveLanguage("system", initialLanguages),
  );
  const languageRef = useRef(resolvedLanguage);
  const languageRevision = useRef(0);
  languageRef.current = resolvedLanguage;
  const t = useCallback(
    (key: MessageKey, values?: TranslationValues) =>
      translate(languageRef.current, key, values),
    [],
  );
  const i18n = useMemo(
    () => ({ language: resolvedLanguage, t }),
    [resolvedLanguage, t],
  );
  const preferencesDraft = useRef<Partial<UiPreferences> | null>(null);
  const [themeError, setThemeError] = useState("");
  const [fontRestoreError, setFontRestoreError] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const hostActions = useRef<HTMLDivElement>(null);
  const importMenuButton = useRef<HTMLButtonElement>(null);
  const [sessionMenu, setSessionMenu] = useState<{
    key: string;
    scope: "group" | "pane";
    x: number;
    y: number;
  } | null>(null);
  const [renameSession, setRenameSession] = useState<{
    key: string;
    title: string;
  } | null>(null);
  const [terminalSidebarOpen, setTerminalSidebarOpen] = useState(false);
  const [terminalSidebarTab, setTerminalSidebarTab] =
    useState<TerminalSidebarTab>("search");
  const [terminalSearchHistory, setTerminalSearchHistory] = useState(
    () => new Map<string, string[]>(),
  );
  const [dragPreview, setDragPreview] = useState<{
    x: number;
    y: number;
    title: string;
  } | null>(null);
  const [splitDrop, setSplitDrop] = useState<SplitDrop | null>(null);
  const [tabDrop, setTabDrop] = useState<{
    targetGroupId: string;
    position: "before" | "after";
  } | null>(null);
  const workspaceTabs = useRef<HTMLDivElement>(null);
  const tabScrollFrame = useRef<number | null>(null);
  const terminalWorkspace = useRef<TerminalWorkspaceHandle>(null);
  const shell = useRef<HTMLDivElement>(null);
  function setFocusMode(mode: "pointer" | "keyboard") {
    const element = shell.current!;
    if (element.dataset.focusMode !== mode) element.dataset.focusMode = mode;
  }
  const terminalDrag = useRef<{
    source: DragSource;
    x: number;
    y: number;
    pointerId: number;
    element: HTMLElement;
    started: boolean;
  } | null>(null);
  const tabHover = useRef<{
    groupId: string;
    timer: ReturnType<typeof setTimeout>;
  } | null>(null);
  const suppressTabClick = useRef(false);
  const controllers = useRef(new Map<string, TerminalController>());
  const vncControllers = useRef(new Map<string, SessionWindowController>());
  const [sessionWindowReady, setSessionWindowReady] = useState(false);
  const [dockRequestSignal, wakeDockRequests] = useReducer((value: number) => value + 1, 0);
  const dockRequestInFlight = useRef(false);
  const [sessionWindowContext] = useState(() => crypto.randomUUID());
  const [movingSession, setMovingSession] = useState<string | null>(null);
  const movingSessionRef = useRef<string | null>(null);
  const sessionTransfers = useRef(
    new Map<string, { key: string; controller: SessionWindowController; vnc?: boolean }>(),
  );
  const sessionReturns = useRef(new Map<string, string | null>());
  const mainWindowClosing = useRef(false);
  const [sessionAttachments, setSessionAttachments] = useState(
    () => new Map<string, SessionAttachment>(),
  );
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const search = useRef<HTMLInputElement>(null);
  const saveInFlight = useRef(false);
  const unlockInFlight = useRef(false);
  const canClaimNativeImport =
    ready &&
    workspaceChecked &&
    !workspaceLocked &&
    !saving &&
    !unlocking &&
    !nativeSettingsRequested &&
    !storageSettingsOpen &&
    !appearanceSettingsOpen &&
    !connectDialogVisible &&
    !sshImportOpen &&
    !deviceTransferOpen &&
    !profileDialogOpen &&
    transferDialog === null &&
    pendingImport === null;
  const canClaimNativeImportRef = useRef(canClaimNativeImport);
  canClaimNativeImportRef.current = canClaimNativeImport;
  const [systemThemeSettled, setSystemThemeSettled] = useState(!desktop);
  const systemDark = useSystemTheme(
    desktop,
    (error) => notify(t("无法读取系统主题：{error}", { error: String(error) }), true),
    () => setSystemThemeSettled(true),
  );
  const focusedSession = sessions.find(
    (session) => session.key === activeSession,
  );
  const terminalSidebarAvailable =
    page === "sessions" &&
    focusedSession !== undefined &&
    focusedSession.request.kind !== "vnc";
  const snippetSessionHostId =
    focusedSession !== undefined &&
    focusedSession.directoryRevision === dataDirectoryRevision &&
    focusedSession.request.kind === "ssh"
      ? focusedSession.request.host.id
      : null;
  const snippetsAvailable =
    ready &&
    !workspaceLocked &&
    (page !== "sessions" ||
      focusedSession === undefined ||
      focusedSession.directoryRevision === dataDirectoryRevision);
  const currentGroup = sessionLayout.groups.find(
    (group) => group.id === sessionLayout.activeGroupId,
  );
  const terminalSearchKeys = useMemo(
    () => currentGroup === undefined ? [] : collectSessionKeys(currentGroup.root),
    [currentGroup?.root],
  );
  // Focus and divider movements don't change the search scope.
  const terminalSidebarKey = JSON.stringify([
    sessionLayout.activeGroupId,
    ...terminalSearchKeys,
  ]);
  const commandTargets = broadcastTargets(
    sessions,
    currentGroup,
    dataDirectoryRevision,
  );
  const broadcastVisible =
    broadcast !== null &&
    page === "sessions" &&
    ready &&
    !workspaceLocked &&
    !storageSettingsOpen &&
    !appearanceSettingsOpen &&
    !deviceTransferOpen &&
    !profileDialogOpen &&
    broadcast.groupId === currentGroup?.id &&
    broadcast.directoryRevision === dataDirectoryRevision &&
    commandTargets.length >= 2;
  useEffect(() => {
    if (broadcast !== null && !broadcastVisible) setBroadcast(null);
  }, [broadcast, broadcastVisible]);
  useEffect(() => {
    if (workspaceLocked || storageSettingsOpen || appearanceSettingsOpen)
      setDeviceTransferHostIds(null);
  }, [workspaceLocked, storageSettingsOpen, appearanceSettingsOpen]);
  useLayoutEffect(() => {
    broadcastEpoch.current++;
  }, [
    page,
    sessionLayout.activeGroupId,
    dataDirectoryRevision,
    workspaceLocked,
    connectDialogOpen,
  ]);
  const appPalette = resolveAppAppearance(appearance, systemDark);
  const colorScheme = appPalette.colorScheme;
  const terminalFontFamily = fontFamily(preferences.terminalFont, "terminal");
  const sessionWindowAppearance = useRef({
    preferences,
    systemDark,
    resolvedLanguage,
  });
  sessionWindowAppearance.current = {
    preferences,
    systemDark,
    resolvedLanguage,
  };

  const notify = useCallback((text: string, error = false) => {
    if (toastTimer.current) clearTimeout(toastTimer.current);
    setNotice({ text, error });
    toastTimer.current = setTimeout(
      () => setNotice(null),
      error ? 12000 : 5000,
    );
  }, []);
  const notifyRestoreError = useCallback(
    (error: unknown) => notify(String(error), true),
    [notify],
  );
  const sessionRestoreWriter = useSessionRestoreWriter(notifyRestoreError);

  useLayoutEffect(() => {
    if (
      restoreScope === null ||
      workspaceLocked ||
      restoreScope.revision !== dataDirectoryRevisionRef.current
    )
      return;
    const revisions = new Set<number>();
    for (const [revision, directory] of restoreDirectories.current) {
      if (directory === restoreScope.directory) revisions.add(revision);
    }
    sessionRestoreWriter.schedule(
      snapshotSessionTabs(
        sessionLayout,
        sessions,
        revisions,
        sessionAttachments,
      ),
    );
  }, [
    restoreScope,
    sessionLayout,
    sessions,
    sessionAttachments,
    workspaceLocked,
    sessionRestoreWriter,
  ]);

  useEffect(() => {
    if (!desktop) return;
    let disposed = false;
    let stop: (() => void) | undefined;
    void getCurrentWebviewWindow()
      .onCloseRequested(async (event) => {
        if (mainWindowClosing.current) {
          event.preventDefault();
          return;
        }
        mainWindowClosing.current = true;
        await Promise.all(
          [...sessionReturns.current.keys()].map((transferId) =>
            invoke("cancel_session_transfer", { transferId }).catch(
              notifyRestoreError,
            ),
          ),
        );
        await sessionRestoreWriter.flush().catch(notifyRestoreError);
      })
      .then((unlisten) => {
        if (disposed) unlisten();
        else stop = unlisten;
      })
      .catch(notifyRestoreError);
    return () => {
      disposed = true;
      stop?.();
    };
  }, [desktop, sessionRestoreWriter, notifyRestoreError]);

  useLayoutEffect(() => {
    document.documentElement.lang = resolvedLanguage;
  }, [resolvedLanguage]);
  useEffect(() => {
    if (language !== "system") return;
    let active = true;
    const update = () => {
      const current = ++languageRevision.current;
      const next = resolveLanguage("system", navigator.languages);
      void loadLanguage(next)
        .then(() => {
          if (active && current === languageRevision.current)
            setResolvedLanguage(next);
        })
        .catch((error) => {
          if (active && current === languageRevision.current)
            notify(String(error), true);
        });
    };
    window.addEventListener("languagechange", update);
    update();
    return () => {
      active = false;
      languageRevision.current += 1;
      window.removeEventListener("languagechange", update);
    };
  }, [language, preferences, notify]);
  const backgroundUpdate = useRef<Promise<void>>(Promise.resolve());
  const mainPresented = useRef(false);
  useLayoutEffect(() => {
    const background = appPalette.style["--background"];
    document.documentElement.style.colorScheme = colorScheme;
    document.documentElement.style.color = appPalette.style["--foreground"];
    document.documentElement.style.setProperty("--window-background", background);
    if (!desktop || !ready || !systemThemeSettled) return;
    let current = true;
    const nativeWindow = getCurrentWebviewWindow();
    // Serialize native writes so a slow previous palette cannot overwrite a newer one.
    const update = backgroundUpdate.current.then(async () => {
      if (!current) return;
      try {
        await nativeWindow.setBackgroundColor(background);
      } catch (error) {
        if (!current) return;
        notify(t("窗口背景更新失败：") + String(error), true);
      }
      if (current && !mainPresented.current) {
        await invoke("present_main_window");
        mainPresented.current = true;
        if (isMac) wakeDockRequests();
      }
    });
    backgroundUpdate.current = update.catch((error) => {
      if (current) notify(String(error), true);
    });
    return () => { current = false; };
  }, [appPalette, colorScheme, desktop, ready, systemThemeSettled, notify, t]);

  useEffect(() => {
    releaseUnusedFonts(preferences);
  }, [preferences.appFont, preferences.terminalFont]);
  const checkWorkspace = useCallback(async () => {
    if (unlockInFlight.current) return;
    unlockInFlight.current = true;
    setUnlocking(true);
    setStartupError("");
    setWorkspaceChecked(false);
    if (!desktop) {
      setWorkspaceLocked(false);
      setWorkspaceChecked(true);
      setReady(true);
      unlockInFlight.current = false;
      setUnlocking(false);
      return;
    }
    try {
      const catalog = await invoke<ProfileCatalog>("list_profiles");
      setProfileCatalog(catalog);
      const info = await invoke<DataDirectoryInfo>("bootstrap_app_storage");
      setStorageProtection(info.protection);
      setLegacyDirectory(info.legacyDirectory);
      if (info.protection === "local") {
        await loadAppData();
        setWorkspaceLocked(false);
      } else {
        setWorkspaceLocked(true);
      }
      setWorkspaceChecked(true);
    } catch (error) {
      setWorkspaceLocked(true);
      setStartupError(String(error));
    } finally {
      unlockInFlight.current = false;
      setUnlocking(false);
      setReady(true);
    }
  }, []);
  useEffect(() => {
    void checkWorkspace();
    return () => {
      if (toastTimer.current) clearTimeout(toastTimer.current);
    };
  }, [checkWorkspace]);

  async function loadAppData(password?: string) {
    const directoryRevision = dataDirectoryRevisionRef.current;
    const opened = await invoke<Workspace>("load_workspace", { password });
    const [loadedPreferences, provider] = await Promise.all([
      invoke<UiPreferences>("load_preferences"),
      invoke<CredentialStorageInfo>("get_credentials_storage"),
    ]);
    const selected =
      preferencesDraft.current === null
        ? loadedPreferences
        : { ...loadedPreferences, ...preferencesDraft.current };
    const nextLanguage = resolveLanguage(
      selected.language === undefined ? "system" : selected.language,
      navigator.languages,
    );
    await loadLanguage(nextLanguage);
    await restoreFonts(selected);
    languageRevision.current += 1;
    setResolvedLanguage(nextLanguage);
    preferencesRef.current = selected;
    setPreferences(selected);
    if (preferencesDraft.current !== null) await persistPreferences(selected);
    workspaceRef.current = opened;
    setWorkspace(opened);
    setSessions((previous) =>
      updateHostThemes(
        previous,
        opened.hosts,
        directoryRevision,
        opened.localTerminals,
        opened.serialConnections,
      ),
    );
    setCredentialStorage(provider.storage);
    credentialsLoaded.current = false;
    credentialsRef.current = [];
    setCredentials([]);
    setCredentialError("");
    await restoreOpenSessions(directoryRevision);
    if (provider.storage === "file") {
      try {
        await loadCredentials();
      } catch (error) {
        notify(t("无法读取凭据：{error}", { error: String(error) }), true);
      }
    }
    if (isMac) {
      try {
        await invoke("apply_mouse_highlight", {
          settings: selected.mouseHighlight ?? defaultMouseHighlight,
        });
      } catch (error) {
        notify(String(error), true);
      }
    }
  }

  async function restoreOpenSessions(revision: number) {
    if (restoreDirectories.current.has(revision)) return;
    try {
      const { directory, snapshot } =
        await invoke<StoredSessionRestore>("load_session_restore");
      if (revision !== dataDirectoryRevisionRef.current) return;
      sessionRestoreWriter.reset(directory, snapshot);
      restoreDirectories.current.set(revision, directory);
      if (snapshot !== null) {
        const restored = restoreSessionTabs(
          snapshot,
          layoutRef.current,
          revision,
          directory,
        );
        layoutRef.current = restored.layout;
        setSessionLayout(restored.layout);
        const current = workspaceRef.current;
        const restoredSessions = updateHostThemes(
          restored.sessions,
          current.hosts,
          revision,
          current.localTerminals,
          current.serialConnections,
        );
        setSessions((previous) => [...previous, ...restoredSessions]);
      }
      setRestoreScope({ revision, directory });
    } catch (error) {
      notifyRestoreError(error);
    }
  }

  function loadCredentials(): Promise<void> {
    if (credentialRequest.current !== null) return credentialRequest.current;
    const revision = dataDirectoryRevisionRef.current;
    const request = (async () => {
      setCredentialsLoading(true);
      setCredentialError("");
      try {
        const records = await invoke<Credential[]>("list_credentials");
        if (revision !== dataDirectoryRevisionRef.current) return;
        credentialsRef.current = records;
        setCredentials(records);
        credentialsLoaded.current = true;
      } catch (error) {
        if (revision === dataDirectoryRevisionRef.current)
          setCredentialError(String(error));
        throw error;
      } finally {
        credentialRequest.current = null;
        if (revision === dataDirectoryRevisionRef.current)
          setCredentialsLoading(false);
      }
    })();
    credentialRequest.current = request;
    return request;
  }

  useEffect(() => {
    if (
      !desktop ||
      page !== "keys" ||
      workspaceLocked ||
      saving ||
      unlocking ||
      credentialsLoaded.current ||
      credentialError !== ""
    )
      return;
    void loadCredentials().catch((error) =>
      notify(t("无法读取凭据：{error}", { error: String(error) }), true),
    );
  }, [
    page,
    workspaceLocked,
    saving,
    unlocking,
    credentialStorage,
    credentialError,
    dataDirectoryRevision,
  ]);

  useLayoutEffect(() => {
    if (!menuOpen) return;
    if (page !== "hosts" || !ready || !workspaceChecked || workspaceLocked) {
      setMenuOpen(false);
      return;
    }
    const element = hostActions.current!;
    element.querySelector<HTMLButtonElement>('[role="menuitem"]')!.focus();
    function dismiss(event: PointerEvent) {
      if (!element.contains(event.target as Node)) setMenuOpen(false);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [menuOpen, page, ready, workspaceChecked, workspaceLocked]);

  async function unlockWorkspace(password?: string) {
    if (!workspaceChecked || unlockInFlight.current || saveInFlight.current)
      return;
    if (storageProtection === "password" && password === undefined) {
      setStartupError("");
      setPasswordUnlockOpen(true);
      return;
    }
    unlockInFlight.current = true;
    setUnlocking(true);
    setStartupError("");
    try {
      await loadAppData(password);
      setWorkspaceLocked(false);
      setPasswordUnlockOpen(false);
    } catch (error) {
      setWorkspaceLocked(true);
      setStartupError(String(error));
    } finally {
      unlockInFlight.current = false;
      setUnlocking(false);
    }
  }

  async function runProfileAction<T>(action: () => Promise<T>): Promise<T> {
    if (
      saveInFlight.current ||
      unlockInFlight.current ||
      credentialRequest.current !== null
    )
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    saveInFlight.current = true;
    setSaving(true);
    try {
      return await action();
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  function openProfiles() {
    setWorkspaceMenuOpen(false);
    setPasswordUnlockOpen(false);
    setProfileManagerOpen(true);
  }

  async function createProfile(name: string, password: string) {
    await runProfileAction(async () => {
      const catalog = await invoke<ProfileCatalog>("create_profile", {
        name,
        password,
      });
      setProfileCatalog(catalog);
    });
  }

  async function switchProfile(id: string) {
    await runProfileAction(async () => {
      await sessionRestoreWriter.flush().catch(notifyRestoreError);
      await invoke("switch_profile", { id });
    });
  }

  function openProfileSend(selection: ProfileSelection) {
    if (!canSendToProfile || saveInFlight.current || unlockInFlight.current)
      return;
    setProfileSelection(selection);
  }

  async function sendProfileItems(request: ProfileSendRequest) {
    await runProfileAction(() => invoke("send_profile_items", { ...request }));
    notify(t("已发送到用户空间"));
  }

  async function acceptProfileItems(item: ProfileInboxItem) {
    await runProfileAction(async () => {
      const result = await invoke<{ workspace: Workspace; warning?: string }>(
        "accept_profile_items",
        { id: item.id },
      );
      workspaceRef.current = result.workspace;
      setWorkspace(result.workspace);
      if (item.credentials !== 0) {
        credentialsLoaded.current = false;
        try {
          await loadCredentials();
        } catch (error) {
          notify(t("无法读取凭据：{error}", { error: String(error) }), true);
        }
      }
      if (result.warning) notify(result.warning, true);
    });
  }

  async function discardProfileItems(id: string) {
    await runProfileAction(() => invoke("discard_profile_items", { id }));
  }

  useEffect(() => {
    function key(event: KeyboardEvent) {
      if (isImeKeyEvent(event)) return;
      if ((event.metaKey || event.ctrlKey) && event.key === "k") {
        event.preventDefault();
        dispatchNavigation({ type: "navigate", page: "hosts" });
        setMenuOpen(false);
        setWorkspaceMenuOpen(false);
        setTimeout(() => search.current?.focus(), 0);
      }
      if (
        (event.metaKey || event.ctrlKey) &&
        event.key === "n" &&
        !event.shiftKey &&
        ready &&
        !workspaceLocked
      ) {
        event.preventDefault();
        dispatchNavigation({ type: "navigate", page: "hosts" });
        openNewHost();
      }
      if (event.key === "Escape") {
        dragHandlers.current.cancel();
        setSessionMenu(null);
        closeTransferDialog();
        setMenuOpen(false);
        setWorkspaceMenuOpen(false);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [ready, workspaceLocked, group, transferDialog]);

  async function openHostEditor(host: Host) {
    const revision = dataDirectoryRevisionRef.current;
    try {
      if (desktop && (host.protocol ?? "ssh") === "ssh" && !credentialsLoaded.current)
        await loadCredentials();
    } catch (error) {
      notify(t("无法读取凭据：{error}", { error: String(error) }), true);
    }
    if (revision !== dataDirectoryRevisionRef.current) return;
    setEditingExisting(workspaceRef.current.hosts.some((item) => item.id === host.id));
    setLocalEditor(null);
    setSerialEditor(null);
    setGroupEditor(null);
    setWorkspaceEditor(null);
    setEditor(host);
  }

  function openNewHost() {
    void openHostEditor({ ...newHost(), group: group === null ? "" : group });
  }

  function duplicateHost(host: Host) {
    if (
      !ready ||
      workspaceLocked ||
      saveInFlight.current ||
      unlockInFlight.current
    )
      return;
    void openHostEditor({
      ...host,
      id: crypto.randomUUID(),
      name: t("{name} 副本", { name: host.name }),
    });
  }

  function openLocalEditor(profile: LocalTerminal) {
    setWorkspaceEditor(null);
    nav("hosts");
    setEditor(null);
    setSerialEditor(null);
    setGroupEditor(null);
    setEditingLocalExisting(true);
    setLocalEditorPage("hosts");
    setLocalEditorSessionKey(null);
    setLocalEditor(profile);
  }

  function openLocalTerminal() {
    return start({ kind: "local" }, t("本地终端"));
  }

  async function openDockLocalTerminals() {
    const current = broadcastContext.current;
    if (
      !desktop || !isMac || !mainPresented.current || !sessionWindowReady || !current.ready ||
      current.workspaceLocked || saveInFlight.current || unlockInFlight.current ||
      mainWindowClosing.current || dockRequestInFlight.current
    ) return;
    dockRequestInFlight.current = true;
    let processing = false;
    try {
      while (!mainWindowClosing.current) {
        const requestId = await invoke<string | null>("claim_dock_local_terminal_request");
        if (requestId === null) break;
        if (!processing) {
          const current = broadcastContext.current;
          if (
            saveInFlight.current || unlockInFlight.current ||
            !current.ready || current.workspaceLocked || mainWindowClosing.current
          ) break;
          processing = true;
          saveInFlight.current = true;
          setSaving(true);
        }
        const { preferences, systemDark, resolvedLanguage } = sessionWindowAppearance.current;
        const appearance = preferences.appearance ?? "system";
        const payload: SessionWindowPayload = {
          sourceContext: sessionWindowContext,
          session: {
            key: requestId,
            title: t("本地终端"),
            request: { kind: "local" },
            directoryRevision: dataDirectoryRevisionRef.current,
            history: [],
            historySupported: false,
            status: "starting",
          },
          appearance,
          theme: preferences.theme,
          colorScheme: resolveAppAppearance(appearance, systemDark).colorScheme,
          language: resolvedLanguage,
          appFont: preferences.appFont,
          terminalFont: preferences.terminalFont,
        };
        await invoke("open_local_terminal_window", { requestId, payload });
      }
    } catch (error) {
      notify(String(error), true);
    } finally {
      dockRequestInFlight.current = false;
      if (processing) {
        saveInFlight.current = false;
        setSaving(false);
      }
    }
  }

  function openSerialEditor(profile?: SerialConnection) {
    setWorkspaceEditor(null);
    if (
      !ready ||
      workspaceLocked ||
      saveInFlight.current ||
      unlockInFlight.current
    )
      return;
    setEditor(null);
    setLocalEditor(null);
    setGroupEditor(null);
    setEditingSerialExisting(
      profile !== undefined &&
        (workspace.serialConnections ?? []).some(
          (item) => item.id === profile.id,
        ),
    );
    setSerialEditor(
      profile === undefined
        ? { ...newSerialConnection(), group: group === null ? "" : group }
        : profile,
    );
    nav("hosts");
  }

  async function saveSerialProfile(
    profile: SerialConnection,
    connect: boolean,
  ) {
    const stored = workspace.serialConnections ?? [];
    const exists = stored.some((item) => item.id === profile.id);
    if (editingSerialExisting && !exists)
      throw new Error(t("这个串口连接已被删除，请重新创建。"));
    if (!editingSerialExisting && exists)
      throw new Error(t("串口配置已存在，请重新打开编辑。"));
    const current = stored.find((item) => item.id === profile.id);
    const saved =
      current === undefined
        ? { ...profile, createdAt: Date.now(), lastUsedAt: undefined }
        : {
            ...profile,
            createdAt: current.createdAt,
            lastUsedAt: current.lastUsedAt,
          };
    await saveWorkspace({
      ...workspace,
      serialConnections: editingSerialExisting
        ? stored.map((item) => (item.id === profile.id ? saved : item))
        : [...stored, saved],
    });
    setEditingSerialExisting(true);
    if (connect) start({ kind: "serial", profile }, profile.name);
    notify(t("串口连接已保存。"));
  }

  function saveLocalSession(session: Session) {
    setWorkspaceEditor(null);
    if (session.request.kind !== "local") return;
    const profile = session.request.profile;
    const draft =
      profile === undefined
        ? { ...newLocalTerminal(), group: group === null ? "" : group }
        : { ...profile, id: crypto.randomUUID() };
    commitLayout({ type: "focusSession", sessionKey: session.key });
    nav("sessions");
    setSessionMenu(null);
    setEditor(null);
    setGroupEditor(null);
    setSerialEditor(null);
    setEditingLocalExisting(false);
    setLocalEditorPage("sessions");
    setLocalEditorSessionKey(session.key);
    setLocalEditor({ ...draft, name: session.title, workingDirectory: "" });
  }

  const readLocalWorkingDirectory = useCallback(async () => {
    if (localEditorSessionKey === null)
      throw new Error(t("没有可读取的本地终端会话。"));
    const controller = controllers.current.get(localEditorSessionKey);
    if (controller === undefined) throw new Error(t("这个会话已关闭。"));
    return controller.workingDirectory();
  }, [localEditorSessionKey, t]);

  function openGroupEditor(name?: string) {
    setWorkspaceEditor(null);
    setEditor(null);
    setLocalEditor(null);
    setSerialEditor(null);
    setOriginalGroupName(name === undefined ? null : name);
    setGroupEditor(
      name === undefined
        ? { name: "", icon: "folder" }
        : ((workspace.groups ?? []).find((item) => item.name === name) ?? {
            name,
            icon: "folder",
          }),
    );
    nav("hosts");
  }

  async function saveGroup(draft: HostGroup) {
    if (groups.includes(draft.name) && draft.name !== originalGroupName)
      throw new Error(t("分组「{name}」已存在。", { name: draft.name }));
    if (originalGroupName !== null && !groups.includes(originalGroupName))
      throw new Error(t("这个分组已被删除，请重新创建。"));
    await saveWorkspace(putHostGroup(workspace, draft, originalGroupName));
    setGroup(draft.name);
  }

  async function saveLocalProfile(profile: LocalTerminal) {
    const stored = workspace.localTerminals ?? [];
    const exists = stored.some((item) => item.id === profile.id);
    if (editingLocalExisting && !exists)
      throw new Error(t("这个本地终端已被删除，请重新创建。"));
    if (!editingLocalExisting && exists)
      throw new Error(t("本地终端配置已存在，请重新打开编辑。"));
    const current = stored.find((item) => item.id === profile.id);
    const saved =
      current === undefined
        ? { ...profile, createdAt: Date.now(), lastUsedAt: undefined }
        : {
            ...profile,
            createdAt: current.createdAt,
            lastUsedAt: current.lastUsedAt,
          };
    await saveWorkspace({
      ...workspace,
      localTerminals: editingLocalExisting
        ? stored.map((item) => (item.id === profile.id ? saved : item))
        : [...stored, saved],
    });
    if (localEditorSessionKey !== null)
      setSessions((previous) =>
        previous.map((session) =>
          session.key === localEditorSessionKey &&
          session.request.kind === "local"
            ? { ...session, title: saved.name }
            : session,
        ),
      );
    setEditingLocalExisting(true);
    notify(t("本地终端已保存。"));
  }

  function editSavedWorkspace(profile: SavedWorkspace, editing = true) {
    setEditor(null);
    setLocalEditor(null);
    setSerialEditor(null);
    setGroupEditor(null);
    setWorkspaceEditor({
      profile,
      editing,
      page: "hosts",
      directoryRevision: dataDirectoryRevisionRef.current,
      hosts: [],
      localTerminals: [],
      serialConnections: [],
    });
    nav("hosts");
  }

  async function captureSplitWorkspace(key: string) {
    if (workspaceCaptureInFlight.current) return;
    workspaceCaptureInFlight.current = true;
    setSessionMenu(null);
    try {
      const source = findSessionGroup(layoutRef.current, key);
      if (source === undefined) throw new Error(t("这个会话已关闭。"));
      const revision = dataDirectoryRevisionRef.current;
      const epoch = workspaceCaptureRevision.current;
      const current = workspaceRef.current;
      const profileIds = new Map<string, string>();
      const hosts: Host[] = [];
      const localTerminals: LocalTerminal[] = [];
      const serialConnections: SerialConnection[] = [];
      const temporaryIds = new Map<string, string>();
      const sourceSessions = collectSessionKeys(source.root).map(
        (sessionKey) => {
          const session = sessions.find((item) => item.key === sessionKey);
          if (session === undefined) throw new Error(t("这个会话已关闭。"));
          if (session.directoryRevision !== revision)
            throw new Error(t("工作区包含其他数据目录的会话。"));
          if (
            session.request.kind === "scp" ||
            session.request.kind === "tunnel"
          )
            throw new Error(t("传输任务和端口转发不能保存为分屏工作区。"));
          return session;
        },
      );
      // Validate the entire group before querying any local process directory.
      createSavedWorkspaceRoot(
        source,
        sourceSessions,
        new Map(sourceSessions.map((session) => [session.key, session.key])),
        revision,
        t,
      );
      for (const session of sourceSessions) {
        const request = session.request;
        if (
          request.kind === "ssh" ||
          request.kind === "telnet" ||
          request.kind === "vnc" ||
          request.kind === "sftp"
        ) {
          const protocol = request.kind === "sftp" ? "ssh" : request.kind;
          const stored = current.hosts.find(
            (host) =>
              host.id === request.host.id &&
              (host.protocol ?? "ssh") === protocol,
          );
          if (stored !== undefined) profileIds.set(session.key, stored.id);
          else {
            const sourceKey = `${protocol}:${request.host.id}`;
            let id = temporaryIds.get(sourceKey);
            if (id === undefined) {
              id = crypto.randomUUID();
              temporaryIds.set(sourceKey, id);
              hosts.push({ ...request.host, id, name: session.title });
            }
            profileIds.set(session.key, id);
          }
        } else if (request.kind === "serial") {
          const stored = (current.serialConnections ?? []).find(
            (profile) => profile.id === request.profile.id,
          );
          if (stored !== undefined) profileIds.set(session.key, stored.id);
          else {
            let id = temporaryIds.get(request.profile.id);
            if (id === undefined) {
              id = crypto.randomUUID();
              temporaryIds.set(request.profile.id, id);
              serialConnections.push({
                ...request.profile,
                id,
                name: session.title,
              });
            }
            profileIds.set(session.key, id);
          }
        } else if (request.kind === "local") {
          const profile = request.profile;
          const stored =
            profile === undefined
              ? undefined
              : (current.localTerminals ?? []).find(
                  (item) => item.id === profile.id,
                );
          if (stored !== undefined) profileIds.set(session.key, stored.id);
          else {
            const controller = controllers.current.get(session.key);
            if (controller === undefined)
              throw new Error(t("这个会话已关闭。"));
            const workingDirectory = await controller.workingDirectory();
            if (controllers.current.get(session.key) !== controller)
              throw new Error(t("这个会话已关闭。"));
            const draft = profile === undefined ? newLocalTerminal() : profile;
            const id = crypto.randomUUID();
            localTerminals.push({
              ...draft,
              id,
              name: session.title,
              workingDirectory,
            });
            profileIds.set(session.key, id);
          }
        }
      }
      if (
        revision !== dataDirectoryRevisionRef.current ||
        epoch !== workspaceCaptureRevision.current ||
        !broadcastContext.current.ready ||
        broadcastContext.current.workspaceLocked ||
        saveInFlight.current ||
        unlockInFlight.current ||
        !layoutRef.current.groups.some(
          (item) => item.id === source.id && item.root === source.root,
        )
      )
        throw new Error(t("分屏或数据目录已变化，请重新保存工作区。"));
      const snapshot = createSavedWorkspaceRoot(
        source,
        sourceSessions,
        profileIds,
        revision,
        t,
      );
      setEditor(null);
      setLocalEditor(null);
      setSerialEditor(null);
      setGroupEditor(null);
      setWorkspaceEditor({
        profile: {
          id: crypto.randomUUID(),
          name: t("分屏工作区"),
          group: group === null ? "" : group,
          favorite: false,
          ...snapshot,
        },
        editing: false,
        page: "sessions",
        directoryRevision: revision,
        hosts,
        localTerminals,
        serialConnections,
      });
      commitLayout({ type: "focusGroup", groupId: source.id });
      dispatchNavigation({ type: "navigate", page: "sessions" });
    } catch (error) {
      notify(String(error), true);
    } finally {
      workspaceCaptureInFlight.current = false;
    }
  }

  async function saveSplitWorkspace(profile: SavedWorkspace) {
    if (
      workspaceEditor === null ||
      workspaceEditor.directoryRevision !== dataDirectoryRevisionRef.current
    )
      throw new Error(t("分屏或数据目录已变化，请重新保存工作区。"));
    const current = workspaceRef.current;
    const stored = current.savedWorkspaces ?? [];
    const existing = stored.find((item) => item.id === profile.id);
    if (workspaceEditor.editing && existing === undefined)
      throw new Error(t("这个工作区已被移除，请重新创建。"));
    if (!workspaceEditor.editing && existing !== undefined)
      throw new Error(t("工作区已存在，请重新打开编辑。"));
    const now = Date.now();
    const saved =
      existing === undefined
        ? { ...profile, createdAt: now, lastUsedAt: undefined }
        : { ...existing, name: profile.name, group: profile.group };
    const next: Workspace = {
      ...current,
      hosts: [
        ...current.hosts,
        ...workspaceEditor.hosts.map((item) => ({
          ...item,
          createdAt: now,
          lastUsedAt: undefined,
        })),
      ],
      ...(workspaceEditor.localTerminals.length === 0
        ? {}
        : {
            localTerminals: [
              ...(current.localTerminals ?? []),
              ...workspaceEditor.localTerminals.map((item) => ({
                ...item,
                createdAt: now,
                lastUsedAt: undefined,
              })),
            ],
          }),
      ...(workspaceEditor.serialConnections.length === 0
        ? {}
        : {
            serialConnections: [
              ...(current.serialConnections ?? []),
              ...workspaceEditor.serialConnections.map((item) => ({
                ...item,
                createdAt: now,
                lastUsedAt: undefined,
              })),
            ],
          }),
      savedWorkspaces:
        existing === undefined
          ? [...stored, saved]
          : stored.map((item) => (item.id === saved.id ? saved : item)),
    };
    // New workspaces must resolve every reference; existing broken references stay editable.
    if (existing === undefined)
      restoreSavedWorkspace(saved, next, dataDirectoryRevisionRef.current, t);
    await saveWorkspace(next);
    notify(t("工作区已保存。"));
  }

  function openSavedWorkspace(profile: SavedWorkspace) {
    try {
      if (
        !desktop ||
        !ready ||
        workspaceLocked ||
        saveInFlight.current ||
        unlockInFlight.current
      )
        throw new Error(t("请在已解锁的 Termfaro 桌面应用中打开工作区。"));
      const revision = dataDirectoryRevisionRef.current;
      const current = workspaceRef.current;
      const stored = (current.savedWorkspaces ?? []).find(
        (item) => item.id === profile.id,
      );
      if (stored === undefined)
        throw new Error(t("这个工作区已被移除，请重新创建。"));
      const restored = restoreSavedWorkspace(
        stored,
        current,
        revision,
        t,
        restoreDirectories.current.get(revision),
      );
      commitLayout({ type: "addGroup", group: restored.group });
      setSessions((previous) => [...previous, ...restored.sessions]);
      dispatchNavigation({ type: "navigate", page: "sessions" });
      const lastUsedAt = Date.now();
      usageQueue.current = usageQueue.current
        .then(async () => {
          if (revision !== dataDirectoryRevisionRef.current) return;
          const latest = workspaceRef.current;
          if (
            !(latest.savedWorkspaces ?? []).some(
              (item) => item.id === stored.id,
            )
          )
            return;
          await saveWorkspace({
            ...latest,
            savedWorkspaces: latest.savedWorkspaces!.map((item) =>
              item.id === stored.id ? { ...item, lastUsedAt } : item,
            ),
          });
        })
        .catch((error) =>
          notify(
            t("无法保存最后使用时间：{error}", { error: String(error) }),
            true,
          ),
        );
    } catch (error) {
      notify(String(error), true);
    }
  }

  async function saveWorkspace(next: Workspace) {
    if (!desktop)
      throw new Error(
        t("当前为浏览器界面预览，请在 Termfaro 桌面应用中保存数据。"),
      );
    if (!ready || !workspaceChecked || workspaceLocked)
      throw new Error(t("请先解锁本地工作区，再保存或导入配置。"));
    if (saveInFlight.current)
      throw new Error(t("正在保存上一项修改，请稍后再试。"));
    saveInFlight.current = true;
    setSaving(true);
    const directoryRevision = dataDirectoryRevisionRef.current;
    try {
      await invoke("save_workspace", { workspace: next });
      workspaceRef.current = next;
      setWorkspace(next);
      setSessions((previous) =>
        updateHostThemes(
          previous,
          next.hosts,
          directoryRevision,
          next.localTerminals,
          next.serialConnections,
        ),
      );
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function saveCredential(
    credential: Credential,
    password?: string,
    privateKey?: string,
  ) {
    if (!desktop)
      throw new Error(
        t("当前为浏览器界面预览，请在 Termfaro 桌面应用中保存数据。"),
      );
    if (saveInFlight.current)
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    saveInFlight.current = true;
    setSaving(true);
    try {
      const records = await invoke<Credential[]>("save_credential", {
        credential,
        password,
        privateKey,
      });
      credentialsRef.current = records;
      setCredentials(records);
      credentialsLoaded.current = true;
      setCredentialError("");
      notify(t("凭据已保存"));
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function changeDataDirectory(input: StorageSettingsInput) {
    if (saveInFlight.current || credentialRequest.current !== null)
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    saveInFlight.current = true;
    setSaving(true);
    try {
      await sessionRestoreWriter.flush().catch(notifyRestoreError);
      const result = await invoke<DataDirectoryInfo>("configure_storage", {
        ...input,
      });
      const revision = dataDirectoryRevisionRef.current;
      const previousDirectory = restoreDirectories.current.get(revision);
      if (
        previousDirectory !== undefined &&
        previousDirectory !== result.directory
      ) {
        setRestoreScope(null);
        for (const [savedRevision, directory] of restoreDirectories.current) {
          if (directory === previousDirectory)
            restoreDirectories.current.set(savedRevision, result.directory);
        }
        setSessions((previous) =>
          previous.map((session) =>
            session.status === "idle" &&
            session.expectedDirectory === previousDirectory
              ? { ...session, expectedDirectory: result.directory }
              : session,
          ),
        );
        try {
          const { directory, snapshot } =
            await invoke<StoredSessionRestore>("load_session_restore");
          sessionRestoreWriter.reset(directory, snapshot);
          setRestoreScope({ revision, directory });
        } catch (error) {
          restoreDirectories.current.delete(revision);
          notifyRestoreError(error);
        }
      }
      setStorageProtection(result.protection);
      setLegacyDirectory(result.legacyDirectory);
      setWorkspaceLocked(false);
      setStartupError("");
      notify(t("存储与安全设置已更新"));
      if (preferencesDraft.current !== null)
        await persistPreferences(preferences);
      return result;
    } catch (error) {
      await checkWorkspace();
      throw error;
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function changeCredentialStorage(
    storage: CredentialStorageInfo["storage"],
  ) {
    if (
      saveInFlight.current ||
      unlockInFlight.current ||
      credentialRequest.current !== null
    )
      throw new Error(t("正在处理本地数据，请稍后再切换目录。"));
    saveInFlight.current = true;
    setSaving(true);
    try {
      const result = await invoke<CredentialStorageInfo>(
        "set_credentials_storage",
        { storage },
      );
      setCredentialStorage(result.storage);
      if (result.storage === "file" || !credentialsLoaded.current)
        await loadCredentials();
      if (result.warning) notify(result.warning, true);
    } catch (error) {
      const actual = await invoke<CredentialStorageInfo>(
        "get_credentials_storage",
      );
      setCredentialStorage(actual.storage);
      throw error;
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function recoverLegacy() {
    if (
      saveInFlight.current ||
      unlockInFlight.current ||
      credentialRequest.current !== null
    )
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    saveInFlight.current = true;
    setSaving(true);
    try {
      const result = await invoke<DataDirectoryInfo>("recover_legacy_storage");
      setLegacyDirectory(result.legacyDirectory);
      setStorageProtection(result.protection);
      try {
        await loadAppData();
        if (!credentialsLoaded.current) await loadCredentials();
      } catch (error) {
        throw new Error(
          t("旧数据已导入，但刷新界面失败：{error}", { error: String(error) }),
        );
      }
      notify(t("旧连接与凭据已导入，原文件仍保留。"));
      if (result.warning) notify(result.warning, true);
    } catch (error) {
      if (credentialStorage === "keychain") {
        credentialsLoaded.current = false;
        setCredentialError(t("导入未完成，请重新读取凭据确认当前内容。"));
      }
      throw error;
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function openDataDirectory(directory: string) {
    if (
      saveInFlight.current ||
      unlockInFlight.current ||
      credentialRequest.current !== null
    )
      throw new Error(t("正在处理本地数据，请稍后再切换目录。"));
    saveInFlight.current = true;
    setSaving(true);
    setFileTransferHostId(null);
    setDeviceTransferHostIds(null);
    try {
      await sessionRestoreWriter.flush().catch(notifyRestoreError);
      const selected = await invoke<DataDirectoryInfo>("open_data_directory", {
        directory,
      });
      const idleKeys = broadcastContext.current.sessions
        .filter(({ status }) => status === "idle")
        .map(({ key }) => key);
      if (idleKeys.length !== 0) closeSessions(idleKeys, false);
      setRestoreScope(null);
      workspaceRef.current = emptyWorkspace;
      setWorkspace(emptyWorkspace);
      credentialsRef.current = [];
      setCredentials([]);
      credentialsLoaded.current = false;
      setCredentialError("");
      setEditor(null);
      setGroupEditor(null);
      setLocalEditor(null);
      setSerialEditor(null);
      setWorkspaceEditor(null);
      setHostDeletion(null);
      setHostDeletionError("");
      setSshImportOpen(false);
      setSshImportError("");
      setHealthPreselection(undefined);
      setSnippetEditor(null);
      setSnippetRunTarget(null);
      setPendingImport(null);
      cloudSyncEnabledRef.current = false;
      closeTransferDialog();
      setPasswordUnlockOpen(false);
      setQuery("");
      setGroup(null);
      setHostListFilter("all");
      setMenuOpen(false);
      setConnectDialogOpen(false);
      setConnectInput("");
      setStorageProtection(selected.protection);
      setLegacyDirectory(selected.legacyDirectory);
      setWorkspaceLocked(true);
      setWorkspaceChecked(false);
      setStartupError("");
      setThemeError("");
      preferencesDraft.current = null;
      preferencesRef.current = {
        ...preferencesRef.current,
        mouseHighlight: defaultMouseHighlight,
      };
      setPreferences(preferencesRef.current);
      dataDirectoryRevisionRef.current += 1;
      try {
        if (isMac)
          await invoke("apply_mouse_highlight", { settings: defaultMouseHighlight });
        const result = await invoke<DataDirectoryInfo>("bootstrap_app_storage");
        setStorageProtection(result.protection);
        setLegacyDirectory(result.legacyDirectory);
        if (result.protection === "local") {
          await loadAppData();
          setWorkspaceLocked(false);
        }
        setWorkspaceChecked(true);
        notify(t("数据目录已切换。"));
        return result;
      } catch (error) {
        setStartupError(String(error));
        throw error;
      } finally {
        setDataDirectoryRevision(dataDirectoryRevisionRef.current);
      }
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function persistPreferences(next: UiPreferences) {
    try {
      await invoke("save_preferences", { preferences: next });
      preferencesDraft.current = null;
      setThemeError("");
    } catch (error) {
      const message = t("外观设置已生效，但未能保存：{error}", {
        error: String(error),
      });
      setThemeError(message);
      notify(message, true);
    }
  }

  async function restoreFonts(next: UiPreferences) {
    const errors: string[] = [];
    for (const font of [next.appFont, next.terminalFont]) {
      try {
        await loadFont(font);
      } catch (error) {
        errors.push(String(error));
      }
    }
    const message =
      errors.length > 0
        ? t("无法加载导入字体：{error}", { error: errors.join("; ") })
        : "";
    setFontRestoreError(message);
    if (message !== "") notify(message, true);
  }

  async function retryFonts() {
    if (saveInFlight.current || unlockInFlight.current) return;
    saveInFlight.current = true;
    setSaving(true);
    try {
      await restoreFonts(preferences);
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function changePreferences(
    patch: Partial<UiPreferences>,
    font?: FontSelection,
  ) {
    if (saveInFlight.current || unlockInFlight.current) return;
    const next = { ...preferences, ...patch };
    saveInFlight.current = true;
    setSaving(true);
    try {
      const nextLanguage = resolveLanguage(
        next.language === undefined ? "system" : next.language,
        navigator.languages,
      );
      await loadLanguage(nextLanguage);
      await loadFont(font);
      await restoreFonts(next);
      languageRevision.current += 1;
      setResolvedLanguage(nextLanguage);
      preferencesRef.current = next;
      setPreferences(next);
      preferencesDraft.current = {
        ...(preferencesDraft.current === null ? {} : preferencesDraft.current),
        ...patch,
      };
      setThemeError("");
      if (desktop && !workspaceLocked && storageProtection !== "unconfigured")
        await persistPreferences(next);
    } catch (error) {
      releaseUnusedFonts(preferences);
      throw error;
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function saveCustomTheme(theme: CustomTheme) {
    if (saveInFlight.current || unlockInFlight.current)
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    if (!desktop || workspaceLocked)
      throw new Error(t("解锁应用后可保存自定义主题。"));
    if (customThemes.length >= 100)
      throw new Error(t("主题库最多保存 100 个自定义主题。"));
    const next: UiPreferences = {
      ...preferences,
      theme,
      customThemes: [...customThemes, theme],
    };
    saveInFlight.current = true;
    setSaving(true);
    try {
      await invoke("save_preferences", { preferences: next });
      preferencesDraft.current = null;
      preferencesRef.current = next;
      setPreferences(next);
      setThemeError("");
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  async function saveMouseHighlight(mouseHighlight: MouseHighlightSettings) {
    if (mouseHighlightDirectoryRevision !== dataDirectoryRevisionRef.current)
      throw new Error(t("数据目录已切换，请重新调整鼠标高亮。"));
    if (!desktop || !ready || !workspaceChecked || workspaceLocked)
      throw new Error(t("请先解锁本地工作区，再保存或导入配置。"));
    if (!isMac) throw new Error(t("仅支持 macOS 全桌面鼠标高亮。"));
    if (saveInFlight.current || unlockInFlight.current)
      throw new Error(t("正在保存本地数据，请稍后再试。"));
    const previous = preferencesRef.current;
    const next = { ...previous, mouseHighlight };
    saveInFlight.current = true;
    setMouseHighlightSaving(true);
    setSaving(true);
    try {
      await invoke("apply_mouse_highlight", {
        settings: mouseHighlight,
      });
      try {
        await invoke("save_preferences", { preferences: next });
      } catch (error) {
        try {
          await invoke("apply_mouse_highlight", {
            settings: previous.mouseHighlight ?? defaultMouseHighlight,
          });
        } catch (rollbackError) {
          throw new Error(
            `${String(error)}\n${t("鼠标高亮恢复失败：")}${String(rollbackError)}`,
          );
        }
        throw error;
      }
      preferencesDraft.current = null;
      preferencesRef.current = next;
      setPreferences(next);
      setThemeError("");
    } finally {
      saveInFlight.current = false;
      setMouseHighlightSaving(false);
      setSaving(false);
    }
  }

  function commitLayout(action: SessionLayoutAction) {
    const next = sessionLayoutReducer(layoutRef.current, action);
    if (next.activeGroupId !== layoutRef.current.activeGroupId)
      broadcastEpoch.current++;
    else if (
      action.type !== "setRatio" &&
      action.type !== "focusSession" &&
      action.type !== "focusGroup"
    ) {
      const before = layoutRef.current.groups.find(
        (group) => group.id === next.activeGroupId,
      );
      const after = next.groups.find(
        (group) => group.id === next.activeGroupId,
      );
      if (before !== undefined && after !== undefined) {
        const originalKeys = new Set(collectSessionKeys(before.root));
        const nextKeys = collectSessionKeys(after.root);
        if (
          originalKeys.size !== nextKeys.length ||
          nextKeys.some((key) => !originalKeys.has(key))
        )
          broadcastEpoch.current++;
      }
    }
    layoutRef.current = next;
    setSessionLayout(next);
    return next;
  }

  function recordConnectionUse(
    request: SessionRequest,
    directoryRevision: number,
  ) {
    const profile =
      request.kind === "local"
        ? request.profile
        : request.kind === "serial"
          ? request.profile
          : request.host;
    const collection =
      request.kind === "local"
        ? "localTerminals"
        : request.kind === "serial"
          ? "serialConnections"
          : "hosts";
    const currentWorkspace = workspaceRef.current;
    const stored = currentWorkspace[collection];
    if (
      profile !== undefined &&
      stored !== undefined &&
      stored.some((item) => item.id === profile.id) &&
      directoryRevision === dataDirectoryRevisionRef.current &&
      !workspaceLocked
    ) {
      const lastUsedAt = Date.now();
      usageQueue.current = usageQueue.current
        .then(async () => {
          if (directoryRevision !== dataDirectoryRevisionRef.current) return;
          const current = workspaceRef.current;
          const connections = current[collection];
          if (
            connections === undefined ||
            !connections.some((item) => item.id === profile.id)
          )
            return;
          await saveWorkspace({
            ...current,
            [collection]: connections.map((item) =>
              item.id === profile.id ? { ...item, lastUsedAt } : item,
            ),
          });
        })
        .catch((error) =>
          notify(
            t("无法保存最后使用时间：{error}", { error: String(error) }),
            true,
          ),
        );
    }
  }

  function recordHostSystem(
    host: Host,
    directoryRevision: number,
    icon: HostIconId,
  ) {
    if (!isDirectSsh(host)) return;
    usageQueue.current = usageQueue.current
      .then(async () => {
        if (directoryRevision !== dataDirectoryRevisionRef.current) return;
        const current = workspaceRef.current;
        const saved = current.hosts.find((item) => item.id === host.id);
        if (
          saved === undefined ||
          saved.icon !== undefined ||
          saved.detectedIcon !== undefined ||
          !sameHostConnection(saved, host)
        )
          return;
        const updated = { ...saved, detectedIcon: icon };
        await saveWorkspace({
          ...current,
          hosts: current.hosts.map((item) =>
            item.id === host.id ? updated : item,
          ),
        });
        setEditor((previous) =>
          previous !== null &&
          previous.id === host.id &&
          sameHostConnection(previous, saved)
            ? { ...previous, detectedIcon: icon }
            : previous,
        );
      })
      .catch((error) =>
        notify(t("保存主机图标失败：{error}", { error: String(error) }), true),
      );
  }

  function start(
    request: SessionRequest,
    title: string,
    split?: { targetKey: string; edge: DropEdge },
    directoryRevision = dataDirectoryRevisionRef.current,
    options?: Pick<Session, "key" | "managedAuth" | "expectedDirectory">,
  ) {
    if (!desktop) {
      notify(
        t("SSH、SCP 与本地终端需要 Termfaro 桌面应用。当前仅为界面预览。"),
        true,
      );
      return false;
    }
    const directSocket = request.kind === "telnet" || request.kind === "vnc";
    if (directSocket && directoryRevision !== dataDirectoryRevisionRef.current) {
      notify(t("数据目录已切换，请从当前主机列表重新连接。"), true);
      return false;
    }
    const key = options === undefined ? crypto.randomUUID() : options.key;
    commitLayout(
      split === undefined
        ? { type: "addSession", sessionKey: key, groupId: key }
        : {
            type: "splitSession",
            targetKey: split.targetKey,
            newKey: key,
            edge: split.edge,
            splitId: crypto.randomUUID(),
          },
    );
    setSessions((previous) => [
      ...previous,
      {
        key,
        title,
        request,
        status: "starting",
        directoryRevision,
        history: [],
        historySupported: false,
        ...(options === undefined
          ? directSocket
            ? { expectedDirectory: restoreDirectories.current.get(directoryRevision) }
            : {}
          : {
              managedAuth: options.managedAuth,
              expectedDirectory: options.expectedDirectory,
            }),
      },
    ]);
    dispatchNavigation({ type: "navigate", page: "sessions" });
    setSessionMenu(null);
    return true;
  }

  function startHost(host: Host) {
    return start({ kind: host.protocol ?? "ssh", host }, host.name);
  }

  function closeSessions(keys: string[], focus = true) {
    const next = commitLayout({ type: "closeSessions", keys });
    const removed = new Set(keys);
    for (const [transferId, key] of sessionReturns.current) {
      if (key === null || !removed.has(key)) continue;
      sessionReturns.current.delete(transferId);
      void invoke("cancel_session_transfer", { transferId }).catch((error) =>
        notify(t("移动会话失败：") + String(error), true),
      );
    }
    setSessionAttachments((current) => {
      if (!keys.some((key) => current.has(key))) return current;
      const remaining = new Map(current);
      for (const key of keys) remaining.delete(key);
      return remaining;
    });
    for (const key of keys) {
      controllers.current.delete(key);
      vncControllers.current.delete(key);
    }
    setSessions((previous) =>
      previous.filter((session) => !removed.has(session.key)),
    );
    setTerminalSearchHistory((current) => {
      if (!keys.some((key) => current.has(key))) return current;
      const remaining = new Map(current);
      for (const key of keys) remaining.delete(key);
      return remaining;
    });
    if (page === "sessions" && next.groups.length === 0)
      dispatchNavigation({ type: "navigate", page: "home" });
    setSessionMenu(null);
    if (focus) focusActiveTerminal();
  }

  function clearTerminalSearch() {
    for (const key of terminalSearchKeys)
      controllers.current.get(key)?.clearSearch();
  }

  function searchTerminalGroup(
    query: string,
    previous: boolean,
    remember = false,
  ) {
    if (activeSession === null || workspaceLocked || !focusedSession || focusedSession.locked)
      return false;
    const members = new Set(terminalSearchKeys);
    let matched = false;
    for (const session of sessions) {
      if (
        !members.has(session.key) ||
        session.locked ||
        session.status === "idle" ||
        session.request.kind === "vnc"
      )
        continue;
      if (controllers.current.get(session.key)?.search(query, previous)) matched = true;
    }
    if (remember && query.trim() !== "") {
      setTerminalSearchHistory((current) => {
        const terms = current.get(activeSession) ?? [];
        if (terms[0] === query) return current;
        const recent = [query, ...terms.filter((term) => term !== query)];
        return new Map(current).set(activeSession, recent.slice(0, 30));
      });
    }
    return matched;
  }

  function deleteTerminalSearchHistory(key: string, terms: readonly string[]) {
    setTerminalSearchHistory((current) => {
      const history = current.get(key);
      if (history === undefined) return current;
      const removed = new Set(terms);
      const remaining = history.filter((term) => !removed.has(term));
      if (remaining.length === history.length) return current;
      const next = new Map(current);
      if (remaining.length === 0) next.delete(key);
      else next.set(key, remaining);
      return next;
    });
  }

  function focusActiveTerminal() {
    if (page !== "sessions") return;
    const key = getActiveSessionKey(layoutRef.current);
    if (key !== null)
      requestAnimationFrame(() => {
        if (
          broadcastContext.current.page === "sessions" &&
          getActiveSessionKey(layoutRef.current) === key
        )
          controllers.current.get(key)?.focus();
      });
  }

  function selectGroup(groupId: string) {
    if (suppressTabClick.current) return;
    const next = commitLayout({ type: "focusGroup", groupId });
    dispatchNavigation({ type: "navigate", page: "sessions" });
    const key = getActiveSessionKey(next)!;
    activateRestoredSession(key);
    requestAnimationFrame(() => controllers.current.get(key)?.focus());
  }

  function activateRestoredSession(key: string) {
    const current = broadcastContext.current;
    const session = current.sessions.find((item) => item.key === key);
    if (session?.status !== "idle") return;
    if (
      !current.ready ||
      current.workspaceLocked ||
      saveInFlight.current ||
      unlockInFlight.current ||
      session.directoryRevision !== dataDirectoryRevisionRef.current
    ) {
      notify(t("当前无法重新连接，请先完成本地数据操作。"), true);
      return;
    }
    setSessions((previous) =>
      previous.map((item) =>
        item.key === key && item.status === "idle"
          ? { ...item, status: "starting" }
          : item,
      ),
    );
  }

  function duplicateSession(key: string, edge?: DropEdge) {
    const session = sessions.find((item) => item.key === key);
    if (session === undefined) {
      notify(t("这个会话已关闭。"), true);
      return;
    }
    if (session.status === "idle") return;
    if (!["ssh", "telnet", "vnc", "local", "sftp"].includes(session.request.kind)) {
      notify(t("传输任务和端口转发不能直接复制。"), true);
      return;
    }
    start(
      session.request,
      session.title,
      edge === undefined ? undefined : { targetKey: key, edge },
      session.directoryRevision,
    );
  }

  function canOpenSessionWindow(session: Session, allowInactive = false): boolean {
    return (
      desktop &&
      sessionWindowReady &&
      (allowInactive || (page === "sessions" && activeSession === session.key)) &&
      !session.locked &&
      session.status === "running" &&
      ["ssh", "local", "serial", "telnet", "vnc"].includes(session.request.kind) &&
      session.directoryRevision === dataDirectoryRevisionRef.current &&
      ready &&
      !workspaceLocked &&
      !saveInFlight.current &&
      !unlockInFlight.current &&
      !broadcastInFlight.current &&
      !snippetRunInFlight.current &&
      movingSessionRef.current === null &&
      (session.request.kind === "vnc" ? vncControllers : controllers).current.has(session.key)
    );
  }

  async function lockSession(key: string) {
    setSessionMenu(null);
    try {
      const methods = await invoke<SessionUnlockMethods>(
        "session_unlock_methods",
      );
      const current = broadcastContext.current;
      if (
        current.workspaceLocked ||
        movingSessionRef.current === key ||
        !current.sessions.some(
          (session) => session.key === key && !session.locked,
        )
      )
        return;
      if (!methods.pin && !methods.biometrics) {
        setAppearanceSettingsOpen(false);
        nav("settings");
        notify(t("请先在设置中选择可用的会话解锁方式。"));
        return;
      }
      broadcastEpoch.current++;
      controllers.current.get(key)?.clearSearch();
      setSessions((previous) =>
        previous.map((session) =>
          session.key === key ? { ...session, locked: methods } : session,
        ),
      );
    } catch (error) {
      notify(String(error), true);
    }
  }

  function unlockSession(key: string) {
    setSessions((previous) =>
      previous.map((session) =>
        session.key === key ? { ...session, locked: undefined } : session,
      ),
    );
    focusActiveTerminal();
  }

  function finishSessionWindowTransfer(transferId: string) {
    const pending = sessionTransfers.current.get(transferId);
    if (pending === undefined) return;
    sessionTransfers.current.delete(transferId);
    pending.controller.markTransferred();
    movingSessionRef.current = null;
    setMovingSession(null);
    if ((pending.vnc ? vncControllers : controllers).current.get(pending.key) === pending.controller)
      closeSessions([pending.key], false);
  }

  async function cancelSessionWindowTransfer(
    transferId: string,
    error?: string,
  ) {
    const pending = sessionTransfers.current.get(transferId);
    if (pending === undefined) return;
    sessionTransfers.current.delete(transferId);
    movingSessionRef.current = null;
    setMovingSession(null);
    let diagnostic = error;
    try {
      await pending.controller.cancelTransfer();
    } catch (cancelError) {
      diagnostic =
        diagnostic === undefined
          ? String(cancelError)
          : `${diagnostic}\n${String(cancelError)}`;
    }
    if (diagnostic !== undefined)
      notify(t("移动会话失败：") + diagnostic, true);
  }

  async function openSessionWindow(key: string, allowInactive = false) {
    const session = broadcastContext.current.sessions.find(
      (item) => item.key === key,
    );
    if (session === undefined || !canOpenSessionWindow(session, allowInactive)) {
      notify(t("此会话当前无法移至独立窗口。"), true);
      return;
    }
    const vnc = session.request.kind === "vnc";
    const sourceControllers = vnc ? vncControllers : controllers;
    const controller = sourceControllers.current.get(key)!;
    movingSessionRef.current = key;
    setMovingSession(key);
    setSessionMenu(null);
    broadcastEpoch.current++;
    let transferId: string | undefined;
    try {
      const prepared = await controller.prepareTransfer();
      transferId = prepared.transferId;
      sessionTransfers.current.set(transferId, { key, controller, vnc });
      const current = broadcastContext.current;
      const currentSession = current.sessions.find((item) => item.key === key);
      if (
        !current.ready ||
        current.workspaceLocked ||
        session.directoryRevision !== dataDirectoryRevisionRef.current ||
        sourceControllers.current.get(key) !== controller ||
        currentSession === undefined ||
        currentSession.request !== session.request
      )
        throw new Error(t("会话状态已变化，已取消移动。"));
      const { preferences, systemDark, resolvedLanguage } =
        sessionWindowAppearance.current;
      const appearance = preferences.appearance ?? "system";
      const payload: SessionWindowPayload = {
        sourceContext: sessionWindowContext,
        sourceDirectory: restoreDirectories.current.get(
          session.directoryRevision,
        ),
        session: currentSession,
        theme: sessionTheme(currentSession, preferences.theme),
        appearance,
        colorScheme: resolveAppAppearance(appearance, systemDark).colorScheme,
        language: resolvedLanguage,
        appFont: preferences.appFont,
        terminalFont: preferences.terminalFont,
        terminal: prepared.snapshot,
      };
      await invoke("open_session_window", { transferId, payload });
    } catch (error) {
      if (transferId !== undefined) {
        await cancelSessionWindowTransfer(transferId, String(error));
      } else {
        movingSessionRef.current = null;
        setMovingSession(null);
        notify(t("移动会话失败：") + String(error), true);
      }
    }
  }

  function discardSessionReturn(transferId: string, error?: string) {
    const key = sessionReturns.current.get(transferId);
    if (key === undefined) return;
    sessionReturns.current.delete(transferId);
    if (key !== null) closeSessions([key], false);
    if (error !== undefined) notify(t("移动会话失败：") + error, true);
  }

  async function abortSessionReturn(transferId: string, error: string) {
    discardSessionReturn(transferId, error);
    try {
      await invoke("cancel_session_transfer", { transferId, error });
    } catch (cleanup) {
      notify(t("移动会话失败：") + String(cleanup), true);
    }
  }

  function canReceiveSessionReturn() {
    const current = broadcastContext.current;
    return (
      current.ready &&
      !current.workspaceLocked &&
      !mainWindowClosing.current &&
      !saveInFlight.current &&
      !unlockInFlight.current &&
      movingSessionRef.current === null
    );
  }

  async function receiveSessionReturn(transferId: string) {
    if (sessionReturns.current.has(transferId)) return;
    sessionReturns.current.set(transferId, null);
    const onEvent = new Channel<TerminalEvent>();
    const onVncEvent = new Channel<ArrayBuffer>();
    const beforeAttach = () => {
      void abortSessionReturn(transferId, t("会话状态已变化，已取消移动。"));
    };
    onEvent.onmessage = beforeAttach;
    onVncEvent.onmessage = beforeAttach;
    try {
      if (!canReceiveSessionReturn())
        throw new Error(t("会话状态已变化，已取消移动。"));
      const claim = await invoke<SessionWindowClaim>("claim_session_window", {
        transferId,
        onEvent,
        onVncEvent,
      });
      if (!sessionReturns.current.has(transferId)) return;
      const { session, sourceContext, sourceDirectory, terminal } =
        claim.payload;
      const revision = dataDirectoryRevisionRef.current;
      const directory = restoreDirectories.current.get(revision);
      const sameDirectory =
        sourceContext === sessionWindowContext
          ? session.directoryRevision === revision
          : sourceDirectory !== undefined && sourceDirectory === directory;
      if (
        !canReceiveSessionReturn() ||
        claim.accessBlocked ||
        !sameDirectory ||
        findSessionGroup(layoutRef.current, session.key) !== undefined
      )
        throw new Error(t("会话状态已变化，已取消移动。"));
      let attachment: SessionAttachment;
      if (session.request.kind === "vnc" && claim.frameSize !== undefined) {
        attachment = { id: claim.id, transferId, frameSize: claim.frameSize, onEvent: onVncEvent };
      } else if (session.request.kind !== "vnc" && terminal !== undefined) {
        attachment = { id: claim.id, serial: claim.serial, transferId, snapshot: terminal, onEvent };
      } else {
        throw new Error(t("会话状态已变化，已取消移动。"));
      }
      commitLayout({
        type: "addSession",
        sessionKey: session.key,
        groupId: crypto.randomUUID(),
        activate: false,
      });
      sessionReturns.current.set(transferId, session.key);
      setSessionAttachments((current) =>
        new Map(current).set(session.key, attachment),
      );
      setSessions((previous) => [
        ...previous,
        {
          ...session,
          directoryRevision: revision,
          expectedDirectory: directory,
          status: "starting",
        },
      ]);
    } catch (error) {
      if (sessionReturns.current.has(transferId))
        await abortSessionReturn(transferId, String(error));
    }
  }

  function finishSessionReturn(transferId: string) {
    const key = sessionReturns.current.get(transferId);
    if (key == null) return;
    sessionReturns.current.delete(transferId);
    setSessionAttachments((current) => {
      const remaining = new Map(current);
      remaining.delete(key);
      return remaining;
    });
    commitLayout({ type: "focusSession", sessionKey: key });
    nav("sessions");
  }

  const sessionWindowHandlers = useRef({
    finish: finishSessionWindowTransfer,
    cancel: cancelSessionWindowTransfer,
    receiveReturn: receiveSessionReturn,
    discardReturn: discardSessionReturn,
  });
  sessionWindowHandlers.current = {
    finish: finishSessionWindowTransfer,
    cancel: cancelSessionWindowTransfer,
    receiveReturn: receiveSessionReturn,
    discardReturn: discardSessionReturn,
  };
  useEffect(() => {
    if (!desktop) return;
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    void (async () => {
      const results = await Promise.allSettled([
        listen<{ transferId: string }>("session-window-transferred", (event) =>
          sessionWindowHandlers.current.finish(event.payload.transferId),
        ),
        listen<{ transferId: string; error?: string }>(
          "session-window-transfer-cancelled",
          (event) => {
            sessionWindowHandlers.current.discardReturn(
              event.payload.transferId,
              event.payload.error,
            );
            void sessionWindowHandlers.current.cancel(
              event.payload.transferId,
              event.payload.error,
            );
          },
        ),
        listen<{ transferId: string }>(
          "session-window-return-ready",
          (event) =>
            void sessionWindowHandlers.current.receiveReturn(
              event.payload.transferId,
            ),
        ),
        listen("open-settings", () => setNativeSettingsRequested(true)),
        listen<{ message: string }>("session-window-error", (event) =>
          notify(t("移动会话失败：") + event.payload.message, true),
        ),
      ]);
      const failures: string[] = [];
      for (const result of results) {
        if (result.status === "fulfilled") unlisteners.push(result.value);
        else failures.push(String(result.reason));
      }
      if (disposed || failures.length > 0) {
        for (const stop of unlisteners.splice(0)) stop();
        if (!disposed) notify(t("移动会话失败：") + failures.join("\n"), true);
      } else {
        await invoke("main_window_ready");
        if (disposed) return;
        setSessionWindowReady(true);
      }
    })().catch((error) =>
      notify(t("移动会话失败：") + String(error), true),
    );
    return () => {
      disposed = true;
      for (const stop of unlisteners) stop();
    };
  }, [notify, t]);

  useEffect(() => {
    if (!desktop) return;
    void invoke("update_session_window_access", {
      blocked: !ready || workspaceLocked,
    }).then(() => {
      if (isMac && ready && !workspaceLocked) wakeDockRequests();
    }).catch((error) =>
      notify(t("独立窗口安全状态同步失败：") + String(error), true),
    );
  }, [ready, workspaceLocked, notify, t]);

  useEffect(() => {
    if (!desktop || !isMac) return;
    let active = true;
    let stop: (() => void) | undefined;
    void listen("dock-new-local-terminal-requested", () => {
      if (active) wakeDockRequests();
    }).then((unlisten) => {
      if (active) {
        stop = unlisten;
        wakeDockRequests();
      } else unlisten();
    }).catch((error) => {
      if (active) notify(String(error), true);
    });
    return () => {
      active = false;
      stop?.();
    };
  }, [notify]);

  useEffect(() => {
    if (!desktop || !isMac) return;
    void invoke("set_dock_local_terminal_title", { title: t("新建本地终端") })
      .catch((error) => notify(String(error), true));
  }, [resolvedLanguage, notify, t]);

  useEffect(() => {
    if (saving || unlocking || !ready || workspaceLocked) return;
    void openDockLocalTerminals();
  }, [dockRequestSignal, sessionWindowReady, ready, workspaceLocked, saving, unlocking]);

  function canReconnectSession(key: string): boolean {
    const session = sessions.find((item) => item.key === key);
    return (
      ready &&
      !workspaceLocked &&
      !saveInFlight.current &&
      !unlockInFlight.current &&
      session !== undefined &&
      !session.locked &&
      (session.request.kind === "ssh" ||
        session.request.kind === "telnet" ||
        session.request.kind === "vnc") &&
      session.directoryRevision === dataDirectoryRevisionRef.current
    );
  }

  async function sendSnippet(
    id: string,
    execute = true,
    run?: PendingSnippetRun,
  ) {
    if (snippetRunInFlight.current)
      throw new Error(t("正在发送命令，请稍后再试。"));
    const snippet = workspaceRef.current.snippets.find(
      (item) => item.id === id,
    );
    if (snippet === undefined) throw new Error(t("这个片段已被删除。"));
    const command = snippet.command;
    const error = snippetTerminalCommandError(command);
    if (error !== null) throw new Error(t(error));
    const key = getActiveSessionKey(layoutRef.current);
    const target = broadcastContext.current.sessions.find(
      (session) => session.key === key,
    );
    const controller = key === null ? undefined : controllers.current.get(key);
    if (target === undefined || controller === undefined)
      throw new Error(t("请先打开一个终端会话。"));
    const hostId =
      target.request.kind === "ssh" ? target.request.host.id : null;
    const configuredHost =
      hostId === null
        ? undefined
        : workspaceRef.current.hosts.find((host) => host.id === hostId);
    if (!snippetAppliesToHost(snippet, hostId))
      throw new Error(t("此片段不适用于当前主机。"));
    const revision = snippetRunRevision.current;
    const directoryRevision = dataDirectoryRevisionRef.current;
    const originPage = broadcastContext.current.page;
    const manualInput = run === undefined && originPage === "sessions";
    const canDispatch = () => {
      const current = broadcastContext.current;
      const session = current.sessions.find((item) => item.key === key);
      const currentSnippet = workspaceRef.current.snippets.find(
        (item) => item.id === id,
      );
      return (
        revision === snippetRunRevision.current &&
        current.page === originPage &&
        (execute || current.page === "sessions") &&
        current.ready &&
        !current.workspaceLocked &&
        directoryRevision === dataDirectoryRevisionRef.current &&
        getActiveSessionKey(layoutRef.current) === key &&
        controllers.current.get(target.key) === controller &&
        session !== undefined &&
        session.status === "running" &&
        !session.locked &&
        session.directoryRevision === directoryRevision &&
        (session.request.kind === "ssh" || session.request.kind === "local") &&
        currentSnippet !== undefined &&
        currentSnippet.command === command &&
        snippetAppliesToHost(currentSnippet, hostId) &&
        (configuredHost === undefined ||
          workspaceRef.current.hosts.some(
            (host) =>
              host.id === configuredHost.id &&
              sameHostConnection(host, configuredHost),
          )) &&
        (run === undefined ||
          (pendingSnippetRun.current === run &&
            workspaceRef.current.hosts.some(
              (host) =>
                host.id === run.host.id && sameHostConnection(host, run.host),
            ))) &&
        (manualInput ? controller.canSendInput() : controller.canSendCommand())
      );
    };
    if (!canDispatch()) throw new Error(t("此终端当前无法接收命令。"));
    snippetRunInFlight.current = true;
    try {
      if (manualInput)
        await controller.send(execute ? command + "\r" : command, canDispatch);
      else
        await controller.sendCommand(command, canDispatch, execute);
      if (canDispatch()) {
        if (execute) dispatchNavigation({ type: "navigate", page: "sessions" });
        controller.focus();
        if (execute) notify(t("命令已发送至当前终端。"));
      }
    } finally {
      snippetRunInFlight.current = false;
    }
  }

  function finishSnippetRun(
    run: PendingSnippetRun,
    success: boolean,
    error?: unknown,
  ) {
    if (pendingSnippetRun.current !== run) return;
    pendingSnippetRun.current = null;
    setSnippetRunKey(null);
    if (success) run.resolve();
    else run.reject(error);
  }

  async function runSnippetOnHost(
    id: string,
    hostId: string,
    directoryRevision: number,
  ) {
    try {
      if (pendingSnippetRun.current !== null || snippetRunInFlight.current)
        throw new Error(t("正在发送命令，请稍后再试。"));
      if (
        !desktop ||
        !ready ||
        workspaceLocked ||
        directoryRevision !== dataDirectoryRevisionRef.current
      )
        throw new Error(t("片段或目标会话已变化，已取消运行。"));
      const current = workspaceRef.current;
      const snippet = current.snippets.find((item) => item.id === id);
      if (snippet === undefined) throw new Error(t("这个片段已被删除。"));
      const error = snippetTerminalCommandError(snippet.command);
      if (error !== null) throw new Error(t(error));
      const host = current.hosts.find((item) => item.id === hostId);
      if (host === undefined) throw new Error(t("主机已被删除，请重新选择。"));
      if (host.protocol !== undefined && host.protocol !== "ssh")
        throw new Error(t("请选择 SSH 主机。"));
      if (host.jumpserverMenu === true)
        throw new Error(t("JumpServer 交互菜单需要手动选择资产，暂不支持自动运行片段。"));
      if (!snippetAppliesToHost(snippet, host.id))
        throw new Error(t("此片段不适用于当前主机。"));
      const key = getActiveSessionKey(layoutRef.current);
      const session = broadcastContext.current.sessions.find(
        (item) => item.key === key,
      );
      const controller =
        key === null ? undefined : controllers.current.get(key);
      setSnippetRunTarget(null);
      if (
        session !== undefined &&
        session.request.kind === "ssh" &&
        session.request.host.id === host.id &&
        session.directoryRevision === directoryRevision &&
        sameHostConnection(session.request.host, host) &&
        session.status === "running" &&
        controller !== undefined &&
        controller.canSendCommand()
      ) {
        await sendSnippet(id);
        return;
      }
      let directory: string;
      const scope = snippetRunRevision.current;
      snippetRunInFlight.current = true;
      try {
        ({ directory } = await invoke<DataDirectoryInfo>("get_data_directory"));
      } finally {
        snippetRunInFlight.current = false;
      }
      const context = broadcastContext.current;
      const latest = workspaceRef.current;
      if (
        scope !== snippetRunRevision.current ||
        !context.ready ||
        context.workspaceLocked ||
        directoryRevision !== dataDirectoryRevisionRef.current ||
        !latest.hosts.some(
          (item) => item.id === host.id && sameHostConnection(item, host),
        ) ||
        !latest.snippets.some(
          (item) =>
            item.id === snippet.id &&
            item.command === snippet.command &&
            snippetAppliesToHost(item, host.id),
        )
      )
        throw new Error(t("片段或目标会话已变化，已取消运行。"));
      await new Promise<void>((resolve, reject) => {
        const key = crypto.randomUUID();
        const run: PendingSnippetRun = {
          snippet,
          host,
          key,
          directoryRevision,
          dispatching: false,
          resolve,
          reject,
        };
        pendingSnippetRun.current = run;
        setSnippetRunKey(key);
        try {
          if (
            !start(
              { kind: "ssh", host },
              host.name,
              undefined,
              directoryRevision,
              { key, managedAuth: true, expectedDirectory: directory },
            )
          )
            throw new Error(
              t("SSH、SCP 与本地终端需要 Termfaro 桌面应用。当前仅为界面预览。"),
            );
        } catch (error) {
          finishSnippetRun(run, false, error);
        }
      });
    } catch (error) {
      notify(String(error), true);
      throw error;
    }
  }

  async function runLibrarySnippet(id: string) {
    if (pendingSnippetRun.current !== null || snippetRunInFlight.current)
      throw new Error(t("正在发送命令，请稍后再试。"));
    const snippet = workspaceRef.current.snippets.find(
      (item) => item.id === id,
    );
    if (snippet === undefined) throw new Error(t("这个片段已被删除。"));
    const error = snippetTerminalCommandError(snippet.command);
    if (error !== null) throw new Error(t(error));
    const bound = snippet.hostIds;
    if (bound !== undefined && bound.length === 1) {
      await runSnippetOnHost(id, bound[0], dataDirectoryRevisionRef.current);
      return;
    }
    if (bound === undefined || bound.length === 0) {
      const key = getActiveSessionKey(layoutRef.current);
      const session = broadcastContext.current.sessions.find(
        (item) => item.key === key,
      );
      const controller =
        key === null ? undefined : controllers.current.get(key);
      if (
        session !== undefined &&
        session.status === "running" &&
        session.directoryRevision === dataDirectoryRevisionRef.current &&
        (session.request.kind === "ssh" || session.request.kind === "local") &&
        controller !== undefined &&
        controller.canSendCommand()
      ) {
        await sendSnippet(id);
        return;
      }
    }
    setSnippetRunTarget({
      id,
      directoryRevision: dataDirectoryRevisionRef.current,
    });
  }

  useLayoutEffect(() => {
    const run = pendingSnippetRun.current;
    if (run === null || run.dispatching) return;
    const session = sessions.find((item) => item.key === run.key);
    const snippet = workspace.snippets.find(
      (item) => item.id === run.snippet.id,
    );
    const host = workspace.hosts.find((item) => item.id === run.host.id);
    if (
      workspaceLocked ||
      connectDialogOpen ||
      run.directoryRevision !== dataDirectoryRevisionRef.current ||
      page !== "sessions" ||
      activeSession !== run.key ||
      session === undefined ||
      session.status === "error" ||
      session.status === "exited" ||
      snippet === undefined ||
      snippet.command !== run.snippet.command ||
      !snippetAppliesToHost(snippet, run.host.id) ||
      host === undefined ||
      !sameHostConnection(host, run.host)
    ) {
      finishSnippetRun(
        run,
        false,
        new Error(t("片段或目标会话已变化，已取消运行。")),
      );
      return;
    }
    if (session.status !== "running" || session.shellReady !== true) return;
    run.dispatching = true;
    void sendSnippet(run.snippet.id, true, run).then(
      () => finishSnippetRun(run, true),
      (error) => finishSnippetRun(run, false, error),
    );
  }, [
    snippetRunKey,
    sessions,
    workspace,
    workspaceLocked,
    connectDialogOpen,
    page,
    activeSession,
    dataDirectoryRevision,
  ]);

  useLayoutEffect(() => {
    if (
      snippetRunTarget !== null &&
      (workspaceLocked ||
        snippetRunTarget.directoryRevision !==
          dataDirectoryRevisionRef.current ||
        !workspace.snippets.some(
          (snippet) => snippet.id === snippetRunTarget.id,
        ))
    )
      setSnippetRunTarget(null);
  }, [
    snippetRunTarget,
    workspace.snippets,
    workspaceLocked,
    dataDirectoryRevision,
  ]);

  function newSidebarSnippet(group: string) {
    if (
      !ready ||
      workspaceLocked ||
      saveInFlight.current ||
      unlockInFlight.current
    )
      return;
    if (
      page === "sessions" &&
      focusedSession !== undefined &&
      focusedSession.directoryRevision !== dataDirectoryRevisionRef.current
    )
      return;
    setEditor(null);
    setLocalEditor(null);
    setSerialEditor(null);
    setGroupEditor(null);
    setWorkspaceEditor(null);
    setSessionMenu(null);
    setSnippetEditor({
      snippet: { id: crypto.randomUUID(), name: "", command: "", group },
      page,
      directoryRevision: dataDirectoryRevisionRef.current,
    });
  }

  async function saveSidebarSnippet(snippet: Snippet) {
    if (
      snippetEditor === null ||
      snippetEditor.directoryRevision !== dataDirectoryRevisionRef.current
    )
      throw new Error(t("数据目录已切换，请重新新建片段。"));
    const current = workspaceRef.current;
    if (current.snippets.some((item) => item.id === snippet.id))
      throw new Error(t("片段已存在，请关闭抽屉后重新创建。"));
    await saveWorkspace({
      ...current,
      snippets: [...current.snippets, snippet],
    });
  }

  async function sendBroadcastCommand(command: string, keys: string[]) {
    if (broadcastInFlight.current)
      throw new Error(t("已有广播正在发送，请等待完成。"));
    const commandError = broadcastCommandError(command);
    if (commandError !== null) throw new Error(t(commandError));
    if (
      broadcast === null ||
      !broadcastVisible ||
      keys.length < 2 ||
      new Set(keys).size !== keys.length
    )
      throw new Error(t("所选会话当前不可接收命令，请检查广播目标。"));
    const origin = broadcast;
    const epoch = broadcastEpoch.current;
    const targets = keys.map((key) => {
      const session = commandTargets.find((target) => target.key === key);
      const controller = controllers.current.get(key);
      if (
        session === undefined ||
        controller === undefined ||
        !controller.canSendCommand()
      )
        throw new Error(t("所选会话当前不可接收命令，请检查广播目标。"));
      return { session, controller };
    });
    const canDispatch = () => {
      const context = broadcastContext.current;
      const layout = layoutRef.current;
      if (
        epoch !== broadcastEpoch.current ||
        context.page !== "sessions" ||
        !context.ready ||
        context.workspaceLocked ||
        origin.groupId !== layout.activeGroupId ||
        origin.directoryRevision !== dataDirectoryRevisionRef.current
      )
        return false;
      const group = layout.groups.find((group) => group.id === origin.groupId);
      const eligible = broadcastTargets(
        context.sessions,
        group,
        origin.directoryRevision,
      );
      return targets.every(
        ({ session, controller }) =>
          eligible.some((target) => target.key === session.key) &&
          controllers.current.get(session.key) === controller &&
          controller.canSendCommand(),
      );
    };
    if (!canDispatch())
      throw new Error(t("所选会话当前不可接收命令，请检查广播目标。"));
    broadcastInFlight.current = true;
    setBroadcastSending(true);
    try {
      const results = await Promise.allSettled(
        targets.map(async ({ controller }) =>
          controller.sendCommand(command, canDispatch),
        ),
      );
      const failures: string[] = [];
      for (let index = 0; index < results.length; index++) {
        const result = results[index];
        if (result.status === "rejected")
          failures.push(
            `${targets[index].session.title}: ${String(result.reason)}`,
          );
      }
      if (failures.length > 0) {
        const message = t(
          "广播未全部发送（{sent}/{total}），请检查各终端后再操作：{error}",
          {
            sent: results.length - failures.length,
            total: results.length,
            error: failures.join("\n"),
          },
        );
        notify(message, true);
        throw new Error(message);
      }
      notify(t("已发送至 {count} 个 SSH 会话。", { count: results.length }));
    } finally {
      broadcastInFlight.current = false;
      setBroadcastSending(false);
    }
  }

  async function reconnectSession(key: string) {
    const session = sessions.find((item) => item.key === key);
    if (session === undefined) {
      notify(t("这个会话已关闭。"), true);
      return;
    }
    if (session.request.kind !== "ssh" && session.request.kind !== "telnet") {
      notify(t("此会话不支持重新连接。"), true);
      return;
    }
    if (session.status === "starting") return;
    if (session.directoryRevision !== dataDirectoryRevisionRef.current) {
      notify(t("数据目录已切换，请从当前主机列表重新连接。"), true);
      return;
    }
    if (!canReconnectSession(key)) {
      notify(t("当前无法重新连接，请先完成本地数据操作。"), true);
      return;
    }
    if (session.status === "idle") {
      setSessionMenu(null);
      commitLayout({ type: "focusSession", sessionKey: key });
      dispatchNavigation({ type: "navigate", page: "sessions" });
      activateRestoredSession(key);
      return;
    }
    const controller = controllers.current.get(key);
    if (controller === undefined) {
      notify(t("这个会话已关闭。"), true);
      return;
    }
    setSessionMenu(null);
    commitLayout({ type: "focusSession", sessionKey: key });
    dispatchNavigation({ type: "navigate", page: "sessions" });
    try {
      await controller.reconnect();
    } catch (error) {
      if (!controllers.current.has(key)) return;
      setSessions((previous) =>
        previous.map((item) =>
          item.key === key && item.status === "starting"
            ? { ...item, status: "error" }
            : item,
        ),
      );
      notify(error instanceof Error ? error.message : String(error), true);
    }
  }

  function clearHover() {
    if (tabHover.current !== null) clearTimeout(tabHover.current.timer);
    tabHover.current = null;
  }

  function clearTerminalDrag() {
    clearHover();
    if (tabScrollFrame.current !== null) {
      cancelAnimationFrame(tabScrollFrame.current);
      tabScrollFrame.current = null;
    }
    const drag = terminalDrag.current;
    if (drag !== null && drag.element.hasPointerCapture(drag.pointerId))
      drag.element.releasePointerCapture(drag.pointerId);
    terminalDrag.current = null;
    setDragPreview(null);
    setSplitDrop(null);
    setTabDrop(null);
  }

  function tabDropAt(source: DragSource, x: number, y: number) {
    if (source.kind !== "group") return null;
    const strip = workspaceTabs.current!;
    const bounds = strip.getBoundingClientRect();
    if (
      x < bounds.left ||
      x > bounds.right ||
      y < bounds.top ||
      y > bounds.bottom
    )
      return null;
    let lastGroupId: string | null = null;
    for (const tab of strip.querySelectorAll<HTMLElement>(
      "[data-session-group]",
    )) {
      const groupId = tab.dataset.sessionGroup!;
      if (groupId === source.groupId) continue;
      const rect = tab.getBoundingClientRect();
      if (x < rect.left + rect.width / 2)
        return { targetGroupId: groupId, position: "before" as const };
      lastGroupId = groupId;
    }
    return lastGroupId === null
      ? null
      : { targetGroupId: lastGroupId, position: "after" as const };
  }

  function showTabDrop(target: ReturnType<typeof tabDropAt>) {
    setTabDrop((previous) =>
      previous?.targetGroupId === target?.targetGroupId &&
      previous?.position === target?.position
        ? previous
        : target,
    );
  }

  function scrollTerminalTabs() {
    tabScrollFrame.current = null;
    const drag = terminalDrag.current;
    if (drag === null || !drag.started || drag.source.kind !== "group") return;
    const strip = workspaceTabs.current!;
    const bounds = strip.getBoundingClientRect();
    if (
      drag.x < bounds.left ||
      drag.x > bounds.right ||
      drag.y < bounds.top ||
      drag.y > bounds.bottom
    )
      return;
    const edge = Math.min(32, bounds.width / 4);
    const delta =
      drag.x < bounds.left + edge
        ? -Math.ceil(((bounds.left + edge - drag.x) / edge) * 12)
        : drag.x > bounds.right - edge
          ? Math.ceil(((drag.x - bounds.right + edge) / edge) * 12)
          : 0;
    const previous = strip.scrollLeft;
    strip.scrollLeft += delta;
    if (strip.scrollLeft === previous) return;
    showTabDrop(tabDropAt(drag.source, drag.x, drag.y));
    tabScrollFrame.current = requestAnimationFrame(scrollTerminalTabs);
  }

  function beginTerminalDrag(
    source: DragSource,
    event: ReactPointerEvent<HTMLElement>,
  ) {
    if (
      terminalDrag.current !== null ||
      event.button !== 0 ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey
    )
      return;
    if (
      event.target instanceof Element &&
      event.target.closest(".close-tab, .terminal-pane-close, input, textarea, [contenteditable], [data-session-title-editor]")
    )
      return;
    setSessionMenu(null);
    terminalDrag.current = {
      source,
      x: event.clientX,
      y: event.clientY,
      pointerId: event.pointerId,
      element: event.currentTarget,
      started: false,
    };
  }

  function validDrop(
    source: DragSource,
    x: number,
    y: number,
  ): SplitDrop | null {
    const target = terminalWorkspace.current?.hitTest(x, y);
    if (target === undefined || target === null) return null;
    if (source.kind === "group") {
      if (
        findSessionGroup(layoutRef.current, target.targetSessionKey)?.id ===
        source.groupId
      )
        return null;
    } else if (source.sessionKey === target.targetSessionKey) return null;
    return { targetSessionKey: target.targetSessionKey, edge: target.edge };
  }

  function moveTerminalDrag(event: PointerEvent) {
    const drag = terminalDrag.current;
    if (drag === null || drag.pointerId !== event.pointerId) return;
    if (
      !drag.started &&
      Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 6
    )
      return;
    if (!drag.started) drag.element.setPointerCapture(drag.pointerId);
    drag.started = true;
    drag.x = event.clientX;
    drag.y = event.clientY;
    const source = drag.source;
    const sourceGroup =
      source.kind === "group"
        ? layoutRef.current.groups.find((group) => group.id === source.groupId)
        : findSessionGroup(layoutRef.current, source.sessionKey);
    if (sourceGroup === undefined) {
      clearTerminalDrag();
      return;
    }
    const key =
      drag.source.kind === "session"
        ? drag.source.sessionKey
        : sourceGroup.focusedKey;
    const session = sessions.find((item) => item.key === key);
    if (session === undefined) {
      clearTerminalDrag();
      return;
    }
    setDragPreview({
      x: event.clientX,
      y: event.clientY,
      title: session.title,
    });
    const reorder = tabDropAt(drag.source, event.clientX, event.clientY);
    showTabDrop(reorder);
    const target =
      reorder === null
        ? validDrop(drag.source, event.clientX, event.clientY)
        : null;
    setSplitDrop((previous) =>
      previous?.targetSessionKey === target?.targetSessionKey &&
      previous?.edge === target?.edge
        ? previous
        : target,
    );
    if (drag.source.kind === "group") {
      clearHover();
      if (tabScrollFrame.current === null)
        tabScrollFrame.current = requestAnimationFrame(scrollTerminalTabs);
      return;
    }
    const hovered = document
      .elementFromPoint(event.clientX, event.clientY)
      ?.closest<HTMLElement>("[data-session-group]");
    const groupId = hovered?.dataset.sessionGroup;
    if (
      groupId === undefined ||
      groupId === sourceGroup.id ||
      groupId === layoutRef.current.activeGroupId
    ) {
      clearHover();
      return;
    }
    if (tabHover.current?.groupId === groupId) return;
    clearHover();
    tabHover.current = {
      groupId,
      timer: setTimeout(() => {
        if (
          terminalDrag.current === null ||
          !layoutRef.current.groups.some((group) => group.id === groupId)
        )
          return;
        commitLayout({ type: "focusGroup", groupId });
        dispatchNavigation({ type: "navigate", page: "sessions" });
      }, 300),
    };
  }

  function finishTerminalDrag(event: PointerEvent) {
    const drag = terminalDrag.current;
    if (drag === null || drag.pointerId !== event.pointerId) return;
    const outside = drag.started && (
      event.clientX < 0 || event.clientY < 0 ||
      event.clientX >= window.innerWidth || event.clientY >= window.innerHeight
    );
    const reorder = drag.started && !outside
      ? tabDropAt(drag.source, event.clientX, event.clientY)
      : null;
    const target = drag.started && !outside
      ? reorder === null
        ? validDrop(drag.source, event.clientX, event.clientY)
        : null
      : null;
    if (drag.started) {
      suppressTabClick.current = true;
      setTimeout(() => {
        suppressTabClick.current = false;
      }, 0);
    }
    clearTerminalDrag();
    if (outside) {
      if (drag.source.kind === "group") {
        const groupId = drag.source.groupId;
        const key = layoutRef.current.groups.find((group) => group.id === groupId)?.focusedKey;
        if (key !== undefined) void openSessionWindow(key, true);
      }
      return;
    }
    if (reorder !== null && drag.source.kind === "group") {
      try {
        commitLayout({
          type: "reorderGroup",
          groupId: drag.source.groupId,
          ...reorder,
        });
        focusActiveTerminal();
      } catch (error) {
        notify(String(error), true);
      }
      return;
    }
    if (target === null) return;
    try {
      const next = commitLayout(
        drag.source.kind === "group"
          ? {
              type: "dockGroup",
              sourceGroupId: drag.source.groupId,
              targetKey: target.targetSessionKey,
              edge: target.edge,
              splitId: crypto.randomUUID(),
            }
          : {
              type: "dockSession",
              sourceKey: drag.source.sessionKey,
              targetKey: target.targetSessionKey,
              edge: target.edge,
              splitId: crypto.randomUUID(),
            },
      );
      dispatchNavigation({ type: "navigate", page: "sessions" });
      const key = getActiveSessionKey(next)!;
      requestAnimationFrame(() => controllers.current.get(key)?.focus());
    } catch (error) {
      notify(String(error), true);
    }
  }

  const dragHandlers = useRef({
    move: moveTerminalDrag,
    finish: finishTerminalDrag,
    cancel: clearTerminalDrag,
  });
  dragHandlers.current = {
    move: moveTerminalDrag,
    finish: finishTerminalDrag,
    cancel: clearTerminalDrag,
  };
  useEffect(() => {
    const move = (event: PointerEvent) => dragHandlers.current.move(event);
    const finish = (event: PointerEvent) => dragHandlers.current.finish(event);
    const cancel = () => dragHandlers.current.cancel();
    const blur = () => {
      cancel();
      setRenameSession(null);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", blur);
      dragHandlers.current.cancel();
    };
  }, []);

  function connect(value: string, fromDialog = false) {
    try {
      const host = parseQuickConnect(
        value,
        workspaceLocked ? [] : workspace.hosts,
        t,
      );
      if (startHost(host) && fromDialog)
        closeConnectDialog();
    } catch (error) {
      notify(String(error), true);
    }
  }

  function closeTransferDialog() {
    setTransferDialog(null);
    if (
      transferDialog === null ||
      typeof transferDialog === "string" ||
      importPicking.current
    )
      return;
    importPicking.current = true;
    void invoke("cancel_workspace_import", { id: transferDialog.id })
      .catch((error) => notify(String(error), true))
      .finally(() => {
        importPicking.current = false;
        if (desktop) requestNativeImport();
      });
  }

  function beginBackupImport() {
    setMenuOpen(false);
    if (
      importPicking.current ||
      transferDialog !== null ||
      pendingImport !== null
    )
      return;
    if (workspaceLocked || saveInFlight.current || unlockInFlight.current) {
      notify(t("请先解锁本地工作区，再导入配置。"), true);
      return;
    }
    void selectBackupImport("pick_workspace_import");
  }

  function releaseImportPicking() {
    importPicking.current = false;
    if (nativeImportRequested.current) wakeNativeImport();
  }

  async function selectBackupImport(
    command: "pick_workspace_import" | "claim_workspace_import",
  ) {
    importPicking.current = true;
    const revision = dataDirectoryRevisionRef.current;
    try {
      const selected = await invoke<WorkspaceImportFile | null>(command);
      if (selected === null) return;
      const directoryChanged =
        revision !== dataDirectoryRevisionRef.current ||
        broadcastContext.current.workspaceLocked;
      if (
        directoryChanged ||
        !canClaimNativeImportRef.current ||
        saveInFlight.current ||
        unlockInFlight.current
      ) {
        await invoke("cancel_workspace_import", { id: selected.id });
        throw new Error(
          directoryChanged
            ? t("数据目录已切换，请在当前目录重新导入。")
            : t("当前窗口状态已变化，请重新打开备份。"),
        );
      }
      setTransferDialog(selected);
    } catch (error) {
      notify(String(error), true);
    } finally {
      releaseImportPicking();
    }
  }

  function beginSSHImport() {
    setMenuOpen(false);
    if (workspaceLocked) {
      notify(t("请先解锁本地工作区，再导入配置。"), true);
      return;
    }
    setSshImportError("");
    setSshImportOpen(true);
  }

  async function importSSH() {
    if (importPicking.current) return;
    if (workspaceLocked || saveInFlight.current || unlockInFlight.current) {
      setSshImportError(t("请先解锁本地工作区，再导入配置。"));
      return;
    }
    importPicking.current = true;
    setSshImportBusy(true);
    setSshImportError("");
    const revision = dataDirectoryRevisionRef.current;
    try {
      const content = await invoke<string | null>("read_ssh_config");
      if (content === null) return;
      if (revision !== dataDirectoryRevisionRef.current)
        throw new Error(t("数据目录已切换，请在当前目录重新导入。"));
      const result = await invoke<{ hosts: Host[]; warnings: string[] }>(
        "import_ssh_config",
        { content },
      );
      if (
        revision !== dataDirectoryRevisionRef.current ||
        broadcastContext.current.workspaceLocked
      )
        throw new Error(t("数据目录已切换，请在当前目录重新导入。"));
      if (result.hosts.length === 0) {
        setSshImportError(
          [t("没有找到可导入的具体 Host 条目。"), ...result.warnings].join(" "),
        );
        return;
      }
      setPendingImport({
        workspace: {
          ...emptyWorkspace,
          hosts: result.hosts,
        },
        source: t("OpenSSH 配置"),
        warnings: result.warnings,
      });
      setSshImportOpen(false);
    } catch (error) {
      setSshImportError(String(error));
    } finally {
      releaseImportPicking();
      setSshImportBusy(false);
    }
  }

  const localTerminals = workspace.localTerminals ?? [];
  const serialConnections = workspace.serialConnections ?? [];
  const savedWorkspaces = workspace.savedWorkspaces ?? [];
  const sshHosts = useMemo(
    () => workspace.hosts.filter((host) => (host.protocol ?? "ssh") === "ssh"),
    [workspace.hosts],
  );
  const groups = hostGroupNames(workspace);
  const groupTransferHostIds =
    group === null
      ? []
      : sshHosts
          .filter((host) => host.group === group)
          .map((host) => host.id);
  const normalizedQuery = query.toLocaleLowerCase();
  const visibleGroups = groups.filter((name) =>
    name.toLocaleLowerCase().includes(normalizedQuery),
  );
  const connections: (
    | Host
    | LocalTerminal
    | SerialConnection
    | SavedWorkspace
  )[] = [
    ...workspace.hosts,
    ...localTerminals,
    ...serialConnections,
    ...savedWorkspaces,
  ];
  const groupCounts = new Map<string, number>();
  for (const connection of connections)
    groupCounts.set(
      connection.group,
      (groupCounts.get(connection.group) ?? 0) + 1,
    );
  const sortDirectionLabel = t(
    sortField === "createdAt"
      ? sortDirection === "asc"
        ? "最早创建"
        : "最新创建"
      : sortDirection === "asc"
        ? "最久未用"
        : "最近使用",
  );
  const matchingConnections = connections.filter(
    (host) =>
      (group === null || host.group === group) &&
      [
        host.name,
        host.group,
        ...("hostname" in host
          ? [
              host.hostname,
              host.username,
              ...(host.jumpserver === undefined
                ? []
                : [host.jumpserver.asset, host.jumpserver.username]),
              ...host.tags,
            ]
          : "workingDirectory" in host
            ? [host.workingDirectory]
            : "root" in host
              ? []
              : [host.port, String(host.baudRate)]),
      ].some((value) => value.toLocaleLowerCase().includes(normalizedQuery)),
  );
  const availableHostKinds = new Set<HostListKind>();
  const filterMatches: (Host | LocalTerminal)[] = [];
  for (const connection of matchingConnections) {
    let kind: HostListKind;
    if ("hostname" in connection) {
      kind = connection.jumpserver === undefined && connection.jumpserverMenu !== true
        ? (connection.protocol ?? "ssh")
        : "jumpserver";
    } else if ("workingDirectory" in connection) {
      kind = "local";
    } else continue;
    availableHostKinds.add(kind);
    if (kind === hostListFilter) filterMatches.push(connection);
  }
  const activeHostListFilter = filterMatches.length === 0 ? "all" : hostListFilter;
  useEffect(() => {
    if (hostListFilter !== activeHostListFilter)
      setHostListFilter(activeHostListFilter);
  }, [hostListFilter, activeHostListFilter]);
  const hostListOptions = [
    ["all", t("全部")],
    ["local", t("本地")],
    ["ssh", t("SSH 直连")],
    ["jumpserver", "JumpServer"],
    ["telnet", "Telnet"],
    ["vnc", "VNC"],
  ] as const;
  const filtered = sortedConnections(
    activeHostListFilter === "all" ? matchingConnections : filterMatches,
    sortField,
    sortDirection,
  );
  const emptyHostGroup =
    group !== null && query === "" && activeHostListFilter === "all";
  const hostSelection = useHostSelection({
    entries: filtered,
    isMac: metaKey,
    scope: JSON.stringify([
      dataDirectoryRevision,
      page,
      group,
      query,
      activeHostListFilter,
      sortField,
      sortDirection,
      view,
    ]),
    active:
      page === "hosts" &&
      ready &&
      !workspaceLocked &&
      !saving &&
      !unlocking &&
      editor === null &&
      (localEditor === null || localEditorPage !== "hosts") &&
      serialEditor === null &&
      (workspaceEditor === null || workspaceEditor.page !== "hosts") &&
      groupEditor === null &&
      hostDeletion === null &&
      !storageSettingsOpen &&
      !appearanceSettingsOpen &&
      !connectDialogOpen &&
      !sshImportOpen &&
      !deviceTransferOpen &&
      !profileDialogOpen &&
      transferDialog === null &&
      pendingImport === null,
    t,
    onConnect: connectSelectedHosts,
    onDelete: requestHostDeletion,
    onMove: moveSelectedHosts,
    onScan: addSelectedHostsToScan,
    canScan: (ids) =>
      ids.every((id) =>
        sshHosts.some((host) => host.id === id),
      ),
    onSend: canSendToProfile
      ? (hostIds) => openProfileSend({ hostIds, snippetIds: [] })
      : undefined,
    canSend: (ids) =>
      ids.every((id) =>
        workspaceRef.current.hosts.some((host) => host.id === id),
      ),
  });

  function addSelectedHostsToScan(ids: string[]) {
    try {
      checkHostSelectionScope(dataDirectoryRevision);
      const profiles = selectedConnections(workspaceRef.current, ids, t);
      if (
        !profiles.every((profile) =>
          "hostname" in profile && (profile.protocol ?? "ssh") === "ssh",
        )
      )
        throw new Error(t("请选择 SSH 主机。"));
      setHealthPreselection(profiles.map((host) => host.id));
      nav("health");
    } catch (error) {
      notify(String(error), true);
    }
  }

  useEffect(() => {
    if (
      page !== "hosts" ||
      workspaceLocked ||
      storageSettingsOpen ||
      appearanceSettingsOpen
    ) {
      setHostDeletion(null);
      setHostDeletionError("");
      setSshImportOpen(false);
      setSshImportError("");
    }
  }, [
    page,
    dataDirectoryRevision,
    workspaceLocked,
    storageSettingsOpen,
    appearanceSettingsOpen,
  ]);

  function checkHostSelectionScope(revision: number) {
    if (
      revision !== dataDirectoryRevisionRef.current ||
      page !== "hosts" ||
      !ready ||
      workspaceLocked
    )
      throw new Error(t("所选连接已变化，请重新选择。"));
  }

  function openHostFileTransfer(id: string) {
    try {
      checkHostSelectionScope(dataDirectoryRevision);
      if (saveInFlight.current || unlockInFlight.current)
        throw new Error(t("正在保存本地数据，请稍后再试。"));
      const host = sshHosts.find((host) => host.id === id);
      if (host === undefined)
        throw new Error(t("请选择 SSH 主机。"));
      if (host.jumpserverMenu === true)
        throw new Error(t("JumpServer 交互菜单不支持 SFTP，请使用资产直连。"));
      setFileTransferHostId(id);
      nav("transfer");
    } catch (error) {
      notify(String(error), true);
    }
  }

  function openDeviceTransfer(initialHostIds: readonly string[] = []) {
    if (
      !canOpenDeviceTransfer ||
      saveInFlight.current ||
      unlockInFlight.current ||
      dataDirectoryRevision !== dataDirectoryRevisionRef.current
    )
      return;
    setWorkspaceMenuOpen(false);
    setDeviceTransferHostIds(initialHostIds);
  }

  function connectSelectedHosts(ids: string[]) {
    try {
      checkHostSelectionScope(dataDirectoryRevision);
      if (!desktop) {
        notify(
          t("SSH、SCP 与本地终端需要 Termfaro 桌面应用。当前仅为界面预览。"),
          true,
        );
        return;
      }
      const profiles = selectedConnections(workspaceRef.current, ids, t);
      for (const profile of profiles) {
        if ("root" in profile) openSavedWorkspace(profile);
        else if ("hostname" in profile)
          startHost(profile);
        else if ("workingDirectory" in profile)
          start({ kind: "local", profile }, profile.name);
        else start({ kind: "serial", profile }, profile.name);
      }
    } catch (error) {
      notify(String(error), true);
    }
  }

  async function moveSelectedHosts(ids: string[], name: string) {
    try {
      checkHostSelectionScope(dataDirectoryRevision);
      const current = workspaceRef.current;
      const next = moveConnectionsToGroup(current, ids, name, t);
      if (next === current) return;
      await saveWorkspace(next);
      hostSelection.clear();
      notify(
        t("已将 {count} 个连接移入「{group}」", {
          count: ids.length,
          group: name,
        }),
      );
    } catch (error) {
      notify(String(error), true);
    }
  }

  function requestHostDeletion(ids: string[]) {
    try {
      checkHostSelectionScope(dataDirectoryRevision);
      const profiles = selectedConnections(workspaceRef.current, ids, t);
      setHostDeletion({
        ids: profiles.map((profile) => profile.id),
        directoryRevision: dataDirectoryRevision,
      });
      setHostDeletionError("");
    } catch (error) {
      notify(String(error), true);
    }
  }

  async function deleteSelectedHosts() {
    if (hostDeletion === null || saveInFlight.current) return;
    setHostDeletionError("");
    try {
      checkHostSelectionScope(hostDeletion.directoryRevision);
      await saveWorkspace(
        removeConnections(workspaceRef.current, hostDeletion.ids, t),
      );
      const removed = new Set(hostDeletion.ids);
      setEditor((current) =>
        current !== null && removed.has(current.id) ? null : current,
      );
      setLocalEditor((current) =>
        current !== null && removed.has(current.id) ? null : current,
      );
      setSerialEditor((current) =>
        current !== null && removed.has(current.id) ? null : current,
      );
      setWorkspaceEditor((current) =>
        current !== null && removed.has(current.profile.id) ? null : current,
      );
      setHostDeletion(null);
      notify(t("已删除 {count} 个连接", { count: removed.size }));
    } catch (error) {
      setHostDeletionError(String(error));
    }
  }

  const runningCount = sessions.filter(
    (session) => session.status !== "exited" && session.status !== "idle",
  ).length;

  function nav(next: Page | "home") {
    if (next === "sessions" && sessions.length === 0) {
      openConnectDialog();
      return;
    }
    if (next !== page) broadcastEpoch.current++;
    if (next === "transfer") setFileTransferVisited(true);
    dispatchNavigation({ type: "navigate", page: next });
    setMenuOpen(false);
    setWorkspaceMenuOpen(false);
  }

  function openConnectDialog() {
    setMenuOpen(false);
    setWorkspaceMenuOpen(false);
    setSessionMenu(null);
    setRenameSession(null);
    setConnectDialogOpen(true);
  }

  function closeConnectDialog() {
    setConnectDialogOpen(false);
    setConnectInput("");
    focusActiveTerminal();
  }

  function closeToolTab(target: ToolPage) {
    if (
      target === "settings" &&
      (saveInFlight.current || unlockInFlight.current)
    )
      return;
    if (target === "transfer") setFileTransferHostId(null);
    dispatchNavigation({ type: "closeTool", tab: target });
  }

  function closeCurrentTab() {
    if (profileDialogOpen) return;
    if (connectDialogVisible) {
      closeConnectDialog();
      return;
    }
    if (page === "settings") {
      closeToolTab(page);
      return;
    }
    if (
      workspaceLocked ||
      hostDeletion !== null ||
      sshImportOpen ||
      deviceTransferOpen ||
      transferDialog !== null ||
      pendingImport !== null ||
      appearanceSettingsOpen ||
      groupEditor !== null ||
      localEditor !== null ||
      serialEditor !== null ||
      workspaceEditor !== null ||
      snippetEditor !== null ||
      snippetRunTarget !== null ||
      broadcast !== null ||
      passwordUnlockOpen
    )
      return;
    dragHandlers.current.cancel();
    setRenameSession(null);
    setSessionMenu(null);
    setMenuOpen(false);
    setWorkspaceMenuOpen(false);
    if (page === "sessions") {
      const groupId = layoutRef.current.activeGroupId;
      if (groupId === null) return;
      const group = layoutRef.current.groups.find(
        (group) => group.id === groupId,
      )!;
      closeSessions(collectSessionKeys(group.root));
    } else if (!isHomePage(page)) closeToolTab(page);
  }

  const tabCloseHandler = useRef(closeCurrentTab);
  tabCloseHandler.current = closeCurrentTab;
  useEffect(() => {
    if (!desktop || !isMac) return;
    let disposed = false;
    let detach: (() => void) | undefined;
    void listen("close-active-tab", () => tabCloseHandler.current())
      .then((unlisten) => {
        if (disposed) unlisten();
        else detach = unlisten;
      })
      .catch((error) =>
        notify(t("关闭标签快捷键注册失败：") + String(error), true),
      );
    return () => {
      disposed = true;
      detach?.();
    };
  }, [notify]);

  useEffect(() => {
    if (
      !nativeSettingsRequested ||
      saving ||
      unlocking ||
      saveInFlight.current ||
      unlockInFlight.current
    )
      return;
    setNativeSettingsRequested(false);
    setAppearanceSettingsOpen(false);
    dispatchNavigation({ type: "navigate", page: "settings" });
  }, [nativeSettingsRequested, saving, unlocking]);

  useEffect(() => {
    if (!desktop) return;
    let disposed = false;
    let detach: (() => void) | undefined;
    void listen("workspace-import-requested", requestNativeImport)
      .then((unlisten) => {
        if (disposed) unlisten();
        else {
          detach = unlisten;
          requestNativeImport();
        }
      })
      .catch((error) => {
        if (!disposed) notify(String(error), true);
      });
    return () => {
      disposed = true;
      detach?.();
    };
  }, [notify, requestNativeImport]);

  useEffect(() => {
    if (
      !nativeImportRequested.current ||
      !canClaimNativeImport ||
      importPicking.current ||
      saveInFlight.current ||
      unlockInFlight.current
    )
      return;
    nativeImportRequested.current = false;
    void selectBackupImport("claim_workspace_import");
  }, [canClaimNativeImport, nativeImportSignal]);

  const menuSession =
    sessionMenu === null
      ? undefined
      : sessions.find((session) => session.key === sessionMenu.key);
  const menuGroup =
    sessionMenu === null
      ? undefined
      : findSessionGroup(sessionLayout, sessionMenu.key);
  const snippetRunSelection =
    snippetRunTarget === null
      ? undefined
      : workspace.snippets.find(
          (snippet) => snippet.id === snippetRunTarget.id,
        );

  useEffect(() => {
    if (
      renameSession !== null &&
      (page !== "sessions" || activeSession !== renameSession.key)
    )
      setRenameSession(null);
  }, [page, activeSession, renameSession]);

  useLayoutEffect(() => {
    if (terminalSidebarOpen && terminalSidebarAvailable && !workspaceLocked)
      return clearTerminalSearch;
  }, [
    terminalSidebarOpen,
    terminalSidebarAvailable,
    terminalSidebarKey,
    workspaceLocked,
  ]);

  const workspaceName = activeProfile?.name ?? t("默认空间");
  const workspaceInitial = activeProfile
    ? (workspaceInitials?.segment(activeProfile.name).containing(0)?.segment ??
      Array.from(activeProfile.name)[0])
    : undefined;

  return (
    <I18nProvider value={i18n}>
      <div
        ref={shell}
        className={`app-shell ${isMac ? "platform-macos" : ""} ${homeActive ? "home-layout" : "focus-layout"} ${page === "sessions" ? "terminal-layout" : ""} ${saving ? "saving" : ""}`}
        data-appearance={appearance}
        data-color-scheme={colorScheme}
        data-focus-mode="pointer"
        onPointerDownCapture={() => setFocusMode("pointer")}
        onPointerMoveCapture={() => setFocusMode("pointer")}
        onKeyDownCapture={(event) => {
          if (!isImeKeyEvent(event.nativeEvent)) setFocusMode("keyboard");
        }}
        onClickCapture={(event) => {
          if (event.detail === 0) setFocusMode("keyboard");
        }}
        style={{
          ...appPalette.style,
          fontFamily: fontFamily(preferences.appFont, "app"),
        }}
        aria-busy={saving}
      >
        <header className="workspace-bar" data-tauri-drag-region>
          <div
            className="workspace-tablist"
            data-terminal-dragging={dragPreview !== null}
            role="tablist"
            aria-label={t("工作区标签")}
          >
            <div className="workspace-home-region" data-tauri-drag-region>
              <div className={`workspace-home ${homeActive ? "active" : ""}`}>
                <button
                  type="button"
                  role="tab"
                  aria-selected={homeActive}
                  onClick={() => nav("home")}
                  title={workspaceName}
                >
                  {activeProfile === undefined ? (
                    <img className="workspace-logo" src="/termfaro.png" alt="" />
                  ) : (
                    <span className="workspace-avatar" aria-hidden="true">
                      {workspaceInitial}
                    </span>
                  )}
                  <span className="workspace-space-name">{workspaceName}</span>
                </button>
                <button
                  ref={workspaceMenuTrigger}
                  type="button"
                  className="workspace-chevron"
                  aria-label={t("工作空间菜单")}
                  aria-haspopup="menu"
                  aria-expanded={workspaceMenuOpen}
                  aria-controls={
                    workspaceMenuOpen ? workspaceMenuId : undefined
                  }
                  onClick={() => setWorkspaceMenuOpen((open) => !open)}
                  onKeyDown={(event) => {
                    if (
                      event.key === "ArrowDown" &&
                      !isImeKeyEvent(event.nativeEvent)
                    ) {
                      event.preventDefault();
                      setWorkspaceMenuOpen(true);
                    }
                  }}
                >
                  <ChevronDown size={14} aria-hidden="true" />
                </button>
                {workspaceMenuOpen && (
                  <CardMenu
                    anchor={workspaceMenuTrigger}
                    id={workspaceMenuId}
                    label={t("工作空间菜单")}
                    onClose={() => setWorkspaceMenuOpen(false)}
                  >
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => nav("home")}
                    >
                      <ShieldCheck size={14} />
                      {t("本地工作空间")}
                    </button>
                    {profileCatalog !== null && (
                      <button type="button" role="menuitem" onClick={openProfiles}>
                        <UsersRound size={14} />
                        {t("用户空间")}
                      </button>
                    )}
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => nav("vault")}
                    >
                      <Cloud size={14} />
                      {t("云端同步")}
                    </button>
                    <button
                      type="button"
                      role="menuitem"
                      disabled={!canOpenDeviceTransfer}
                      onClick={() => openDeviceTransfer()}
                    >
                      <QrCode size={14} />
                      {t("扫码传到手机")}
                    </button>
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => nav("about")}
                    >
                      <CircleHelp size={14} />
                      {t("关于与隐私")}
                    </button>
                  </CardMenu>
                )}
              </div>
            </div>
            <div className="workspace-tabs" ref={workspaceTabs}>
              {toolTabs.map((tab) => (
                <div
                  className={`workspace-tab ${page === tab ? "active" : ""}`}
                  key={tab}
                >
                  <button
                    role="tab"
                    aria-selected={page === tab}
                    onClick={() => nav(tab)}
                  >
                    {tab === "transfer" ? (
                      <Folder size={14} />
                    ) : tab === "vault" ? (
                      <Cloud size={14} />
                    ) : tab === "settings" ? (
                      <Settings2 size={14} />
                    ) : (
                      <CircleHelp size={14} />
                    )}
                    <span>{t(pageTitles[tab])}</span>
                  </button>
                  <button
                    className="close-tab"
                    aria-label={t("关闭 {name}", {
                      name: t(pageTitles[tab]),
                    })}
                    onClick={() => closeToolTab(tab)}
                  >
                    <X size={12} />
                  </button>
                </div>
              ))}
              {sessionLayout.groups.map((group) => {
                const session = sessions.find(
                  (item) => item.key === group.focusedKey,
                )!;
                const keys = collectSessionKeys(group.root);
                const statusText = sessionStatusText(session, t);
                const TabIcon =
                  session.request.kind === "vnc" ? Monitor :
                  session.request.kind === "serial" ? Cable : Terminal;
                const tabTheme = resolveAppTheme(
                  sessionTheme(session, terminalTheme),
                  systemDark,
                );
                return (
                  <div
                    key={group.id}
                    data-session-group={group.id}
                    data-tab-drop={
                      tabDrop?.targetGroupId === group.id
                        ? tabDrop.position
                        : undefined
                    }
                    data-color-scheme={tabTheme.colorScheme}
                    style={{
                      ...tabTheme.style,
                      colorScheme: tabTheme.colorScheme,
                    }}
                    className={
                      "workspace-tab " +
                      (page === "sessions" &&
                      sessionLayout.activeGroupId === group.id
                        ? "active"
                        : "")
                    }
                    onPointerDown={(event) =>
                      beginTerminalDrag(
                        { kind: "group", groupId: group.id },
                        event,
                      )
                    }
                    onContextMenu={(event) => {
                      event.preventDefault();
                      event.stopPropagation();
                      setSessionMenu({
                        key: group.focusedKey,
                        scope: "group",
                        x: event.clientX,
                        y: event.clientY,
                      });
                    }}
                  >
                    {renameSession !== null &&
                    renameSession.key === session.key ? (
                      <div className="workspace-tab-edit">
                        <span
                          className={"session-indicator " + session.status}
                          title={statusText}
                        />
                        <TabIcon size={14} />
                        <SessionTitleEditor
                          key={session.key}
                          initialTitle={renameSession.title}
                          onConfirm={(title) => {
                            if (
                              title.trim().length === 0 ||
                              /[\x00-\x1f\x7f]/.test(title)
                            ) {
                              notify(t("请输入不含控制字符的会话名称。"), true);
                              return;
                            }
                            setSessions((previous) =>
                              previous.map((item) =>
                                item.key === session.key
                                  ? { ...item, title }
                                  : item,
                              ),
                            );
                            setRenameSession(null);
                            focusActiveTerminal();
                          }}
                          onCancel={(reason) => {
                            setRenameSession(null);
                            if (reason === "escape") focusActiveTerminal();
                          }}
                        />
                      </div>
                    ) : (
                      <button
                        role="tab"
                        aria-selected={
                          page === "sessions" &&
                          sessionLayout.activeGroupId === group.id
                        }
                        title={`${session.title} · ${statusText}`}
                        onClick={() => selectGroup(group.id)}
                      >
                        <span
                          className={"session-indicator " + session.status}
                          title={statusText}
                        />
                        <TabIcon size={14} />
                        <span className="workspace-tab-title">
                          {session.title}
                        </span>
                        {session.locked && (
                          <LockKeyhole size={12} aria-label={t("会话已锁定")} />
                        )}
                        {keys.length > 1 && (
                          <span className="session-group-count">
                            {keys.length}
                          </span>
                        )}
                      </button>
                    )}
                    <button
                      className="close-tab"
                      aria-label={
                        keys.length > 1
                          ? t("关闭 {name} 会话组", { name: session.title })
                          : t("关闭 {name}", { name: session.title })
                      }
                      onClick={() => closeSessions(keys)}
                    >
                      <X size={12} />
                    </button>
                  </div>
                );
              })}
            </div>
            <button
              className="icon-button new-connection-tab"
              aria-label={t("新建连接")}
              title={t("新建连接")}
              aria-haspopup="dialog"
              aria-expanded={connectDialogVisible}
              disabled={!ready || workspaceLocked}
              onClick={openConnectDialog}
            >
              <Plus size={17} />
            </button>
          </div>
          <div className="workspace-drag-space" data-tauri-drag-region />
          <div className="workspace-utilities">
            <span className="workspace-status">
              <span className="status-dot" />
              {runningCount > 0
                ? t("{count} 运行中", { count: runningCount })
                : t("本地")}
            </span>
            {page === "sessions" && commandTargets.length >= 2 && (
              <button
                type="button"
                className="icon-button terminal-broadcast-control"
                aria-label={t("广播命令")}
                title={t("广播命令")}
                aria-haspopup="dialog"
                aria-expanded={broadcastVisible}
                disabled={!ready || workspaceLocked || broadcastSending}
                onClick={() => {
                  if (currentGroup === undefined) return;
                  setBroadcast({
                    groupId: currentGroup.id,
                    directoryRevision: dataDirectoryRevision,
                  });
                }}
              >
                {broadcastSending ? (
                  <LighthouseLoader size={16} />
                ) : (
                  <RadioTower size={16} />
                )}
              </button>
            )}
            {terminalSidebarAvailable && (
              <button
                className="icon-button terminal-sidebar-control"
                disabled={!ready || workspaceLocked}
                aria-expanded={terminalSidebarOpen}
                aria-controls="terminal-tools-sidebar"
                onClick={() => {
                  if (terminalSidebarOpen) {
                    setTerminalSidebarOpen(false);
                    focusActiveTerminal();
                    return;
                  }
                  setTerminalSidebarOpen(true);
                  if (terminalSidebarTab === "search")
                    requestAnimationFrame(() =>
                      document
                        .querySelector<HTMLInputElement>(
                          "[data-terminal-search]",
                        )
                        ?.focus(),
                    );
                }}
                aria-label={t("终端工具")}
                title={t("终端工具")}
              >
                {terminalSidebarOpen ? (
                  <PanelRightClose size={16} />
                ) : (
                  <PanelRightOpen size={16} />
                )}
              </button>
            )}
          </div>
        </header>
        <h1 className="sr-only">{t(pageTitles[page])}</h1>
        <div className="app-body">
          {homeActive && (
            <aside className="sidebar">
              <div className="nav-label">{t("连接")}</div>
              <nav aria-label={t("主导航")}>
                <button
                  className={`nav-item ${page === "hosts" ? "active" : ""}`}
                  aria-current={page === "hosts" ? "page" : undefined}
                  onClick={() => {
                    nav("hosts");
                    setGroup(null);
                  }}
                >
                  <Server size={18} />
                  {t("主机")}
                  <span className="nav-count">
                    {workspaceLocked ? (
                      <LockKeyhole size={11} />
                    ) : (
                      connections.length
                    )}
                  </span>
                </button>
                <button className="nav-item" onClick={() => nav("transfer")}>
                  <Folder size={18} />
                  {t("文件传输")}
                </button>
                <button
                  className={`nav-item ${page === "keys" ? "active" : ""}`}
                  aria-current={page === "keys" ? "page" : undefined}
                  onClick={() => nav("keys")}
                >
                  <FileKey2 size={18} />
                  {t("凭据库")}
                </button>
                <button
                  className={`nav-item ${page === "tunnels" ? "active" : ""}`}
                  aria-current={page === "tunnels" ? "page" : undefined}
                  onClick={() => nav("tunnels")}
                >
                  <Unplug size={18} />
                  {t("端口转发")}
                </button>
                <button
                  className={`nav-item ${page === "snippets" ? "active" : ""}`}
                  aria-current={page === "snippets" ? "page" : undefined}
                  onClick={() => nav("snippets")}
                >
                  <Code2 size={18} />
                  {t("命令片段")}
                </button>
                <button
                  className={`nav-item ${page === "knownHosts" ? "active" : ""}`}
                  aria-current={page === "knownHosts" ? "page" : undefined}
                  onClick={() => nav("knownHosts")}
                >
                  <Fingerprint size={18} />
                  {t("已知主机")}
                </button>
                <button
                  className={`nav-item ${page === "logs" ? "active" : ""}`}
                  aria-current={page === "logs" ? "page" : undefined}
                  onClick={() => nav("logs")}
                >
                  <History size={18} />
                  {t("日志")}
                </button>
                <button
                  className={`nav-item ${page === "health" ? "active" : ""}`}
                  aria-current={page === "health" ? "page" : undefined}
                  onClick={() => nav("health")}
                >
                  <Activity size={18} />
                  {t("健康扫描")}
                </button>
              </nav>
              <div className="sidebar-bottom">
                <button
                  className={`nav-item ${appearanceSettingsOpen ? "active" : ""}`}
                  disabled={!ready || saving || unlocking}
                  aria-expanded={appearanceSettingsOpen}
                  aria-haspopup="dialog"
                  onClick={() => {
                    setAppearanceSettingsOpen(true);
                  }}
                >
                  <Palette size={18} />
                  {t("外观与语言")}
                </button>
                <button
                  className="nav-item"
                  disabled={!ready || saving || unlocking}
                  onClick={() => {
                    setAppearanceSettingsOpen(false);
                    nav("settings");
                  }}
                >
                  <Settings2 size={18} />
                  {t("系统设置")}
                </button>
                <button className="nav-item" onClick={() => nav("vault")}>
                  <Cloud size={18} />
                  {t("云端同步")}
                  <ChevronRight size={14} className="nav-end" />
                </button>
                <button className="nav-item" onClick={() => nav("about")}>
                  <CircleHelp size={18} />
                  {t("关于与隐私")}
                </button>
                <div className="local-badge">
                  <ShieldCheck size={17} />
                  <div>
                    <strong>
                      {workspaceLocked
                        ? t("本地工作区已锁定")
                        : t("本地工作空间")}
                    </strong>
                    <span>
                      {workspaceLocked
                        ? t("按需解锁 · 启动不访问系统钥匙串")
                        : t("{count} 台主机 · 加密存储", {
                            count: workspace.hosts.length,
                          })}
                    </span>
                  </div>
                  <span className="status-dot" />
                </div>
              </div>
            </aside>
          )}
          <div className="main-shell">
            {!desktop && (
              <div className="preview-banner">
                {t(
                  "浏览器界面预览 · SSH、加密存储与文件操作在桌面应用中运行。",
                )}
              </div>
            )}

            {!ready ? (
              <div className="loading-screen">
                <LighthouseLoader size={25} />
                <p>{t("正在检查本地工作区…")}</p>
              </div>
            ) : (
              <>
                <div className="workspace-content">
                  <main
                    className={`main-content ${page === "transfer" ? "transfer-content" : ""} ${homeActive && page !== "hosts" ? "library-page-content" : ""} ${page === "hosts" ? "home-content" : ""} ${page === "sessions" && sessions.length > 0 ? "terminal-page-active" : ""}`}
                  >
                    {page === "hosts" && (
                      <>
                        <form
                          className="quick-connect-bar"
                          onSubmit={(event) => {
                            event.preventDefault();
                            connect(query);
                          }}
                        >
                          <Search size={16} />
                          <input
                            ref={search}
                            value={query}
                            onChange={(event) => setQuery(event.target.value)}
                            placeholder={
                              workspaceLocked
                                ? t(
                                    "输入 user@host:port 建立临时连接，无需解锁",
                                  )
                                : t("搜索主机，或输入 user@host:port 快速连接")
                            }
                            aria-label={t("搜索或快速连接")}
                            spellCheck={false}
                            autoCapitalize="none"
                          />
                          <kbd>{commandKey} K</kbd>
                          <button
                            className="button primary"
                            disabled={!ready || !query.trim()}
                          >
                            {t("连接")}
                          </button>
                        </form>
                        <>
                          <div className="host-toolbar">
                            <div
                              className="import-menu-wrap host-create-split"
                              ref={hostActions}
                            >
                              <button
                                type="button"
                                className="button secondary"
                                onClick={() => {
                                  setMenuOpen(false);
                                  openNewHost();
                                }}
                                disabled={!!startupError}
                              >
                                <Plus size={15} />
                                {t("新建主机")}
                              </button>
                              <button
                                ref={importMenuButton}
                                type="button"
                                className="button secondary host-import-trigger"
                                aria-label={t("导入 / 导出")}
                                title={t("导入 / 导出")}
                                aria-haspopup="menu"
                                aria-expanded={menuOpen}
                                aria-controls="host-transfer-menu"
                                onClick={() =>
                                  setMenuOpen((current) => !current)
                                }
                                onKeyDown={(event) => {
                                  if (event.key !== "ArrowDown") return;
                                  event.preventDefault();
                                  setMenuOpen(true);
                                }}
                              >
                                <ChevronDown size={13} />
                              </button>
                              {menuOpen && (
                                <div
                                  id="host-transfer-menu"
                                  className="dropdown-menu"
                                  role="menu"
                                  aria-label={t("导入 / 导出")}
                                  onKeyDown={(event) => {
                                    event.stopPropagation();
                                    if (event.key === "Escape") {
                                      event.preventDefault();
                                      setMenuOpen(false);
                                      importMenuButton.current!.focus();
                                      return;
                                    }
                                    if (event.key === "Tab") {
                                      setMenuOpen(false);
                                      importMenuButton.current!.focus();
                                      return;
                                    }
                                    if (
                                      ![
                                        "ArrowDown",
                                        "ArrowUp",
                                        "Home",
                                        "End",
                                      ].includes(event.key)
                                    )
                                      return;
                                    event.preventDefault();
                                    const items = [
                                      ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
                                        "button",
                                      ),
                                    ];
                                    const current = items.indexOf(
                                      document.activeElement as HTMLButtonElement,
                                    );
                                    const next =
                                      event.key === "Home"
                                        ? 0
                                        : event.key === "End"
                                          ? items.length - 1
                                          : (current +
                                              (event.key === "ArrowDown"
                                                ? 1
                                                : -1) +
                                              items.length) %
                                            items.length;
                                    items[next].focus();
                                  }}
                                >
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={beginSSHImport}
                                  >
                                    <Terminal size={15} />
                                    {t("导入 OpenSSH 配置")}
                                  </button>
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={beginBackupImport}
                                  >
                                    <ArrowDownToLine size={15} />
                                    {t("导入")}
                                  </button>
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={() => {
                                      setTransferDialog("export");
                                      setMenuOpen(false);
                                    }}
                                  >
                                    <ArrowUpFromLine size={15} />
                                    {t("导出")}
                                  </button>
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={() => {
                                      setTransferDialog("export-hosts");
                                      setMenuOpen(false);
                                    }}
                                  >
                                    <ArrowUpFromLine size={15} />
                                    {t("仅导出主机（不含凭据）")}
                                  </button>
                                </div>
                              )}
                            </div>

                            <button
                              className="button toolbar-plain"
                              onClick={openLocalTerminal}
                            >
                              <Terminal size={15} />
                              {t("终端")}
                            </button>
                            <button
                              className="button toolbar-plain"
                              onClick={() => openSerialEditor()}
                              disabled={workspaceLocked || saving || unlocking}
                            >
                              <Cable size={15} />
                              {t("串口")}
                            </button>
                            <button
                              className="button toolbar-plain"
                              onClick={() => nav("transfer")}
                            >
                              <Folder size={15} />
                              {t("文件传输")}
                            </button>
                            {groupTransferHostIds.length > 0 && (
                              <button
                                type="button"
                                className="button toolbar-plain"
                                disabled={!canOpenDeviceTransfer}
                                onClick={() =>
                                  openDeviceTransfer(groupTransferHostIds)
                                }
                              >
                                <QrCode size={15} />
                                {t("扫码传到手机")}
                              </button>
                            )}
                            <div className="host-display-controls">
                              <ConnectionSortMenu
                                field={sortField}
                                onChange={setSortField}
                              />
                              <button
                                className="host-sort-direction"
                                aria-label={sortDirectionLabel}
                                title={sortDirectionLabel}
                                onClick={() =>
                                  setSortDirection((current) =>
                                    current === "asc" ? "desc" : "asc",
                                  )
                                }
                              >
                                {sortDirection === "asc" ? (
                                  <ArrowUpNarrowWide size={14} />
                                ) : (
                                  <ArrowDownWideNarrow size={14} />
                                )}
                                {sortDirectionLabel}
                              </button>
                              <div className="view-switch">
                                <button
                                  aria-label={t("卡片视图")}
                                  aria-pressed={view === "grid"}
                                  onClick={() => setView("grid")}
                                >
                                  <LayoutGrid size={16} />
                                </button>
                                <button
                                  aria-label={t("列表视图")}
                                  aria-pressed={view === "list"}
                                  onClick={() => setView("list")}
                                >
                                  <List size={18} />
                                </button>
                              </div>
                            </div>
                          </div>
                          <div
                            className="host-selection-area"
                            ref={hostSelection.areaRef}
                            {...hostSelection.areaProps}
                          >
                            {group === null &&
                              (query === "" || visibleGroups.length > 0) && (
                                <section
                                  className="host-group-section"
                                  aria-label={t("分组")}
                                >
                                  <div className="host-list-heading">
                                    <span>{t("分组")}</span>
                                    <span>{visibleGroups.length}</span>
                                    <button
                                      type="button"
                                      className="icon-button"
                                      aria-label={t("创建分组")}
                                      disabled={
                                        workspaceLocked || saving || unlocking
                                      }
                                      onClick={() => openGroupEditor()}
                                    >
                                      <Plus size={14} />
                                    </button>
                                  </div>
                                  {visibleGroups.length > 0 ? (
                                    <HostGroupCards
                                      groups={visibleGroups}
                                      metadata={workspace.groups ?? []}
                                      counts={groupCounts}
                                      view={view}
                                      disabled={
                                        workspaceLocked || saving || unlocking
                                      }
                                      onOpen={(name) => {
                                        setGroup(name);
                                        setQuery("");
                                      }}
                                      onEdit={openGroupEditor}
                                    />
                                  ) : (
                                    <p className="host-groups-empty">
                                      {t("暂无分组")}
                                    </p>
                                  )}
                                </section>
                              )}
                            <div className="host-list-heading host-folder-heading">
                              {group !== null && (
                                <>
                                  <button
                                    type="button"
                                    onClick={() => {
                                      setGroup(null);
                                      setQuery("");
                                    }}
                                  >
                                    {t("全部主机")}
                                  </button>
                                  <ChevronRight size={13} aria-hidden="true" />
                                </>
                              )}
                              <span>
                                {group !== null ? group : t("全部主机")}
                              </span>
                              <span className="host-list-count">
                                {filtered.length}
                              </span>
                              {hostSelection.selectedIds.size > 0 && (
                                <span
                                  className="host-selection-count"
                                  role="status"
                                >
                                  {t("已选择 {count} 个连接", {
                                    count: hostSelection.selectedIds.size,
                                  })}
                                </span>
                              )}
                              {availableHostKinds.size > 0 && (
                                <div
                                  className="host-protocol-filter"
                                  role="group"
                                  aria-label={t("连接方式")}
                                >
                                  {hostListOptions.map(([kind, label]) =>
                                    (kind === "all" || availableHostKinds.has(kind)) && (
                                      <button
                                        key={kind}
                                        type="button"
                                        aria-pressed={activeHostListFilter === kind}
                                        onClick={() => setHostListFilter(kind)}
                                      >
                                        {label}
                                      </button>
                                    ),
                                  )}
                                </div>
                              )}
                            </div>
                            {connections.length === 0 &&
                            !query &&
                            group === null ? (
                              <div className="empty-state hosts-empty">
                                <Server size={36} strokeWidth={1.2} />
                                <h2>{t("尚未添加主机")}</h2>
                                <p>
                                  {t(
                                    "添加 SSH 连接，或导入已有的 OpenSSH 配置。",
                                  )}
                                </p>
                                <div className="heading-actions">
                                  <button
                                    className="button primary"
                                    onClick={() => openNewHost()}
                                  >
                                    <Plus size={15} />
                                    {t("添加主机")}
                                  </button>
                                  <button
                                    className="button secondary"
                                    onClick={beginSSHImport}
                                  >
                                    <ArrowDownToLine size={15} />
                                    {t("导入配置")}
                                  </button>
                                </div>
                              </div>
                            ) : filtered.length === 0 ? (
                              <div className="empty-state">
                                {emptyHostGroup ? (
                                  <Folder size={32} />
                                ) : (
                                  <Search size={32} />
                                )}
                                <h3>
                                  {emptyHostGroup
                                    ? t("分组内还没有连接")
                                    : t("没有找到匹配的主机")}
                                </h3>
                                <p>
                                  {emptyHostGroup
                                    ? t(
                                        "新建主机或本地终端，会自动加入当前分组。",
                                      )
                                    : t("试试其他名称、地址或标签。")}
                                </p>
                                <button
                                  className="button secondary"
                                  onClick={() => {
                                    setQuery("");
                                    setGroup(null);
                                    setHostListFilter("all");
                                  }}
                                >
                                  {t("清除筛选")}
                                </button>
                              </div>
                            ) : (
                              <div className={`hosts-container ${view}`}>
                                {filtered.map((host) =>
                                  "root" in host ? (
                                    <SavedWorkspaceCard
                                      key={host.id}
                                      profile={host}
                                      marked={hostSelection.selectedIds.has(
                                        host.id,
                                      )}
                                      selected={
                                        workspaceEditor?.profile.id === host.id
                                      }
                                      disabled={
                                        workspaceLocked || saving || unlocking
                                      }
                                      onOpen={() => openSavedWorkspace(host)}
                                      onEdit={() => editSavedWorkspace(host)}
                                      onDuplicate={() =>
                                        editSavedWorkspace(
                                          {
                                            ...host,
                                            id: crypto.randomUUID(),
                                            name: t("{name} 副本", {
                                              name: host.name,
                                            }),
                                          },
                                          false,
                                        )
                                      }
                                      onDelete={() =>
                                        void saveWorkspace({
                                          ...workspaceRef.current,
                                          savedWorkspaces: (
                                            workspaceRef.current
                                              .savedWorkspaces ?? []
                                          ).filter(
                                            (item) => item.id !== host.id,
                                          ),
                                        })
                                          .then(() =>
                                            setWorkspaceEditor((current) =>
                                              current?.profile.id === host.id
                                                ? null
                                                : current,
                                            ),
                                          )
                                          .catch((error) =>
                                            notify(String(error), true),
                                          )
                                      }
                                    />
                                  ) : "hostname" in host ? (
                                    <HostCard
                                      key={host.id}
                                      host={host}
                                      marked={hostSelection.selectedIds.has(
                                        host.id,
                                      )}
                                      selected={editor?.id === host.id}
                                      onConnect={() => startHost(host)}
                                      onSFTP={() =>
                                        openHostFileTransfer(host.id)
                                      }
                                      canSendToPhone={canOpenDeviceTransfer}
                                      onSendToPhone={() =>
                                        openDeviceTransfer([host.id])
                                      }
                                      onSendToProfile={
                                        canSendToProfile
                                          ? () =>
                                              openProfileSend({
                                                hostIds: [host.id],
                                                snippetIds: [],
                                              })
                                          : undefined
                                      }
                                      onEdit={() => openHostEditor(host)}
                                      canDuplicate={
                                        ready &&
                                        !workspaceLocked &&
                                        !saving &&
                                        !unlocking
                                      }
                                      onDuplicate={() => duplicateHost(host)}
                                      onCopy={() => {
                                        void navigator.clipboard
                                          .writeText(
                                            host.username === ""
                                              ? host.hostname
                                              : `${host.username}@${host.hostname}`,
                                          )
                                          .then(() =>
                                            notify(t("主机地址已复制")),
                                          )
                                          .catch((error) =>
                                            notify(String(error), true),
                                          );
                                      }}
                                      onDelete={() => {
                                        void saveWorkspace({
                                          ...workspace,
                                          hosts: workspace.hosts.filter(
                                            (item) => item.id !== host.id,
                                          ),
                                          tunnels: workspace.tunnels.filter(
                                            (item) => item.hostId !== host.id,
                                          ),
                                        })
                                          .then(() => {
                                            setEditor((current) =>
                                              current?.id === host.id
                                                ? null
                                                : current,
                                            );
                                            notify(
                                              t("已移除主机 {name}", {
                                                name: host.name,
                                              }),
                                            );
                                          })
                                          .catch((error) =>
                                            notify(String(error), true),
                                          );
                                      }}
                                    />
                                  ) : "workingDirectory" in host ? (
                                    <LocalTerminalCard
                                      key={host.id}
                                      profile={host}
                                      marked={hostSelection.selectedIds.has(
                                        host.id,
                                      )}
                                      selected={localEditor?.id === host.id}
                                      onOpen={() =>
                                        start(
                                          { kind: "local", profile: host },
                                          host.name,
                                        )
                                      }
                                      onEdit={() => openLocalEditor(host)}
                                      onDelete={() =>
                                        void saveWorkspace({
                                          ...workspace,
                                          localTerminals: localTerminals.filter(
                                            (item) => item.id !== host.id,
                                          ),
                                        })
                                          .then(() =>
                                            setLocalEditor((current) =>
                                              current?.id === host.id
                                                ? null
                                                : current,
                                            ),
                                          )
                                          .catch((error) =>
                                            notify(String(error), true),
                                          )
                                      }
                                    />
                                  ) : (
                                    <SerialConnectionCard
                                      key={host.id}
                                      profile={host}
                                      marked={hostSelection.selectedIds.has(
                                        host.id,
                                      )}
                                      selected={serialEditor?.id === host.id}
                                      disabled={
                                        workspaceLocked || saving || unlocking
                                      }
                                      onOpen={() =>
                                        start(
                                          { kind: "serial", profile: host },
                                          host.name,
                                        )
                                      }
                                      onEdit={() => openSerialEditor(host)}
                                      onDuplicate={() =>
                                        openSerialEditor({
                                          ...host,
                                          id: crypto.randomUUID(),
                                          name: t("{name} 副本", {
                                            name: host.name,
                                          }),
                                        })
                                      }
                                      onDelete={() =>
                                        void saveWorkspace({
                                          ...workspace,
                                          serialConnections:
                                            serialConnections.filter(
                                              (item) => item.id !== host.id,
                                            ),
                                        })
                                          .then(() =>
                                            setSerialEditor((current) =>
                                              current?.id === host.id
                                                ? null
                                                : current,
                                            ),
                                          )
                                          .catch((error) =>
                                            notify(String(error), true),
                                          )
                                      }
                                    />
                                  ),
                                )}
                                {hostSelection.dragPreview}
                              </div>
                            )}
                            {hostSelection.overlay}
                          </div>
                        </>
                      </>
                    )}
                    {fileTransferVisited && (
                      <section
                        className="tool-pane"
                        hidden={page !== "transfer"}
                        aria-label={t("文件传输")}
                      >
                        <FileTransferView
                          hosts={sshHosts}
                          active={!workspaceLocked && page === "transfer"}
                          directoryRevision={dataDirectoryRevision}
                          requestedHostId={fileTransferHostId}
                          onHostRequestHandled={(id) =>
                            setFileTransferHostId((current) =>
                              current === id ? null : current,
                            )
                          }
                          notify={(text) => notify(text, true)}
                          onConnected={(host) =>
                            recordConnectionUse(
                              { kind: "ssh", host },
                              dataDirectoryRevision,
                            )
                          }
                          onHostSystem={(host, icon) =>
                            recordHostSystem(host, dataDirectoryRevision, icon)
                          }
                        />
                      </section>
                    )}
                    {openedHomePages.includes("keys") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "keys"}
                        aria-label={t("凭据库")}
                      >
                        <CredentialsView
                          key={dataDirectoryRevision}
                          active={!workspaceLocked && page === "keys"}
                          onBeginEdit={() => setEditor(null)}
                          credentials={credentials}
                          loading={
                            desktop &&
                            (credentialsLoading ||
                              (!credentialsLoaded.current &&
                                credentialError === ""))
                          }
                          loadError={credentialError}
                          onRetry={() =>
                            void loadCredentials().catch((error) =>
                              notify(String(error), true),
                            )
                          }
                          hosts={workspace.hosts}
                          onEditHost={openHostEditor}
                          onSave={saveCredential}
                          onDelete={async (id) => {
                            if (saveInFlight.current)
                              throw new Error(
                                t("正在保存本地数据，请稍后再试。"),
                              );
                            saveInFlight.current = true;
                            setSaving(true);
                            try {
                              const records = await invoke<Credential[]>(
                                "delete_credential",
                                { id },
                              );
                              credentialsRef.current = records;
                              setCredentials(records);
                              credentialsLoaded.current = true;
                              setCredentialError("");
                              notify(t("凭据已删除"));
                            } finally {
                              saveInFlight.current = false;
                              setSaving(false);
                            }
                          }}
                        />
                      </section>
                    )}
                    {openedHomePages.includes("knownHosts") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "knownHosts"}
                        aria-label={t("已知主机")}
                      >
                        <KnownHostsView
                          key={dataDirectoryRevision}
                          active={!workspaceLocked && page === "knownHosts"}
                          desktop={desktop}
                        />
                      </section>
                    )}
                    {openedHomePages.includes("logs") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "logs"}
                        aria-label={t("日志")}
                      >
                        <ConnectionLogsView
                          key={dataDirectoryRevision}
                          active={!workspaceLocked && page === "logs"}
                          desktop={desktop}
                          hosts={sshHosts}
                          canConnect={
                            ready &&
                            !saving &&
                            !unlocking &&
                            !storageSettingsOpen &&
                            !appearanceSettingsOpen
                          }
                          onConnect={(id) => {
                            if (
                              page !== "logs" ||
                              !ready ||
                              workspaceLocked ||
                              saveInFlight.current ||
                              unlockInFlight.current ||
                              dataDirectoryRevision !==
                                dataDirectoryRevisionRef.current
                            )
                              return;
                            const host = workspaceRef.current.hosts.find(
                              (item) => item.id === id && (item.protocol ?? "ssh") === "ssh",
                            );
                            if (host === undefined) {
                              notify(t("主机已被删除，请重新选择。"), true);
                              return;
                            }
                            start(
                              { kind: "ssh", host },
                              host.name,
                              undefined,
                              dataDirectoryRevision,
                            );
                          }}
                        />
                      </section>
                    )}
                    {openedHomePages.includes("health") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "health"}
                        aria-label={t("健康扫描")}
                      >
                        <HealthScansView
                          key={dataDirectoryRevision}
                          workspace={workspace}
                          desktop={desktop}
                          directoryRevision={dataDirectoryRevision}
                          active={
                            !workspaceLocked &&
                            page === "health" &&
                            !storageSettingsOpen &&
                            !appearanceSettingsOpen
                          }
                          onSave={saveWorkspace}
                          onError={(message) => notify(message, true)}
                          onNotice={(message) => notify(message)}
                          preselectedHostIds={healthPreselection}
                          onConsumePreselection={() =>
                            setHealthPreselection(undefined)
                          }
                        />
                      </section>
                    )}
                    {openedHomePages.includes("snippets") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "snippets"}
                        aria-label={t("命令片段")}
                      >
                        <SnippetsView
                          key={dataDirectoryRevision}
                          active={!workspaceLocked && page === "snippets"}
                          workspace={workspace}
                          onSave={saveWorkspace}
                          canRun={
                            desktop &&
                            ready &&
                            !workspaceLocked &&
                            !saving &&
                            !unlocking &&
                            snippetRunKey === null
                          }
                          onRun={runLibrarySnippet}
                          onSend={
                            canSendToProfile
                              ? (id) =>
                                  openProfileSend({
                                    hostIds: [],
                                    snippetIds: [id],
                                  })
                              : undefined
                          }
                        />
                      </section>
                    )}
                    {openedHomePages.includes("tunnels") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "tunnels"}
                        aria-label={t("端口转发")}
                      >
                        <TunnelsView
                          key={dataDirectoryRevision}
                          active={!workspaceLocked && page === "tunnels"}
                          workspace={workspace}
                          onSave={saveWorkspace}
                          onStart={start}
                        />
                      </section>
                    )}
                    {toolTabs.includes("vault") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "vault"}
                        aria-label={t("云端同步")}
                      >
                        <CloudSyncView
                          key={dataDirectoryRevision}
                          workspace={workspace}
                          desktop={desktop}
                          available={!workspaceLocked}
                          active={page === "vault"}
                          onOpenSettings={() => nav("settings")}
                          onEnabledChange={(enabled) => {
                            if (
                              dataDirectoryRevision !==
                              dataDirectoryRevisionRef.current
                            ) return;
                            cloudSyncEnabledRef.current = enabled;
                            if (!enabled)
                              setPendingImport((pending) =>
                                pending?.cloud ? null : pending,
                              );
                          }}
                          onSaveConfig={async (config, expectedDirectory) => {
                            if (saveInFlight.current || unlockInFlight.current)
                              throw new Error(
                                t("正在保存本地数据，请稍后再试。"),
                              );
                            saveInFlight.current = true;
                            setSaving(true);
                            try {
                              await invoke("save_vault_config", {
                                config,
                                expectedDirectory,
                              });
                            } finally {
                              saveInFlight.current = false;
                              setSaving(false);
                            }
                          }}
                          notify={(text) => notify(text)}
                          onImport={(next, source, onAccepted) => {
                            if (
                              dataDirectoryRevision !==
                              dataDirectoryRevisionRef.current
                            ) {
                              notify(
                                t("数据目录已切换，请在当前目录重新读取快照。"),
                                true,
                              );
                              return;
                            }
                            if (workspaceLocked) {
                              notify(
                                t("请先解锁本地工作区，再应用远程快照。"),
                                true,
                              );
                              return;
                            }
                            if (!cloudSyncEnabledRef.current) return;
                            setPendingImport({
                              workspace: next,
                              source,
                              onAccepted,
                              warnings: [],
                              cloud: true,
                            });
                          }}
                        />
                      </section>
                    )}
                    {storageSettingsOpen && (
                      <StorageSettings
                        key={dataDirectoryRevision}
                        desktop={desktop}
                        workspaceLocked={workspaceLocked}
                        unlocking={unlocking}
                        unlockError={startupError}
                        saving={saving}
                        mouseHighlight={mouseHighlight}
                        mouseHighlightSaving={mouseHighlightSaving}
                        mouseHighlightSupported={desktop && isMac}
                        onMouseHighlightChange={saveMouseHighlight}
                        onMouseHighlightError={(error) => notify(String(error), true)}
                        credentialStorage={credentialStorage}
                        profileName={activeProfile?.name}
                        legacyDirectory={legacyDirectory}
                        onRecoverLegacy={recoverLegacy}
                        onCredentialStorageChange={changeCredentialStorage}
                        onUnlock={() =>
                          void (workspaceChecked
                            ? unlockWorkspace()
                            : checkWorkspace())
                        }
                        onSave={changeDataDirectory}
                        onOpenDirectory={openDataDirectory}
                      />
                    )}
                    {toolTabs.includes("about") && (
                      <section
                        className="tool-pane"
                        hidden={page !== "about"}
                        aria-label={t("关于与隐私")}
                      >
                        <AboutView
                          workspaceLocked={workspaceLocked}
                          onBackup={() => setTransferDialog("export")}
                        />
                      </section>
                    )}
                    {page === "sessions" && sessions.length === 0 && (
                      <div className="empty-state session-empty">
                        <span className="tile-icon">
                          <Terminal size={30} />
                        </span>
                        <h2>{t("下一段连接，从这里开始。")}</h2>
                        <p>
                          {t("从主机列表连接远程服务器，或打开一个本地终端。")}
                        </p>
                        <div className="heading-actions">
                          <button
                            className="button secondary"
                            onClick={() => nav("hosts")}
                          >
                            <Server size={16} />
                            {t("选择主机")}
                          </button>
                          <button
                            className="button primary"
                            onClick={openLocalTerminal}
                          >
                            <Terminal size={16} />
                            {t("本地终端")}
                          </button>
                        </div>
                      </div>
                    )}
                  </main>
                  {workspaceEditor !== null && (
                    <SavedWorkspaceEditor
                      key={workspaceEditor.profile.id}
                      profile={workspaceEditor.profile}
                      editing={workspaceEditor.editing}
                      groups={groups}
                      temporaryCount={
                        workspaceEditor.hosts.length +
                        workspaceEditor.localTerminals.length +
                        workspaceEditor.serialConnections.length
                      }
                      active={
                        !workspaceLocked &&
                        page === workspaceEditor.page &&
                        !storageSettingsOpen &&
                        !appearanceSettingsOpen
                      }
                      onSave={saveSplitWorkspace}
                      onClose={() => {
                        setWorkspaceEditor(null);
                        focusActiveTerminal();
                      }}
                    />
                  )}
                  {groupEditor !== null && (
                    <GroupEditor
                      key={
                        originalGroupName === null
                          ? "new-group"
                          : originalGroupName
                      }
                      group={groupEditor}
                      editing={originalGroupName !== null}
                      active={!workspaceLocked && page === "hosts"}
                      onSave={saveGroup}
                      onDelete={
                        originalGroupName === null
                          ? undefined
                          : async () => {
                              if (!groups.includes(originalGroupName))
                                throw new Error(
                                  t("这个分组已被删除，请重新创建。"),
                                );
                              await saveWorkspace(
                                removeHostGroup(workspace, originalGroupName),
                              );
                              if (group === originalGroupName) setGroup(null);
                            }
                      }
                      onClose={() => setGroupEditor(null)}
                    />
                  )}
                  {serialEditor !== null && (
                    <SerialConnectionEditor
                      customThemes={customThemes}
                      key={serialEditor.id}
                      profile={serialEditor}
                      editing={editingSerialExisting}
                      groups={groups}
                      active={
                        !workspaceLocked &&
                        page === "hosts" &&
                        !storageSettingsOpen &&
                        !appearanceSettingsOpen
                      }
                      onSave={saveSerialProfile}
                      onClose={() => setSerialEditor(null)}
                    />
                  )}
                  {localEditor !== null && (
                    <LocalTerminalEditor
                      customThemes={customThemes}
                      key={localEditor.id}
                      profile={localEditor}
                      editing={editingLocalExisting}
                      groups={groups}
                      readWorkingDirectory={
                        localEditorSessionKey === null
                          ? undefined
                          : readLocalWorkingDirectory
                      }
                      active={
                        !workspaceLocked &&
                        page === localEditorPage &&
                        !storageSettingsOpen &&
                        !appearanceSettingsOpen
                      }
                      onSave={saveLocalProfile}
                      onOpen={
                        localEditorPage === "hosts"
                          ? async (profile) => {
                              if (
                                !start({ kind: "local", profile }, profile.name)
                              )
                                throw new Error(
                                  t("请在 Termfaro 桌面应用中打开本地终端。"),
                                );
                            }
                          : undefined
                      }
                      onClose={() => {
                        setLocalEditor(null);
                        focusActiveTerminal();
                      }}
                    />
                  )}
                  {editor && !workspaceLocked && (
                    <HostEditor
                      editingExisting={editingExisting}
                      customThemes={customThemes}
                      key={editor.id}
                      active={page === "hosts" || page === "keys"}
                      host={editor}
                      credentials={credentials}
                      groups={groups}
                      onSaveCredential={saveCredential}
                      onClose={() =>
                        setEditor((current) =>
                          current?.id === editor.id ? null : current,
                        )
                      }
                      onSave={async (host) => {
                        if (
                          host.credentialId !== undefined &&
                          !credentialsRef.current.some(
                            (credential) => credential.id === host.credentialId,
                          )
                        )
                          throw new Error(
                            t("引用的凭据已被删除，请重新选择认证方式。"),
                          );
                        const currentWorkspace = workspaceRef.current;
                        const current = currentWorkspace.hosts.find(
                          (item) => item.id === host.id,
                        );
                        if (editingExisting && current === undefined)
                          throw new Error(
                            t("这台主机已被移除，请关闭编辑面板后重新选择。"),
                          );
                        const savedHost =
                          current === undefined
                            ? {
                                ...host,
                                createdAt: Date.now(),
                                lastUsedAt: undefined,
                              }
                            : {
                                ...host,
                                favorite: current.favorite,
                                createdAt: current.createdAt,
                                lastUsedAt: current.lastUsedAt,
                                detectedIcon: sameHostConnection(current, host)
                                  ? current.detectedIcon
                                  : undefined,
                              };
                        await saveWorkspace({
                          ...currentWorkspace,
                          hosts: editingExisting
                            ? currentWorkspace.hosts.map((item) =>
                                item.id === host.id ? savedHost : item,
                              )
                            : [...currentWorkspace.hosts, savedHost],
                        });
                        notify(
                          editingExisting ? t("主机已更新") : t("主机已添加"),
                        );
                      }}
                    />
                  )}
                  <TerminalWorkspace
                    ref={terminalWorkspace}
                    sessions={sessions}
                    layout={sessionLayout}
                    visible={
                      !workspaceLocked &&
                      page === "sessions" &&
                      sessions.length > 0
                    }
                    systemDark={systemDark}
                    terminalTheme={terminalTheme}
                    fontFamily={terminalFontFamily}
                    dropTarget={splitDrop}
                    broadcastKeys={
                      broadcastVisible
                        ? commandTargets.map((session) => session.key)
                        : []
                    }
                    canReconnect={canReconnectSession}
                    snippetRunKey={snippetRunKey}
                    attachments={sessionAttachments}
                    canCommitTransfer={(transferId, key) =>
                      canReceiveSessionReturn() &&
                      sessionReturns.current.get(transferId) === key &&
                      broadcastContext.current.sessions.some(
                        (session) =>
                          session.key === key &&
                          session.directoryRevision ===
                            dataDirectoryRevisionRef.current,
                      )
                    }
                    onTransferError={(transferId, message) =>
                      void abortSessionReturn(transferId, message)
                    }
                    onTransferCommitted={finishSessionReturn}
                    onReconnecting={(key) => {
                      const run = pendingSnippetRun.current;
                      if (run !== null && run.key === key && !run.dispatching)
                        finishSnippetRun(
                          run,
                          false,
                          new Error(t("片段或目标会话已变化，已取消运行。")),
                        );
                      setSessions((previous) =>
                        previous.map((item) =>
                          item.key === key
                            ? {
                                ...item,
                                status: "starting",
                                shellReady: false,
                                exitCode: undefined,
                              }
                            : item,
                        ),
                      );
                    }}
                    onFocusSession={(key) =>
                      commitLayout({ type: "focusSession", sessionKey: key })
                    }
                    onActivateSession={activateRestoredSession}
                    onResizeSplit={(splitId, ratio) =>
                      commitLayout({ type: "setRatio", splitId, ratio })
                    }
                    onClosePane={(key) => closeSessions([key])}
                    onUnlockSession={unlockSession}
                    onContextMenu={(key, x, y) =>
                      setSessionMenu({ key, scope: "pane", x, y })
                    }
                    onBeginPaneDrag={(key, event) =>
                      beginTerminalDrag(
                        { kind: "session", sessionKey: key },
                        event,
                      )
                    }
                    onReady={(key, controller) =>
                      controllers.current.set(key, controller)
                    }
                    onVncReady={(key, controller) =>
                      vncControllers.current.set(key, controller)
                    }
                    onSearchRequest={(key) => {
                      commitLayout({ type: "focusSession", sessionKey: key });
                      setTerminalSidebarTab("search");
                      setTerminalSidebarOpen(true);
                      requestAnimationFrame(() =>
                        document
                          .querySelector<HTMLInputElement>(
                            "[data-terminal-search]",
                          )
                          ?.focus(),
                      );
                    }}
                    onHistoryAvailable={(key) =>
                      setSessions((previous) =>
                        previous.map((session) =>
                          session.key === key
                            ? { ...session, historySupported: true }
                            : session,
                        ),
                      )
                    }
                    onCommand={(key, command) =>
                      setSessions((previous) =>
                        previous.map((session) =>
                          session.key === key
                            ? {
                                ...session,
                                history: [
                                  ...session.history.slice(-99),
                                  command,
                                ],
                              }
                            : session,
                        ),
                      )
                    }
                    onStarted={(key) => {
                      const session = sessions.find((item) => item.key === key);
                      if (session !== undefined && !sessionAttachments.has(key))
                        recordConnectionUse(
                          session.request,
                          session.directoryRevision,
                        );
                      setSessions((previous) =>
                        previous.map((item) =>
                          item.key === key
                            ? { ...item, status: "running" }
                            : item,
                        ),
                      );
                    }}
                    onShellReady={(key) =>
                      setSessions((previous) =>
                        previous.map((session) =>
                          session.key === key
                            ? { ...session, shellReady: true }
                            : session,
                        ),
                      )
                    }
                    onShellReadyError={(key, message) => {
                      setSessions((previous) =>
                        previous.map((session) =>
                          session.key === key
                            ? { ...session, shellReady: false }
                            : session,
                        ),
                      );
                      const run = pendingSnippetRun.current;
                      if (run !== null && run.key === key)
                        finishSnippetRun(run, false, new Error(message));
                      else notify(message, true);
                    }}
                    onLogError={(message) => notify(message, true)}
                    onExit={(key, code) =>
                      setSessions((previous) =>
                        previous.map((item) =>
                          item.key === key
                            ? {
                                ...item,
                                status: "exited",
                                shellReady: false,
                                exitCode: code,
                              }
                            : item,
                        ),
                      )
                    }
                    onError={(key, message) => {
                      setSessions((previous) =>
                        previous.map((item) =>
                          item.key === key
                            ? { ...item, status: "error", shellReady: false }
                            : item,
                        ),
                      );
                      const run = pendingSnippetRun.current;
                      if (run !== null && run.key === key && !run.dispatching)
                        finishSnippetRun(run, false, new Error(message));
                      else notify(message, true);
                    }}
                    onLinkError={(message) => notify(message, true)}
                    onInputError={(message) => notify(message, true)}
                  />
                </div>
              </>
            )}
          </div>
        </div>
        {connectDialogOpen && (
          <Modal
            open={connectDialogVisible}
            labelledBy="quick-connect-title"
            onClose={closeConnectDialog}
          >
            <div className="modal quick-connect-dialog">
              <header className="quick-connect-heading">
                <h2 id="quick-connect-title">{t("新连接")}</h2>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={t("关闭")}
                  onClick={closeConnectDialog}
                >
                  <X size={16} />
                </button>
              </header>
              <QuickConnectView
                hosts={workspace.hosts}
                value={connectInput}
                onChange={setConnectInput}
                onConnect={() => connect(connectInput, true)}
                onHost={(host) => {
                  if (startHost(host))
                    closeConnectDialog();
                }}
                onLocal={() => {
                  if (openLocalTerminal()) closeConnectDialog();
                }}
                onNewHost={() => {
                  closeConnectDialog();
                  nav("hosts");
                  openNewHost();
                }}
                disabled={!ready || workspaceLocked}
              />
            </div>
          </Modal>
        )}
        {snippetRunTarget !== null && snippetRunSelection !== undefined && (
          <SnippetRunDialog
            key={`${snippetRunTarget.directoryRevision}:${snippetRunTarget.id}`}
            active={
              !workspaceLocked &&
              !storageSettingsOpen &&
              !appearanceSettingsOpen
            }
            snippet={snippetRunSelection}
            hosts={sshHosts}
            busy={snippetRunKey !== null}
            onRun={(hostId) =>
              runSnippetOnHost(
                snippetRunTarget.id,
                hostId,
                snippetRunTarget.directoryRevision,
              )
            }
            onClose={() => setSnippetRunTarget(null)}
          />
        )}
        {snippetEditor !== null && (
          <SnippetEditor
            key={`${snippetEditor.directoryRevision}:${snippetEditor.snippet.id}`}
            snippet={snippetEditor.snippet}
            editing={false}
            hosts={sshHosts}
            groups={[
              ...new Set(workspace.snippets.map((snippet) => snippet.group)),
            ].filter((group) => group !== "")}
            active={
              !workspaceLocked &&
              page === snippetEditor.page &&
              !storageSettingsOpen &&
              !appearanceSettingsOpen
            }
            onSave={saveSidebarSnippet}
            onClose={() => {
              setSnippetEditor(null);
              focusActiveTerminal();
            }}
          />
        )}
        {broadcastVisible && (
          <BroadcastCommandPanel
            key={`${broadcast!.directoryRevision}:${broadcast!.groupId}`}
            active={broadcastVisible}
            sending={broadcastSending}
            targets={commandTargets}
            onSend={sendBroadcastCommand}
            onClose={() => {
              setBroadcast(null);
              focusActiveTerminal();
            }}
          />
        )}
        {terminalSidebarOpen &&
          terminalSidebarAvailable &&
          !workspaceLocked && (
            <div id="terminal-tools-sidebar" className="terminal-sidebar-slot">
              <TerminalSidebar
                customThemes={customThemes}
                key={terminalSidebarKey}
                grouped={terminalSearchKeys.length > 1}
                session={
                  page === "sessions" && focusedSession !== undefined
                    ? focusedSession
                    : null
                }
                snippets={workspace.snippets}
                snippetHostId={
                  page === "sessions" ? snippetSessionHostId : null
                }
                snippetsAvailable={snippetsAvailable}
                onNewSnippet={newSidebarSnippet}
                onInsertSnippet={(id, execute) => sendSnippet(id, execute)}
                history={
                  page === "sessions" && focusedSession !== undefined
                    ? focusedSession.history
                    : []
                }
                historySupported={
                  page === "sessions" &&
                  focusedSession !== undefined &&
                  focusedSession.historySupported
                }
                theme={sessionTheme(focusedSession, terminalTheme)}
                systemDark={systemDark}
                tab={terminalSidebarTab}
                onTabChange={setTerminalSidebarTab}
                searchHistory={
                  terminalSearchHistory.get(focusedSession.key) ?? []
                }
                onDeleteSearchHistory={(terms) =>
                  deleteTerminalSearchHistory(focusedSession.key, terms)
                }
                onSearch={searchTerminalGroup}
                onClearSearch={clearTerminalSearch}
                onInsert={async (command) => {
                  if (activeSession === null)
                    throw new Error(t("请先打开一个终端会话。"));
                  const controller = controllers.current.get(activeSession);
                  if (controller === undefined)
                    throw new Error(t("这个会话已关闭。"));
                  if (/[\x00-\x1f\x7f-\x9f]/.test(command))
                    throw new Error(
                      t("命令包含控制字符，请手动在终端中输入。"),
                    );
                  await controller.send(command);
                  controller.focus();
                }}
                onClearHistory={() =>
                  setSessions((previous) =>
                    previous.map((session) =>
                      session.key === activeSession
                        ? { ...session, history: [] }
                        : session,
                    ),
                  )
                }
                onTheme={(next) => {
                  setSessions((previous) =>
                    previous.map((session) =>
                      session.key === focusedSession.key
                        ? { ...session, theme: next }
                        : session,
                    ),
                  );
                }}
                onClose={() => {
                  setTerminalSidebarOpen(false);
                  focusActiveTerminal();
                }}
              />
            </div>
          )}
        {sessionMenu !== null &&
          menuSession !== undefined &&
          menuGroup !== undefined && (
            <SessionTabMenu
              x={sessionMenu.x}
              y={sessionMenu.y}
              title={menuSession.title}
              canDuplicate={
                menuSession.status !== "idle" &&
                ["ssh", "telnet", "vnc", "local", "sftp"].includes(menuSession.request.kind)
              }
              canReconnect={
                menuSession.status !== "starting" &&
                canReconnectSession(menuSession.key)
              }
              grouped={collectSessionKeys(menuGroup.root).length > 1}
              closeLabel={
                sessionMenu.scope === "group" &&
                collectSessionKeys(menuGroup.root).length > 1
                  ? t("关闭会话组")
                  : t("关闭会话")
              }
              onDuplicate={() => duplicateSession(menuSession.key)}
              onLock={
                desktop &&
                !workspaceLocked &&
                menuSession.status !== "idle" &&
                !menuSession.locked &&
                movingSession !== menuSession.key
                  ? () => void lockSession(menuSession.key)
                  : undefined
              }
              canOpenWindow={
                movingSession === null && canOpenSessionWindow(menuSession)
              }
              onOpenWindow={
                desktop &&
                page === "sessions" &&
                activeSession === menuSession.key &&
                ["ssh", "local", "serial", "telnet", "vnc"].includes(menuSession.request.kind)
                  ? () => void openSessionWindow(menuSession.key)
                  : undefined
              }
              onReconnect={
                menuSession.request.kind === "ssh" || menuSession.request.kind === "telnet"
                  ? () => void reconnectSession(menuSession.key)
                  : undefined
              }
              onSave={
                menuSession.request.kind === "local" &&
                menuSession.status !== "idle" &&
                ready &&
                !workspaceLocked &&
                !saving &&
                !unlocking
                  ? () => saveLocalSession(menuSession)
                  : undefined
              }
              onSaveWorkspace={
                menuGroup.root.type === "split" &&
                collectSessionKeys(menuGroup.root).every((key) =>
                  sessions.some((session) =>
                    session.key === key &&
                    session.request.kind !== "scp" &&
                    session.request.kind !== "tunnel"
                  ),
                ) &&
                ready &&
                !workspaceLocked &&
                !saving &&
                !unlocking
                  ? () => void captureSplitWorkspace(menuSession.key)
                  : undefined
              }
              onTheme={menuSession.request.kind === "vnc" ? undefined : () => {
                commitLayout({
                  type: "focusSession",
                  sessionKey: menuSession.key,
                });
                dispatchNavigation({ type: "navigate", page: "sessions" });
                setSessionMenu(null);
                setTerminalSidebarTab("theme");
                setTerminalSidebarOpen(true);
              }}
              onRename={() => {
                commitLayout({
                  type: "focusSession",
                  sessionKey: menuSession.key,
                });
                dispatchNavigation({ type: "navigate", page: "sessions" });
                setSessionMenu(null);
                setRenameSession({
                  key: menuSession.key,
                  title: menuSession.title,
                });
              }}
              onSplit={(edge) => duplicateSession(menuSession.key, edge)}
              onDetach={() => {
                const next = commitLayout({
                  type: "detachSession",
                  sessionKey: menuSession.key,
                  groupId: crypto.randomUUID(),
                });
                setSessionMenu(null);
                dispatchNavigation({ type: "navigate", page: "sessions" });
                const key = getActiveSessionKey(next)!;
                requestAnimationFrame(() =>
                  controllers.current.get(key)?.focus(),
                );
              }}
              onCloseSessions={() =>
                closeSessions(
                  sessionMenu.scope === "group"
                    ? collectSessionKeys(menuGroup.root)
                    : [menuSession.key],
                )
              }
              onDismiss={() => setSessionMenu(null)}
            />
          )}
        {dragPreview !== null && (
          <div
            className="session-tab-drag"
            style={{ left: dragPreview.x + 14, top: dragPreview.y + 16 }}
            aria-hidden="true"
          >
            <Terminal size={14} />
            <span>{dragPreview.title}</span>
          </div>
        )}
        {ready &&
          workspaceLocked &&
          !storageSettingsOpen &&
          !appearanceSettingsOpen &&
          !passwordUnlockOpen &&
          !profileDialogOpen &&
          !(
            activeProfile !== undefined &&
            workspaceChecked &&
            storageProtection === "password"
          ) && (
            <AppSecurityGate
              checked={workspaceChecked}
              busy={unlocking || saving}
              protection={storageProtection}
              error={startupError}
              onUnlock={() => void unlockWorkspace()}
              onCheck={() => void checkWorkspace()}
              onSettings={
                activeProfile === undefined ? () => nav("settings") : undefined
              }
              onProfiles={profileCatalog === null ? undefined : openProfiles}
            />
          )}
        {deviceTransferHostIds !== null &&
          !workspaceLocked &&
          !storageSettingsOpen &&
          !appearanceSettingsOpen && (
            <DeviceTransferDialog
              key={dataDirectoryRevision}
              hosts={sshHosts}
              initialHostIds={deviceTransferHostIds}
              credentials={credentials}
              credentialError={credentialError}
              onLoadCredentials={async () => {
                const revision = dataDirectoryRevisionRef.current;
                if (!credentialsLoaded.current) await loadCredentials();
                if (revision !== dataDirectoryRevisionRef.current)
                  throw new Error(t("数据目录已切换，请重新选择传输内容。"));
                return credentialsRef.current;
              }}
              onClose={() => setDeviceTransferHostIds(null)}
              onError={(error) => notify(String(error), true)}
            />
          )}
        {appearanceSettingsOpen && (
          <AppearanceSettings
            customThemes={customThemes}
            onSaveCustomTheme={saveCustomTheme}
            desktop={desktop}
            busy={saving || unlocking}
            workspaceLocked={workspaceLocked}
            appearance={appearance}
            terminalTheme={terminalTheme}
            language={language}
            systemDark={systemDark}
            error={themeError}
            appFont={preferences.appFont}
            terminalFont={preferences.terminalFont}
            fontRestoreError={fontRestoreError}
            onRetryFonts={retryFonts}
            onFontChange={(target, selection) =>
              changePreferences({ [target]: selection }, selection)
            }
            onAppearanceChange={(appearance) =>
              void changePreferences({ appearance }).catch((error) =>
                notify(String(error), true),
              )
            }
            onTerminalThemeChange={(next) =>
              void changePreferences({ theme: next }).catch((error) =>
                notify(String(error), true),
              )
            }
            onLanguageChange={(language) =>
              void changePreferences({ language }).catch((error) =>
                notify(String(error), true),
              )
            }
            onRetrySave={() =>
              void changePreferences({}).catch((error) =>
                notify(String(error), true),
              )
            }
            onClose={() => setAppearanceSettingsOpen(false)}
          />
        )}
        {!profileDialogOpen &&
          (passwordUnlockOpen ||
            (activeProfile !== undefined &&
              ready &&
              workspaceChecked &&
              workspaceLocked &&
              storageProtection === "password" &&
              !storageSettingsOpen)) && (
            <WorkspaceUnlockDialog
              busy={unlocking || saving}
              error={startupError}
              profileName={activeProfile?.name}
              onUnlock={async (password) => {
                await unlockWorkspace(password);
              }}
              onClose={
                activeProfile === undefined
                  ? () => setPasswordUnlockOpen(false)
                  : openProfiles
              }
            />
          )}
        {profileManagerOpen && profileCatalog !== null && (
          <ProfileManagerDialog
            catalog={profileCatalog}
            locked={workspaceLocked}
            onClose={() => setProfileManagerOpen(false)}
            onCreate={createProfile}
            onSwitch={switchProfile}
            onAccept={acceptProfileItems}
            onDiscard={discardProfileItems}
          />
        )}
        {profileSelection !== null &&
          !workspaceLocked &&
          profileDestinations.length > 0 && (
            <ProfileSendDialog
              destinations={profileDestinations}
              selection={profileSelection}
              onSend={sendProfileItems}
              onClose={() => setProfileSelection(null)}
            />
          )}
        {sshImportOpen && !workspaceLocked && page === "hosts" && (
          <Modal
            labelledBy="ssh-import-title"
            describedBy="ssh-import-description"
            preventClose={sshImportBusy}
            onClose={() => setSshImportOpen(false)}
          >
            <section className="modal ssh-import-info">
              <div className="modal-heading">
                <span className="modal-icon">
                  <Terminal size={23} />
                </span>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={t("关闭")}
                  disabled={sshImportBusy}
                  onClick={() => setSshImportOpen(false)}
                >
                  <X size={18} />
                </button>
              </div>
              <h2 id="ssh-import-title">{t("导入 OpenSSH 配置")}</h2>
              <p id="ssh-import-description" className="muted">
                <strong>{t("OpenSSH config 纯文本格式")}</strong>
                <br />
                {t(
                  "选择 OpenSSH 的 config 纯文本文件，读取其中的主机连接信息。",
                )}
              </p>
              <pre className="ssh-config-example">{`Host production
    HostName 192.168.1.10
    User deploy
    Port 22
    IdentityFile ~/.ssh/id_ed25519

Host staging
    HostName staging.example.com
    User root
    Port 2222`}</pre>
              <p className="small muted">
                {t(
                  "每个 Host 块代表一台主机。IdentityFile 是私钥文件路径，不是私钥内容。",
                )}
              </p>
              <p className="small muted">
                {t(
                  "常见位置：macOS / Linux 为 ~/.ssh/config；Windows 为 %USERPROFILE%\\.ssh\\config。",
                )}
              </p>
              {sshImportError !== "" && (
                <p className="form-error" role="alert">
                  {sshImportError}
                </p>
              )}
              <footer className="modal-actions">
                <button
                  type="button"
                  className="button secondary"
                  disabled={sshImportBusy}
                  onClick={() => setSshImportOpen(false)}
                >
                  {t("取消")}
                </button>
                <button
                  type="button"
                  className="button primary"
                  disabled={sshImportBusy}
                  onClick={() => void importSSH()}
                >
                  {sshImportBusy && <LighthouseLoader size={14} />}
                  {t("选择配置文件")}
                </button>
              </footer>
            </section>
          </Modal>
        )}
        {hostDeletion !== null && !workspaceLocked && page === "hosts" && (
          <Modal
            labelledBy="host-delete-title"
            describedBy="host-delete-description"
            preventClose={saving}
            onClose={() => setHostDeletion(null)}
          >
            <section className="modal compact-modal">
              <div className="modal-heading">
                <span className="modal-icon">
                  <Trash2 size={23} />
                </span>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={t("关闭")}
                  disabled={saving}
                  onClick={() => setHostDeletion(null)}
                >
                  <X size={18} />
                </button>
              </div>
              <h2 id="host-delete-title">
                {t("删除 {count} 个连接？", { count: hostDeletion.ids.length })}
              </h2>
              <p id="host-delete-description" className="muted">
                {t(
                  "将删除所选连接及其关联的端口转发配置，已打开的会话和凭据会保留。",
                )}
              </p>
              <ul className="host-delete-list">
                {connections
                  .filter((profile) => hostDeletion.ids.includes(profile.id))
                  .map((profile) => (
                    <li key={profile.id}>{profile.name}</li>
                  ))}
              </ul>
              {hostDeletionError !== "" && (
                <p className="form-error" role="alert">
                  {hostDeletionError}
                </p>
              )}
              <footer className="modal-actions">
                <button
                  type="button"
                  className="button secondary"
                  autoFocus
                  disabled={saving}
                  onClick={() => setHostDeletion(null)}
                >
                  {t("取消")}
                </button>
                <button
                  type="button"
                  className="button danger"
                  disabled={saving || unlocking}
                  onClick={() => void deleteSelectedHosts()}
                >
                  {saving && <LighthouseLoader size={14} />}
                  {t("批量删除")}
                </button>
              </footer>
            </section>
          </Modal>
        )}
        {transferDialog && !workspaceLocked && (
          <BackupDialog
            key={
              typeof transferDialog === "string"
                ? transferDialog
                : transferDialog.id
            }
            kind={transferDialog}
            onClose={closeTransferDialog}
            onSubmit={async (password) => {
              if (workspaceLocked)
                throw new Error(t("请先解锁本地工作区，再导入或导出配置。"));
              if (typeof transferDialog === "string") {
                const path = await invoke<string | null>("export_workspace", {
                  workspace,
                  password,
                  hostsOnly: transferDialog === "export-hosts",
                });
                if (path) notify(t("加密备份已导出：{path}", { path }));
              } else {
                const imported = await invoke<Workspace>("import_workspace", {
                  id: transferDialog.id,
                  password,
                });
                if (
                  dataDirectoryRevision !== dataDirectoryRevisionRef.current
                ) {
                  notify(t("数据目录已切换，请在当前目录重新导入。"), true);
                  return;
                }
                setPendingImport({
                  workspace: imported,
                  source: `${t("本地加密备份")} · ${transferDialog.name}`,
                  warnings: [],
                });
              }
              if (dataDirectoryRevision === dataDirectoryRevisionRef.current)
                setTransferDialog(null);
            }}
          />
        )}
        {pendingImport && !workspaceLocked && (
          <WorkspaceImportDialog
            current={workspace}
            incoming={pendingImport.workspace}
            source={pendingImport.source}
            warnings={pendingImport.warnings}
            onClose={() => setPendingImport(null)}
            onError={(error) => notify(String(error), true)}
            onImport={async (expected, next) => {
              if (pendingImport.cloud && !cloudSyncEnabledRef.current)
                throw new Error(t("请先开启云端同步。"));
              if (
                expected !== workspaceRef.current ||
                dataDirectoryRevision !== dataDirectoryRevisionRef.current
              )
                throw new Error(t("工作区已变化，请重新检查冲突。"));
              await saveWorkspace(next);
              pendingImport.onAccepted?.();
              setPendingImport(null);
              notify(t("工作空间已导入"));
            }}
          />
        )}
        {notice && (
          <div
            className={`toast ${notice.error ? "error" : ""}`}
            role={notice.error ? "alert" : "status"}
          >
            {notice.error ? <CircleHelp size={18} /> : <Check size={18} />}
            <span>{notice.text}</span>
            <button
              className="icon-button"
              aria-label={t("关闭通知")}
              onClick={() => setNotice(null)}
            >
              <X size={15} />
            </button>
          </div>
        )}
      </div>
    </I18nProvider>
  );
}

function HostCard({
  host,
  marked,
  selected,
  onConnect,
  onSFTP,
  canSendToPhone,
  onSendToPhone,
  onSendToProfile,
  onEdit,
  canDuplicate,
  onDuplicate,
  onCopy,
  onDelete,
}: {
  host: Host;
  marked: boolean;
  selected: boolean;
  onConnect(): void;
  onSFTP(): void;
  canSendToPhone: boolean;
  onSendToPhone(): void;
  onSendToProfile?(): void;
  onEdit(): void;
  canDuplicate: boolean;
  onDuplicate(): void;
  onCopy(): void;
  onDelete(): void;
}) {
  const { t } = useI18n();
  const [menu, setMenu] = useState(false);
  const menuTrigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const [deleting, setDeleting] = useState(false);
  const icon = host.icon ?? host.detectedIcon;
  const protocol = host.protocol ?? "ssh";
  const address =
    protocol !== "ssh"
      ? `${host.hostname}:${host.port}`
      : host.jumpserver === undefined
      ? `${host.username}@${host.hostname}:${host.port}`
      : `${host.jumpserver.username}@${host.jumpserver.asset} · ${host.hostname}:${host.port}`;
  return (
    <article
      className={`host-card ${marked ? "is-selected" : ""} ${selected ? "is-editing" : ""}`}
      data-host-id={host.id}
    >
      <button
        className="host-open"
        onClick={onConnect}
        aria-pressed={marked}
        aria-label={t("连接 {name}", { name: host.name })}
        title={address}
      >
        <span
          className="server-avatar"
          style={{ backgroundColor: connectionIconColor(host.id) }}
        >
          {icon === undefined ? <Server size={19} /> : <HostIcon icon={icon} />}
        </span>
        <span className="host-card-copy">
          <strong>{host.name}</strong>
          <span className="host-card-meta">
            <span>
              {protocol === "telnet" ? "Telnet" : protocol === "vnc" ? "VNC" : host.jumpserver === undefined && host.jumpserverMenu !== true ? "SSH" : "JumpServer"}
            </span>
            <span>{address}</span>
            {host.group && (
              <span className="host-card-group">{host.group}</span>
            )}
          </span>
        </span>
      </button>

      <div className="card-menu-wrap">
        <button
          ref={menuTrigger}
          type="button"
          aria-haspopup="menu"
          aria-expanded={menu}
          aria-controls={menu ? menuId : undefined}
          className="icon-button"
          aria-label={t("{name} 更多操作", { name: host.name })}
          onClick={() => setMenu(!menu)}
        >
          <Ellipsis size={18} />
        </button>
        {menu && (
          <CardMenu
            anchor={menuTrigger}
            id={menuId}
            label={t("{name} 更多操作", { name: host.name })}
            onClose={() => setMenu(false)}
          >
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                onEdit();
                setMenu(false);
              }}
            >
              <Settings2 size={14} />
              {t("编辑主机")}
            </button>
            <button
              type="button"
              role="menuitem"
              disabled={!canDuplicate}
              onClick={() => {
                onDuplicate();
                setMenu(false);
              }}
            >
              <Copy size={14} />
              {t("复制创建")}
            </button>
            {protocol === "ssh" && <button
              type="button"
              role="menuitem"
              disabled={host.jumpserverMenu === true}
              title={host.jumpserverMenu === true ? t("JumpServer 交互菜单不支持 SFTP，请使用资产直连。") : undefined}
              onClick={() => {
                onSFTP();
                setMenu(false);
              }}
            >
              <Folder size={14} />
              {t("文件传输")}
            </button>}
            {protocol === "ssh" && <button
              type="button"
              role="menuitem"
              disabled={!canSendToPhone}
              onClick={() => {
                onSendToPhone();
                setMenu(false);
              }}
            >
              <QrCode size={14} />
              {t("扫码传到手机")}
            </button>}
            {onSendToProfile !== undefined && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  onSendToProfile();
                  setMenu(false);
                }}
              >
                <Send size={14} />
                {t("发送到用户空间")}
              </button>
            )}
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                onCopy();
                setMenu(false);
              }}
            >
              <Copy size={14} />
              {t("复制地址")}
            </button>
            <button
              type="button"
              role="menuitem"
              className="danger-text"
              onClick={() => {
                setDeleting(true);
                setMenu(false);
              }}
            >
              <Trash2 size={14} />
              {t("移除主机")}
            </button>
          </CardMenu>
        )}
      </div>
      {deleting && (
        <div className="card-delete-confirm">
          <p title={t("移除「{name}」及其转发配置？", { name: host.name })}>
            {t("移除「{name}」及其转发配置？", { name: host.name })}
          </p>
          <div>
            <button
              className="button secondary small"
              onClick={() => setDeleting(false)}
            >
              {t("取消")}
            </button>
            <button className="button danger small" onClick={onDelete}>
              {t("移除")}
            </button>
          </div>
        </div>
      )}
    </article>
  );
}

function BackupDialog({
  kind,
  onClose,
  onSubmit,
}: {
  kind: "export" | "export-hosts" | WorkspaceImportFile;
  onClose(): void;
  onSubmit(password: string): Promise<void>;
}) {
  const { t } = useI18n();
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const submitting = useRef(false);
  const exporting = typeof kind === "string";
  return (
    <Modal onClose={onClose} preventClose={busy} labelledBy="backup-title">
      <section className="modal compact-modal">
        <div className="modal-heading">
          <span className="modal-icon">
            <LockKeyhole size={23} />
          </span>
          <button
            className="icon-button"
            aria-label={t("关闭")}
            disabled={busy}
            onClick={onClose}
          >
            <X size={18} />
          </button>
        </div>
        <h2 id="backup-title">
          {kind === "export-hosts"
            ? t("仅导出主机")
            : exporting
              ? t("导出")
              : t("导入")}
        </h2>
        {!exporting && (
          <p className="backup-source" title={kind.name}>
            {kind.name}
          </p>
        )}
        <p className="muted">
          {kind === "export-hosts"
            ? t(
                "仅导出 SSH 主机及其相关分组，加密为 .tto 文件；不含本地终端、串口、分屏工作区、命令片段、转发或扫描任务。请妥善保管口令。",
              )
            : exporting
              ? t(
                  "主机、分组、本地终端、串口连接、命令片段和转发配置会加密为 .tto 文件。请妥善保管口令。",
                )
              : t("输入所选文件的备份口令，解密后预览并确认导入。")}
        </p>
        <form
          noValidate
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              (event.repeat || isImeKeyEvent(event.nativeEvent))
            )
              event.preventDefault();
          }}
          onSubmit={async (event) => {
            event.preventDefault();
            if (submitting.current) return;
            const length = new TextEncoder().encode(password).length;
            if (length < (exporting ? 12 : 8) || length > 1024) {
              setError(
                t(exporting
                  ? "口令需为 12–1024 个 UTF-8 字节。"
                  : "解密口令需为 8–1024 个 UTF-8 字节。"),
              );
              return;
            }
            if (exporting && password !== confirmation) {
              setError(t("两次输入的口令不一致。"));
              return;
            }
            submitting.current = true;
            setBusy(true);
            setError("");
            try {
              await onSubmit(password);
            } catch (error) {
              setError(String(error));
            } finally {
              submitting.current = false;
              setBusy(false);
            }
          }}
        >
          <label>
            {t(exporting ? "加密口令" : "备份口令")}
            <input
              required
              autoFocus
              type="password"
              disabled={busy}
              value={password}
              onChange={(e) => {
                setPassword(e.target.value);
                setError("");
              }}
              placeholder={t(
                exporting
                  ? "口令需为 12–1024 个 UTF-8 字节。"
                  : "解密口令需为 8–1024 个 UTF-8 字节。",
              )}
              autoComplete={exporting ? "new-password" : "off"}
            />
          </label>
          {exporting && (
            <label>
              {t("再次输入口令")}
              <input
                required
                type="password"
                disabled={busy}
                value={confirmation}
                onChange={(e) => {
                  setConfirmation(e.target.value);
                  setError("");
                }}
                autoComplete="new-password"
              />
            </label>
          )}
          {exporting && (
            <div className="inline-note">
              <FileKey2 size={15} />
              <span>
                {kind === "export-hosts"
                  ? t(
                      "不包含凭据内容、凭据绑定或私钥路径。导入后可按需选择凭据。",
                    )
                  : t(
                      "备份包含私钥路径引用，不包含私钥文件、登录密码或 Vault 令牌。",
                    )}
              </span>
            </div>
          )}
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
          <footer className="modal-actions">
            <button
              type="button"
              className="button secondary"
              disabled={busy}
              onClick={onClose}
            >
              {t("取消")}
            </button>
            <button type="submit" className="button primary" disabled={busy}>
              {busy
                ? t("处理中…")
                : exporting
                  ? t("加密并选择保存位置")
                  : t("解密并预览")}
            </button>
          </footer>
        </form>
      </section>
    </Modal>
  );
}

function AboutView({
  onBackup,
  workspaceLocked,
}: {
  onBackup(): void;
  workspaceLocked: boolean;
}) {
  const { t } = useI18n();
  return (
    <div className="about-page">
      <section className="about-identity panel">
        <img src="/termfaro.png" alt={t("Termfaro 图标")} />
        <div>
          <h2>
            Termfaro <span>{appVersion}</span>
          </h2>
          <p>{t("SSH / SCP 桌面客户端")}</p>
        </div>
        <span className="tag outline">{t("本地预览版")}</span>
      </section>
      <div className="about-grid">
        <section className="panel about-section">
          <div className="section-title">
            <ShieldCheck size={18} />
            <h3>{t("数据与隐私")}</h3>
          </div>
          <dl className="about-details">
            <div>
              <dt>{t("连接配置")}</dt>
              <dd>
                {t(
                  "本机自动加密保存，直接添加和使用。应用访问保护在系统设置中统一管理。",
                )}
              </dd>
            </div>
            <div>
              <dt>{t("私钥")}</dt>
              <dd>
                {t(
                  "明确勾选的密码和已保存私钥可一次性加密传到手机；备份和 Vault 不含凭据。",
                )}
              </dd>
            </div>
            <div>
              <dt>{t("保存目录")}</dt>
              <dd>{t("可在系统设置中管理应用安全和数据保存位置。")}</dd>
            </div>
            <div>
              <dt>{t("同步")}</dt>
              <dd>{t("仅在你发起时读写同步快照、连接 OpenBao 或扫码配对的设备。")}</dd>
            </div>
            <div>
              <dt>{t("应用服务")}</dt>
              <dd>{t("无账户、遥测、广告或自动更新请求。")}</dd>
            </div>
          </dl>
        </section>
        <section className="panel about-section">
          <div className="section-title">
            <Terminal size={18} />
            <h3>{t("运行环境")}</h3>
          </div>
          <dl className="about-details">
            <div>
              <dt>{t("连接与传输")}</dt>
              <dd>{t("内置 SSH／SFTP 客户端，无需另行安装 OpenSSH。")}</dd>
            </div>
            <div>
              <dt>{t("终端")}</dt>
              <dd>{t("本地 PTY、SSH、交互式 SFTP 与端口转发。")}</dd>
            </div>
            <div>
              <dt>{t("云端同步")}</dt>
              <dd>iCloud Drive / Google Drive / OneDrive / OpenBao。</dd>
            </div>
            <div>
              <dt>{t("验证状态")}</dt>
              <dd>
                {t(
                  "macOS 本地构建通过；Windows/Linux 待实机验证。尚未经过独立安全审计。",
                )}
              </dd>
            </div>
          </dl>
        </section>
      </div>
      <section className="panel about-backup">
        <div>
          <h3>{t("本地加密备份")}</h3>
          <p>
            {t("导出连接、分组、命令片段和转发配置，用口令加密为 .tto 文件。")}
          </p>
        </div>
        <button
          className="button secondary"
          onClick={onBackup}
          disabled={workspaceLocked}
        >
          <ArrowUpFromLine size={15} />
          {t("导出备份")}
        </button>
      </section>
      <section className="panel about-section device-transfer-licenses">
        <h3>{t("开源许可证")}</h3>
        {([
          ["p256", [["MIT", p256License]]],
          ["if-addrs", [["MIT", ifAddrsLicense]]],
          ["qrcode", [["MIT", qrCodeLicense]]],
          [
            "ring",
            [
              ["License", ringLicense],
              ["BoringSSL notices", ringBoringSslLicense],
              ["Other notices", ringOtherLicense],
            ],
          ],
          [
            "RustCrypto DES",
            [
              ["Apache-2.0", desApacheLicense],
              ["MIT", desMitLicense],
            ],
          ],
        ] as const).map(([name, licenses]) => (
          <details key={name}>
            <summary>{name}</summary>
            <div className="about-license-files">
              {licenses.map(([license, text]) => (
                <section className="about-license-file" key={license}>
                  <h4>{license}</h4>
                  <pre>{text}</pre>
                </section>
              ))}
            </div>
          </details>
        ))}
      </section>
    </div>
  );
}
