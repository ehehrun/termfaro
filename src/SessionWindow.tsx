import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  ArrowDown,
  ArrowLeftToLine,
  ArrowUp,
  Check,
  LockKeyhole,
  Monitor,
  Search,
  Terminal,
  X,
} from "lucide-react";
import { I18nProvider } from "./I18nContext";
import {
  resolveAppAppearance,
  resolveAppTheme,
  themeKey,
  type AppAppearance,
  type ThemeId,
} from "./appTheme";
import { fontFamily, loadFont, type FontSelection } from "./fonts";
import { useSystemTheme } from "./useSystemTheme";
import {
  loadLanguage,
  translate,
  type MessageKey,
  type ResolvedLanguage,
  type TranslationValues,
} from "./i18n";
import { detectPlatform, usesMetaKey } from "./platform";
import type { Session, SessionAttachment, SessionUnlockMethods, SessionWindowController } from "./sessionTypes";
import { sessionStatusText } from "./sessionStatus";
import { isImeKeyEvent } from "./terminalKeyboard";
import type { TerminalTransferSnapshot } from "./terminalTransfer";
import {
  TerminalPane,
  type TerminalController,
  type TerminalEvent,
} from "./components/TerminalPane";
import { VncPane, type VncAttachment } from "./components/VncPane";
import "./SessionWindow.css";

export interface SessionWindowPayload {
  sourceContext: string;
  sourceDirectory?: string;
  session: Session;
  appearance: AppAppearance;
  theme: ThemeId;
  colorScheme: "light" | "dark";
  language: ResolvedLanguage;
  appFont?: FontSelection;
  terminalFont?: FontSelection;
  terminal?: TerminalTransferSnapshot;
}

export interface SessionWindowClaim {
  payload: SessionWindowPayload;
  id: string;
  serial: boolean;
  frameSize?: VncAttachment["frameSize"];
  transferId: string;
  accessBlocked: boolean;
}

interface LocalSessionWindowClaim {
  payload: SessionWindowPayload;
  accessBlocked: boolean;
  start: "local";
}

type SessionWindowEntry = SessionWindowClaim | LocalSessionWindowClaim;

interface PreparedWindow {
  claim: SessionWindowEntry;
  transfer?: SessionAttachment;
}

interface OutgoingTransfer {
  controller: SessionWindowController;
  ticket: string | null;
  cancelling: boolean;
}

export function SessionWindow({
  initialLanguage,
}: {
  initialLanguage: ResolvedLanguage;
}) {
  const nativeWindow = useMemo(() => getCurrentWebviewWindow(), []);
  const [prepared, setPrepared] = useState<PreparedWindow | null>(null);
  const [blocked, setBlocked] = useState(true);
  const [failure, setFailure] = useState("");
  const [closeError, setCloseError] = useState("");
  const claim = useRef<SessionWindowEntry | null>(null);
  const aborting = useRef(false);
  const accessEpoch = useRef(0);
  const closeInFlight = useRef(false);
  const outgoingTransfer = useRef<OutgoingTransfer | null>(null);

  async function closeWindow() {
    if (closeInFlight.current || outgoingTransfer.current !== null) return;
    closeInFlight.current = true;
    try {
      await nativeWindow.close();
    } catch (error) {
      closeInFlight.current = false;
      setCloseError(String(error));
    }
  }

  async function failTransfer(message: string) {
    if (aborting.current) return;
    aborting.current = true;
    setFailure(message);
    try {
      const current = claim.current;
      if (current !== null && !("start" in current)) {
        await invoke("cancel_session_transfer", {
          transferId: current.transferId,
          error: message,
        });
      } else {
        try {
          await emitTo("main", "session-window-error", { message });
        } finally {
          await nativeWindow.close();
        }
      }
    } catch (error) {
      setFailure(message + "\n" + String(error));
      await nativeWindow.show();
    }
  }

  useEffect(() => {
    let active = true;
    const listeners: (() => void)[] = [];
    const onEvent = new Channel<TerminalEvent>();
    const onVncEvent = new Channel<ArrayBuffer>();
    onEvent.onmessage = () => {
      void failTransfer("Terminal events arrived before session attachment.");
    };
    onVncEvent.onmessage = () => {
      void failTransfer("VNC events arrived before session attachment.");
    };
    async function claimWindow() {
      const unlistenAccess = await nativeWindow.listen<{ blocked: boolean }>(
        "session-window-access",
        ({ payload }) => {
          accessEpoch.current += 1;
          setBlocked(payload.blocked);
        },
      );
      if (!active) {
        unlistenAccess();
        return;
      }
      listeners.push(unlistenAccess);
      const unlistenClose = await nativeWindow.listen(
        "close-active-tab",
        () => {
          void closeWindow();
        },
      );
      if (!active) {
        unlistenClose();
        return;
      }
      listeners.push(unlistenClose);
      const epoch = accessEpoch.current;
      const next = await invoke<SessionWindowEntry>("claim_session_window", {
        onEvent,
        onVncEvent,
      });
      claim.current = next;
      if (!active || closeInFlight.current || aborting.current) return;
      if (epoch === accessEpoch.current) setBlocked(next.accessBlocked);
      await Promise.all([
        loadLanguage(next.payload.language),
        loadFont(next.payload.appFont),
        loadFont(next.payload.terminalFont),
      ]);
      if (!active || closeInFlight.current || aborting.current) return;
      const palette = resolveAppAppearance(
        next.payload.appearance,
        next.payload.colorScheme === "dark",
      );
      await nativeWindow.setBackgroundColor(palette.style["--background"]);
      if (!active || closeInFlight.current || aborting.current) return;
      let transfer: SessionAttachment | undefined;
      if ("start" in next) {
        if (next.payload.session.request.kind !== "local" || next.payload.terminal !== undefined)
          throw new Error("New terminal windows require a local session without a snapshot.");
      } else if (next.payload.session.request.kind === "vnc" && next.frameSize !== undefined) {
        transfer = { id: next.id, transferId: next.transferId, frameSize: next.frameSize, onEvent: onVncEvent };
      } else if (next.payload.session.request.kind !== "vnc" && next.payload.terminal !== undefined) {
        transfer = {
          id: next.id,
          serial: next.serial,
          transferId: next.transferId,
          snapshot: next.payload.terminal,
          onEvent,
        };
      } else {
        throw new Error("Session snapshot does not match the connection type.");
      }
      setPrepared({ claim: next, transfer });
    }
    void claimWindow().catch((error) => {
      if (active) void failTransfer(String(error));
    });
    return () => {
      active = false;
      for (const unlisten of listeners) unlisten();
    };
  }, []);

  if (prepared === null || failure !== "") {
    const language =
      prepared === null ? initialLanguage : prepared.claim.payload.language;
    return (
      <main
        className="session-window-startup"
        role={failure === "" ? "status" : "alert"}
      >
        <p>
          {failure !== ""
            ? failure
            : closeError !== ""
              ? closeError
              : translate(language, "正在启动…")}
        </p>
        {(failure !== "" || closeError !== "") && (
          <button type="button" onClick={() => void closeWindow()}>
            {translate(language, "关闭")}
          </button>
        )}
      </main>
    );
  }

  return (
    <AttachedSessionWindow
      prepared={prepared}
      blocked={blocked}
      closeError={closeError}
      onDismissCloseError={() => setCloseError("")}
      onTransferError={(message) => void failTransfer(message)}
      onClose={() => void closeWindow()}
      outgoingTransfer={outgoingTransfer}
      canMoveWindow={() => !closeInFlight.current && !aborting.current}
    />
  );
}

function AttachedSessionWindow({
  prepared,
  blocked,
  closeError,
  onDismissCloseError,
  onTransferError,
  onClose,
  outgoingTransfer,
  canMoveWindow,
}: {
  prepared: PreparedWindow;
  blocked: boolean;
  closeError: string;
  onDismissCloseError(): void;
  onTransferError(message: string): void;
  onClose(): void;
  outgoingTransfer: RefObject<OutgoingTransfer | null>;
  canMoveWindow(): boolean;
}) {
  const { payload } = prepared.claim;
  const [session, setSession] = useState(payload.session);
  const [attached, setAttached] = useState(false);
  const [startReady, setStartReady] = useState(!blocked);
  const presented = useRef(false);
  const accessBlocked = useRef(blocked);
  accessBlocked.current = blocked;
  const [notice, setNotice] = useState("");
  const [locked, setLocked] = useState(session.locked);
  const [locking, setLocking] = useState(false);
  const [moving, setMoving] = useState(false);
  const [moveReady, setMoveReady] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [matched, setMatched] = useState<boolean | null>(null);
  const systemDark = useSystemTheme(true, (error) =>
    setNotice(translate(payload.language, "无法读取系统主题：{error}", {
      error: String(error),
    })),
  );
  const shell = useRef<HTMLDivElement>(null);
  const controller = useRef<TerminalController | null>(null);
  const vncController = useRef<SessionWindowController | null>(null);
  const vnc = session.request.kind === "vnc";
  const searchInput = useRef<HTMLInputElement>(null);
  const searchComposing = useRef(false);
  const canLock = useRef(false);
  canLock.current = attached && !blocked && !locked && !moving;
  const lockInFlight = useRef(false);
  const platform = detectPlatform(
    import.meta.env.TAURI_ENV_PLATFORM,
    isTauri(),
    navigator,
  );
  const palette = resolveAppAppearance(payload.appearance, systemDark);
  const terminalPalette = resolveAppTheme(payload.theme, systemDark);
  const i18n = useMemo(
    () => ({
      language: payload.language,
      t: (key: MessageKey, values?: TranslationValues) =>
        translate(payload.language, key, values),
    }),
    [payload.language],
  );
  const { t } = i18n;
  const canMove =
    attached &&
    !blocked &&
    locked === undefined &&
    !locking &&
    session.status === "running" &&
    moveReady;
  const currentMoveContext = { canMove, session, colorScheme: palette.colorScheme };
  const moveContext = useRef(currentMoveContext);
  moveContext.current = currentMoveContext;

  useEffect(() => {
    if (!blocked) setStartReady(true);
  }, [blocked]);

  function terminalStarted() {
    if (shell.current === null || !canMoveWindow()) return;
    setAttached(true);
    if (prepared.transfer === undefined)
      setSession((current) => current.status === "exited" ? current : { ...current, status: "running" });
    if (!blocked && !locked) controller.current!.focus();
  }

  useEffect(() => {
    if (prepared.transfer !== undefined || (!attached && session.status !== "exited") || blocked || presented.current || !canMoveWindow())
      return;
    presented.current = true;
    const nativeWindow = getCurrentWebviewWindow();
    void nativeWindow.show()
      .then(() => {
        if (shell.current !== null && !accessBlocked.current && canMoveWindow())
          return nativeWindow.setFocus();
      })
      .catch((error) => onTransferError(String(error)));
  }, [attached, blocked, session.status, prepared.transfer, canMoveWindow, onTransferError]);

  function focusMode(mode: "pointer" | "keyboard") {
    shell.current!.dataset.focusMode = mode;
  }

  function clearSearch() {
    searchComposing.current = false;
    controller.current?.clearSearch();
    setSearchOpen(false);
    setQuery("");
    setMatched(null);
    controller.current?.focus();
  }

  function find(previous = false) {
    if (!searchComposing.current && query !== "" && controller.current !== null)
      setMatched(controller.current.search(query, previous));
  }

  async function lockSession() {
    if (
      !canLock.current ||
      lockInFlight.current ||
      outgoingTransfer.current !== null
    )
      return;
    lockInFlight.current = true;
    setLocking(true);
    setNotice("");
    try {
      const methods = await invoke<SessionUnlockMethods>(
        "session_unlock_methods",
      );
      if (shell.current === null || !canLock.current) return;
      if (!methods.pin && !methods.biometrics) {
        await invoke("open_session_security_settings");
        if (shell.current !== null)
          setNotice(t("请先在设置中选择可用的会话解锁方式。"));
        return;
      }
      controller.current?.clearSearch();
      setSearchOpen(false);
      setQuery("");
      setMatched(null);
      setLocked(methods);
    } catch (cause) {
      if (shell.current !== null) setNotice(String(cause));
    } finally {
      lockInFlight.current = false;
      if (shell.current !== null) setLocking(false);
    }
  }

  async function cancelMove(pending: OutgoingTransfer, reason?: string) {
    if (outgoingTransfer.current !== pending || pending.cancelling) return;
    pending.cancelling = true;
    let diagnostic = reason;
    try {
      if (pending.ticket !== null) await pending.controller.cancelTransfer();
    } catch (error) {
      diagnostic =
        diagnostic === undefined
          ? String(error)
          : diagnostic + "\n" + String(error);
    }
    if (outgoingTransfer.current !== pending) return;
    outgoingTransfer.current = null;
    if (shell.current === null) return;
    setMoving(false);
    if (diagnostic !== undefined)
      setNotice(t("移动会话失败：") + diagnostic);
  }

  async function moveWindow(destination: "main" | "replacement") {
    const currentController = vnc ? vncController.current : controller.current;
    if (
      currentController === null ||
      !moveContext.current.canMove ||
      !canMoveWindow() ||
      lockInFlight.current ||
      outgoingTransfer.current !== null
    )
      return;
    const pending: OutgoingTransfer = {
      controller: currentController,
      ticket: null,
      cancelling: false,
    };
    outgoingTransfer.current = pending;
    setMoving(true);
    setNotice("");
    try {
      const transfer = await currentController.prepareTransfer();
      pending.ticket = transfer.transferId;
      const current = moveContext.current;
      if (shell.current === null || !current.canMove || !canMoveWindow())
        throw new Error(t("会话状态已变化，已取消移动。"));
      const next: SessionWindowPayload = {
        ...payload,
        session: current.session,
        colorScheme: current.colorScheme,
        terminal: transfer.snapshot,
      };
      await invoke(
        destination === "main" ? "return_session_window" : "open_session_window",
        { transferId: transfer.transferId, payload: next },
      );
    } catch (error) {
      await cancelMove(pending, String(error));
    }
  }

  const currentMoveHandlers = {
    reload: () => void moveWindow("replacement"),
    complete(transferId: string) {
      const pending = outgoingTransfer.current;
      if (pending === null || pending.ticket !== transferId) return;
      pending.controller.markTransferred();
      outgoingTransfer.current = null;
      setAttached(false);
      setMoving(false);
      onClose();
    },
    cancel(transferId: string, error?: string) {
      const pending = outgoingTransfer.current;
      if (pending !== null && pending.ticket === transferId)
        void cancelMove(pending, error);
    },
  };
  const moveHandlers = useRef(currentMoveHandlers);
  moveHandlers.current = currentMoveHandlers;

  useEffect(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const nativeWindow = getCurrentWebviewWindow();
    void Promise.allSettled([
      nativeWindow.listen<{ transferId: string }>(
        "session-window-transferred",
        ({ payload }) => moveHandlers.current.complete(payload.transferId),
      ),
      nativeWindow.listen<{ transferId: string; error?: string }>(
        "session-window-transfer-cancelled",
        ({ payload }) =>
          moveHandlers.current.cancel(payload.transferId, payload.error),
      ),
      nativeWindow.listen("session-window-reload-requested", () =>
        moveHandlers.current.reload(),
      ),
      nativeWindow.onCloseRequested((event) => {
        if (outgoingTransfer.current !== null) event.preventDefault();
      }),
    ]).then((results) => {
      for (const result of results) {
        if (result.status === "fulfilled") {
          if (disposed) result.value();
          else unlisteners.push(result.value);
        }
      }
      if (disposed) return;
      const failed = results.find((result) => result.status === "rejected");
      if (failed === undefined) setMoveReady(true);
      else setNotice(String(failed.reason));
    });
    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
    };
  }, [outgoingTransfer]);

  useLayoutEffect(() => {
    document.documentElement.lang = payload.language;
    document.documentElement.style.colorScheme = palette.colorScheme;
    document.documentElement.style.backgroundColor =
      palette.style["--background"];
    const nativeWindow = getCurrentWebviewWindow();
    void nativeWindow
      .setBackgroundColor(palette.style["--background"])
      .catch((error) => setNotice(String(error)));
  }, [payload.language, palette]);

  useLayoutEffect(() => {
    if (searchOpen && !blocked && !locked) searchInput.current!.focus();
    else {
      searchComposing.current = false;
      controller.current?.clearSearch();
      setMatched(null);
    }
  }, [searchOpen, blocked, locked]);

  return (
    <I18nProvider value={i18n}>
      <div
        ref={shell}
        className={`app-shell session-window ${platform === "macos" ? "platform-macos" : ""}`}
        data-appearance={payload.appearance}
        data-color-scheme={palette.colorScheme}
        data-focus-mode="pointer"
        style={{
          ...palette.style,
          colorScheme: palette.colorScheme,
          fontFamily: fontFamily(payload.appFont, "app"),
        }}
        onPointerDownCapture={() => focusMode("pointer")}
        onPointerMoveCapture={() => focusMode("pointer")}
        onClickCapture={(event) => {
          if (event.detail === 0) focusMode("keyboard");
        }}
        onKeyDownCapture={(event) => {
          if (isImeKeyEvent(event.nativeEvent)) return;
          focusMode("keyboard");
          const modifier = usesMetaKey(platform)
            ? event.metaKey
            : event.ctrlKey;
          if (modifier && event.key.toLowerCase() === "r") {
            event.preventDefault();
            event.stopPropagation();
            void moveWindow("replacement");
          } else if (
            usesMetaKey(platform) &&
            event.metaKey &&
            event.key.toLowerCase() === "w"
          ) {
            event.preventDefault();
            event.stopPropagation();
            onClose();
          } else if (
            modifier &&
            event.key.toLowerCase() === "f" &&
            !vnc &&
            attached &&
            !blocked &&
            !locked &&
            !moving
          ) {
            event.preventDefault();
            event.stopPropagation();
            setSearchOpen(true);
          }
        }}
      >
        <header className="session-window-bar" data-tauri-drag-region>
          <span
            className={`session-window-status ${session.status}`}
            title={sessionStatusText(session, t)}
          />
          {vnc ? <Monitor size={16} aria-hidden /> : <Terminal size={16} aria-hidden />}
          <span className="session-window-title" data-tauri-drag-region>
            {session.title}
          </span>
          <button
            type="button"
            className="icon-button"
            aria-label={t("移回主窗口")}
            aria-busy={moving}
            title={t("移回主窗口")}
            disabled={!canMove || moving}
            onClick={() => void moveWindow("main")}
          >
            <ArrowLeftToLine size={16} aria-hidden />
          </button>
          {!vnc && <button
            type="button"
            className="icon-button"
            aria-label={t("搜索终端内容")}
            aria-expanded={searchOpen}
            title={t("搜索终端内容")}
            disabled={!attached || blocked || locked !== undefined || moving}
            onClick={() => setSearchOpen((open) => !open)}
          >
            <Search size={16} aria-hidden />
          </button>}
          <button
            type="button"
            className="icon-button"
            aria-label={t("锁定会话")}
            title={t("锁定会话")}
            disabled={
              !attached || blocked || locked !== undefined || locking || moving
            }
            onClick={() => void lockSession()}
          >
            <LockKeyhole size={16} aria-hidden />
          </button>
        </header>
        <main className="session-window-body">
          <div
            className="session-window-terminal"
            data-theme={themeKey(payload.theme)}
            data-color-scheme={terminalPalette.colorScheme}
            style={{
              ...terminalPalette.style,
              colorScheme: terminalPalette.colorScheme,
            }}
          >
            {session.request.kind === "vnc" && prepared.transfer !== undefined && "frameSize" in prepared.transfer ? (
              <VncPane
                host={session.request.host}
                transfer={prepared.transfer}
                blockInput={blocked}
                active={!blocked}
                visible
                locked={blocked ? undefined : locked}
                onUnlock={() => setLocked(undefined)}
                canReconnect={() => false}
                onReconnecting={() => setSession((current) => ({ ...current, status: "starting" }))}
                onReady={(next) => { vncController.current = next; }}
                onStarted={() => {
                  setAttached(true);
                  requestAnimationFrame(() => vncController.current?.focus());
                }}
                onTransferError={onTransferError}
                onExit={(code) =>
                  setSession((current) => ({ ...current, status: "exited", exitCode: code }))
                }
                onError={(message) => {
                  setNotice(message);
                  setSession((current) => ({ ...current, status: "error" }));
                }}
              />
            ) : session.request.kind !== "vnc" &&
                (prepared.transfer === undefined ? startReady : "snapshot" in prepared.transfer) ? <TerminalPane
              sessionKey={session.key}
              request={session.request}
              transfer={prepared.transfer !== undefined && "snapshot" in prepared.transfer ? prepared.transfer : undefined}
              active={!blocked}
              visible
              colorScheme={terminalPalette.colorScheme}
              theme={payload.theme}
              fontFamily={fontFamily(payload.terminalFont, "terminal")}
              managedAuth={session.managedAuth}
              blockInput={blocked}
              unlockSession={
                locked && !blocked
                  ? { methods: locked, onUnlock: () => setLocked(undefined) }
                  : undefined
              }
              expectedDirectory={session.expectedDirectory}
              onReady={(next) => {
                controller.current = next;
              }}
              onStarted={terminalStarted}
              onTransferError={onTransferError}
              onExit={(code) =>
                setSession((current) => ({
                  ...current,
                  status: "exited",
                  exitCode: code,
                }))
              }
              onError={(message) => {
                if (prepared.transfer === undefined && !attached) {
                  onTransferError(message);
                  return;
                }
                setNotice(message);
                setSession((current) => ({ ...current, status: "error" }));
              }}
              onLinkError={setNotice}
              onInputError={setNotice}
              onLogError={setNotice}
              canReconnect={() => false}
              onReconnecting={() =>
                setSession((current) => ({ ...current, status: "starting" }))
              }
              onSearchRequest={() => {
                if (!blocked && !locked) setSearchOpen(true);
              }}
              onHistoryAvailable={() =>
                setSession((current) => ({ ...current, historySupported: true }))
              }
              onCommand={(command) =>
                setSession((current) => ({
                  ...current,
                  history: [...current.history.slice(-99), command],
                }))
              }
              onShellReady={() =>
                setSession((current) => ({ ...current, shellReady: true }))
              }
              onShellReadyError={(message) => {
                setNotice(message);
                setSession((current) => ({ ...current, shellReady: false }));
              }}
            /> : null}
          </div>
          {blocked && (
            <div className="session-window-lock">
              <LockKeyhole size={24} aria-hidden />
              <p>{t("应用已锁定，请返回主窗口解锁。")}</p>
            </div>
          )}
          {searchOpen && !blocked && !locked && (
            <div
              className="session-window-search"
              onKeyDown={(event) => {
                if (searchComposing.current || isImeKeyEvent(event.nativeEvent))
                  return;
                if (event.key === "Escape") {
                  event.preventDefault();
                  clearSearch();
                } else if (
                  event.key === "Enter" && event.target === searchInput.current
                ) {
                  event.preventDefault();
                  find(event.shiftKey);
                }
              }}
            >
              <input
                ref={searchInput}
                type="search"
                value={query}
                aria-label={t("搜索终端内容")}
                placeholder={t("在当前终端中搜索")}
                onChange={(event) => {
                  setQuery(event.target.value);
                  controller.current?.clearSearch();
                  setMatched(null);
                }}
                onCompositionStart={() => {
                  searchComposing.current = true;
                }}
                onCompositionEnd={() => {
                  searchComposing.current = false;
                }}
              />
              <button
                type="button"
                className="icon-button"
                disabled={query === ""}
                onClick={() => find()}
                aria-label={t("搜索")}
                title={`${t("搜索")} (Enter)`}
              >
                <Check size={15} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={query === "" || matched === null}
                onClick={() => find(true)}
                aria-label={t("上一个匹配")}
                title={`${t("上一个匹配")} (Shift+Enter)`}
              >
                <ArrowUp size={15} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={query === "" || matched === null}
                onClick={() => find()}
                aria-label={t("下一个匹配")}
                title={`${t("下一个匹配")} (Enter)`}
              >
                <ArrowDown size={15} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                onClick={clearSearch}
                aria-label={t("关闭终端搜索")}
              >
                <X size={15} aria-hidden />
              </button>
              {matched === false && (
                <p role="status">{t("未找到匹配内容。")}</p>
              )}
            </div>
          )}
          {(notice !== "" || closeError !== "") && (
            <div className="session-window-notice" role="alert">
              <span>{closeError === "" ? notice : closeError}</span>
              <button
                type="button"
                className="icon-button"
                aria-label={t("关闭")}
                onClick={() => {
                  setNotice("");
                  onDismissCloseError();
                }}
              >
                <X size={14} aria-hidden />
              </button>
            </div>
          )}
        </main>
      </div>
    </I18nProvider>
  );
}
