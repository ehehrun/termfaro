import { useI18n } from "../I18nContext";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { detectPlatform, usesMetaKey } from "../platform";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { SerializeAddon } from "@xterm/addon-serialize";
import {
  captureTerminalSnapshot,
  restoreTerminalSnapshot,
  type PreparedTerminalTransfer,
} from "../terminalTransfer";
import type { Host, LocalTerminal, SerialConnection, Tunnel } from "../types";
import { readTerminalTheme } from "../terminalTheme";
import { windowsTerminalDirectory } from "../terminalDirectory";
import { parseTerminalHistory } from "../terminalHistory";
import {
  handleTerminalKeyEvent,
  isImeKeyEvent,
  type TerminalFontZoomAction,
} from "../terminalKeyboard";
import { broadcastCommandError } from "../broadcastCommand";
import {
  canActivateTerminalLink,
  isTerminalLinkDrag,
  type TerminalLinkPress,
} from "../terminalLinks";
import type { ThemeId } from "../appTheme";
import type { SessionUnlockMethods } from "../sessionTypes";
import { SshAuthDialog } from "./SshAuthDialog";
import { SessionLockOverlay } from "./SessionLockOverlay";
import type { DataDirectoryInfo } from "./StorageSettings";
import "@xterm/xterm/css/xterm.css";
import "./TerminalPane.css";
export type SessionRequest = TerminalRequest | { kind: "vnc"; host: Host };

type TerminalRequest =
  | {
      kind: "ssh";
      host: Host;
    }
  | {
      kind: "telnet";
      host: Host;
    }
  | {
      kind: "local";
      profile?: LocalTerminal;
    }
  | {
      kind: "serial";
      profile: SerialConnection;
    }
  | {
      kind: "sftp";
      host: Host;
    }
  | {
      kind: "scp";
      host: Host;
      localPath: string;
      remotePath: string;
      direction: "upload" | "download";
      recursive: boolean;
    }
  | {
      kind: "tunnel";
      host: Host;
      tunnel: Tunnel;
    };
export interface TerminalController {
  send(text: string, canDispatch?: () => boolean): Promise<void>;
  canSendInput(): boolean;
  canSendCommand(): boolean;
  sendCommand(
    command: string,
    canDispatch: () => boolean,
    execute?: boolean,
  ): Promise<void>;
  reconnect(): Promise<void>;
  workingDirectory(): Promise<string>;
  search(query: string, previous?: boolean): boolean;
  clearSearch(): void;
  focus(): void;
  prepareTransfer(): Promise<PreparedTerminalTransfer>;
  cancelTransfer(): Promise<void>;
  markTransferred(): void;
}
export type TerminalEvent =
  | { type: "transferPaused"; transferId: string }
  | { type: "shellReady" }
  | { type: "shellReadyError"; message: string }
  | { type: "logError"; message: string }
  | { type: "idleTimeout"; minutes: number }
  | {
      type: "output";
      data: number[];
    }
  | {
      type: "exit";
      code: number;
    }
  | {
      type: "error";
      message: string;
    }
  | {
      type: "shellIntegration";
      nonce: string;
    }
  | {
      type: "auth";
      sessionId: string;
      promptId: string;
      prompt: string;
      kind: "confirm" | "secret" | "text";
      canUseCredential: boolean;
      error?: string;
    };
export type TerminalAttachment = PreparedTerminalTransfer & {
  onEvent: Channel<TerminalEvent>;
};
type AuthChallenge = Extract<TerminalEvent, { type: "auth" }>;

interface Props {
  sessionKey: string;
  request: TerminalRequest;
  active: boolean;
  visible: boolean;
  colorScheme: "light" | "dark";
  theme: ThemeId;
  fontFamily: string;
  managedAuth?: boolean;
  blockInput?: boolean;
  unlockSession?: { methods: SessionUnlockMethods; onUnlock(): void };
  expectedDirectory?: string;
  transfer?: TerminalAttachment;
  canCommitTransfer?(): boolean;
  onTransferError?(message: string): void;
  onTransferCommitted?(): void;
  onExit(code: number): void;
  onError(message: string): void;
  onLinkError(message: string): void;
  onInputError(message: string): void;
  onReady(controller: TerminalController): void;
  canReconnect(): boolean;
  onReconnecting(): void;
  onSearchRequest(): void;
  onHistoryAvailable(): void;
  onCommand(command: string): void;
  onStarted?(id: string): void;
  onAuthenticationRequested?(): void;
  onShellReady(): void;
  onShellReadyError(message: string): void;
  onLogError(message: string): void;
}

const DEFAULT_TERMINAL_FONT_SIZE = 13;
const MIN_TERMINAL_FONT_SIZE = 8;
const MAX_TERMINAL_FONT_SIZE = 32;
const searchDecorations = {
  matchBackground: "#79e4ff",
  matchOverviewRuler: "#28bbdd",
  activeMatchBackground: "#ffca52",
  activeMatchBorder: "#ed850e",
  activeMatchColorOverviewRuler: "#ed850e",
};

export function TerminalPane(props: Props) {
  const { t } = useI18n();
  const container = useRef<HTMLDivElement>(null);
  const terminal = useRef<Terminal | null>(null);
  const fontSize = useRef(
    props.transfer?.snapshot.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE,
  );
  const callbacks = useRef(props);
  callbacks.current = props;
  const locked = props.unlockSession !== undefined;
  const inputLockEpoch = useRef(0);
  const [challenge, setChallenge] = useState<AuthChallenge | null>(null);
  const challengeRef = useRef<AuthChallenge | null>(null);
  const answerAuthentication = useRef<
    ((
      prompt: AuthChallenge,
      answer: string | null,
      useCredential: boolean,
    ) => Promise<void>) | null
  >(null);
  const resizeTerminal = useRef<(() => void) | null>(null);
  const updateInput = useRef<(() => void) | null>(null);
  const shellReadyRef = useRef(false);
  const [connectionRevision, setConnectionRevision] = useState(0);
  const [cleanupError, setCleanupError] = useState<string | null>(null);
  const expectedDirectory = useRef<string | null>(
    props.expectedDirectory === undefined ? null : props.expectedDirectory,
  );
  useEffect(() => {
    const transfer = callbacks.current.transfer;
    challengeRef.current = null;
    shellReadyRef.current =
      transfer === undefined ? false : transfer.snapshot.shellReady;
    let disposed = false;
    let unmounted = false;
    let ended = false;
    let id: string | null = transfer === undefined ? null : transfer.id;
    let moving = false;
    let transferPaused = false;
    let transferId: string | null = null;
    let transferred = false;
    let restoring = transfer !== undefined;
    let attaching = transfer !== undefined;
    let committed = transfer === undefined;
    let transferBarrier: {
      resolve(id: string): void;
      reject(error: Error): void;
    } | null = null;
    let pendingAcknowledgement = 0;
    let lastColumns = 0;
    let lastRows = 0;
    let inputQueue: Promise<void> = Promise.resolve();
    let closePromise: Promise<void> | null = null;
    let reconnectPromise: Promise<void> | null = null;
    let reconnecting = false;
    let shellReadyReported = false;
    const local = callbacks.current.request.kind === "local";
    const serial = callbacks.current.request.kind === "serial";
    const telnet = callbacks.current.request.kind === "telnet";
    const recordsActivity = callbacks.current.request.kind === "ssh" &&
      callbacks.current.request.host.idleTimeoutMinutes !== undefined &&
      callbacks.current.request.host.idleTimeoutMinutes > 0;
    const transport = serial ? "_serial" : telnet ? "_telnet" : "";
    const writeCommand = `write${transport}_session`;
    const closeCommand = `close${transport}_session`;
    const ackCommand = `ack${transport}_session`;
    const platform = detectPlatform(
      import.meta.env.TAURI_ENV_PLATFORM,
      isTauri(),
      navigator,
    );
    const windows = platform === "windows";
    let reportedDirectory =
      transfer === undefined ? null : transfer.snapshot.reportedDirectory;
    let historyNonce =
      transfer === undefined ? null : transfer.snapshot.historyNonce;
    let historyAvailable =
      transfer === undefined ? false : transfer.snapshot.historyAvailable;
    const mac = usesMetaKey(platform);
    const element = container.current!;
    let linkPress: TerminalLinkPress | null = null;
    const activateLink = (event: MouseEvent, url: string) => {
      if (
        disposed ||
        callbacks.current.unlockSession !== undefined ||
        !canActivateTerminalLink(
          event,
          mac,
          isTerminalLinkDrag(linkPress, event, term.getSelectionPosition()),
        )
      )
        return;
      event.preventDefault();
      void invoke("open_terminal_link", { url }).catch((error) => {
        if (!disposed)
          callbacks.current.onLinkError(
            t("无法打开链接：{error}", { error: String(error) }),
          );
      });
    };
    const hoverLink = (_event: MouseEvent, url: string) => {
      element.title = `${url}\n${t("按住 {key} 并单击打开链接", {
        key: mac ? "⌘" : "Ctrl",
      })}`;
    };
    const leaveLink = () => element.removeAttribute("title");
    const term = new Terminal({
      ...(transfer === undefined
        ? {}
        : { cols: transfer.snapshot.cols, rows: transfer.snapshot.rows }),
      cursorBlink: false,
      cursorStyle: "bar",
      fontFamily: callbacks.current.fontFamily,
      fontSize: fontSize.current,
      lineHeight: 1.35,
      scrollback: 5000,
      termfaroMouseSelection: true,
      macOptionClickForcesSelection: true,
      rightClickSelectsWord: false,
      disableStdin: true,
      allowProposedApi: true, // SearchAddon uses registerDecoration for all matches.
      linkHandler: {
        activate: activateLink,
        hover: hoverLink,
        leave: leaveLink,
        allowNonHttpProtocols: false,
      },
      theme: readTerminalTheme(container.current!),
    });
    const fitAddon = new FitAddon();
    const searchAddon = new SearchAddon();
    const serializeAddon = new SerializeAddon();
    term.loadAddon(fitAddon);
    term.loadAddon(searchAddon);
    term.loadAddon(serializeAddon);
    term.loadAddon(
      new WebLinksAddon(activateLink, { hover: hoverLink, leave: leaveLink }),
    );
    terminal.current = term;
    const updateInputState = () => {
      term.options.disableStdin =
        id === null ||
        ended ||
        disposed ||
        restoring ||
        transferPaused ||
        callbacks.current.blockInput === true;
    };
    updateInput.current = updateInputState;
    const reportShellReady = () => {
      if (
        shellReadyReported ||
        id === null ||
        ended ||
        disposed ||
        !shellReadyRef.current ||
        challengeRef.current !== null
      )
        return;
      shellReadyReported = true;
      callbacks.current.onShellReady();
    };
    term.open(container.current!);
    term.textarea!.style.fontFamily = callbacks.current.fontFamily;
    term.textarea!.style.fontSize = `${term.options.fontSize}px`;
    let activityTimer: ReturnType<typeof setTimeout> | null = null;
    let activityPending = false;
    const canRecordActivity = () =>
      recordsActivity &&
      id !== null &&
      !ended && !disposed && !restoring && !moving && !attaching &&
      !transferPaused &&
      callbacks.current.blockInput !== true &&
      callbacks.current.unlockSession === undefined &&
      challengeRef.current === null;
    const touchActivity = () => {
      const sessionId = id!;
      return invoke<void>("touch_session_activity", { id: sessionId }).catch((error) => {
        if (!disposed && id === sessionId)
          callbacks.current.onInputError(String(error));
      });
    };
    const stopActivity = () => {
      if (activityTimer !== null) clearTimeout(activityTimer);
      activityTimer = null;
      activityPending = false;
    };
    const recordActivity = () => {
      if (!canRecordActivity()) return;
      if (activityTimer !== null) {
        activityPending = true;
        return;
      }
      void touchActivity();
      // A trailing report retains the last operation in a burst without per-key IPC.
      activityTimer = setTimeout(() => {
        activityTimer = null;
        if (!activityPending) return;
        activityPending = false;
        recordActivity();
      }, 1000);
    };
    const activityEvents = [
      "keydown", "pointerdown", "wheel", "paste",
      "compositionstart", "compositionupdate", "compositionend",
    ];
    const handleActivity = (event: Event) => {
      if (event.isTrusted) recordActivity();
    };
    for (const event of activityEvents)
      element.addEventListener(event, handleActivity, { capture: true, passive: true });
    const handleMouseDown = (event: MouseEvent) => {
      if (
        term.hasSelection() &&
        (event.button === 2 || (mac && event.button === 0 && event.ctrlKey))
      ) {
        // A reported context click clears the local selection before native Copy.
        event.stopPropagation();
      }
      linkPress = {
        x: event.clientX,
        y: event.clientY,
        selection: term.getSelectionPosition(),
      };
    };
    // Keep device replies flowing during a lock or before native transfer pause.
    const blockPhysicalInput = (event: Event) => {
      if (
        !moving &&
        !attaching &&
        callbacks.current.unlockSession === undefined
      )
        return;
      if (event.cancelable) event.preventDefault();
      event.stopImmediatePropagation();
    };
    const physicalInputEvents = [
      "keydown",
      "keyup",
      "keypress",
      "beforeinput",
      "input",
      "paste",
      "compositionstart",
      "mousedown",
      "mouseup",
      "mousemove",
      "wheel",
    ];
    for (const event of physicalInputEvents)
      element.addEventListener(event, blockPhysicalInput, {
        capture: true,
        passive: false,
      });
    element.addEventListener("mousedown", handleMouseDown, true);
    // A remote terminal must never be allowed to read or overwrite the desktop clipboard.
    const clipboardHandler = term.parser.registerOscHandler(52, () => true);
    const directoryHandler =
      local && windows
        ? term.parser.registerOscHandler(9, (data) => {
            if (restoring) return true;
            if (!data.startsWith("9;")) return false;
            reportedDirectory = windowsTerminalDirectory(data);
            return true;
          })
        : null;
    const historyHandler = local
      ? term.parser.registerOscHandler(633, (data) => {
          if (restoring) return true;
          if (historyNonce === null) return false;
          const report = parseTerminalHistory(data, historyNonce);
          if (report === null) return false;
          if (report.type === "available") {
            if (!historyAvailable) callbacks.current.onHistoryAvailable();
            historyAvailable = true;
          } else if (historyAvailable)
            callbacks.current.onCommand(report.command);
          return true;
        })
      : null;
    const reportError = (error: unknown) => {
      if (!disposed) callbacks.current.onError(String(error));
    };
    const canSendInput = () =>
      id !== null &&
      !ended &&
      !disposed &&
      !restoring &&
      !moving &&
      !attaching &&
      !transferPaused &&
      callbacks.current.blockInput !== true &&
      callbacks.current.unlockSession === undefined &&
      challengeRef.current === null;
    const enqueueInput = (
      text: string,
      terminalReply = false,
      canDispatch?: () => boolean,
    ) => {
      if (!terminalReply && callbacks.current.unlockSession !== undefined)
        return Promise.reject(new Error(t("会话已锁定")));
      // xterm tracks a pre-lock drag on document and emits its SGR report via onData.
      const mouseReport = terminalReply && /^\x1b\[<\d+;\d+;\d+[Mm]$/.test(text);
      if (mouseReport && callbacks.current.unlockSession !== undefined)
        return Promise.resolve();
      if (
        id === null ||
        ended ||
        disposed ||
        (!terminalReply && (moving || attaching))
      )
        return Promise.reject(new Error(t("终端尚未启动或已经结束")));
      if (!terminalReply &&
        (!canSendInput() || (canDispatch !== undefined && !canDispatch())))
        return Promise.reject(new Error(t("此终端当前无法接收命令。")));
      const sessionId = id;
      const lockEpoch = inputLockEpoch.current;
      const request = callbacks.current.request;
      const write = inputQueue.then(async () => {
        if (
          lockEpoch !== inputLockEpoch.current ||
          callbacks.current.unlockSession !== undefined
        ) {
          if (mouseReport) return;
          if (!terminalReply) throw new Error(t("会话已锁定"));
        }
        if (!terminalReply &&
          (id !== sessionId || !canSendInput() ||
            (canDispatch !== undefined && !canDispatch())))
          throw new Error(t("此终端当前无法接收命令。"));
        await invoke<void>(writeCommand, { id: sessionId, data: text });
        if (!disposed && request.kind === "serial" && request.profile.localEcho)
          term.write(
            text === "\r"
              ? "\r\n"
              : text === "\x7f" || text === "\b"
                ? "\b \b"
                : text,
          );
      });
      inputQueue = write.catch((error) => {
        if (disposed) return;
        callbacks.current.onInputError(String(error));
      });
      return write;
    };
    const send = (text: string, canDispatch?: () => boolean) => {
      const write = enqueueInput(text, false, canDispatch);
      recordActivity();
      return write;
    };
    const canSendCommand = () =>
      ((callbacks.current.request.kind === "ssh" && shellReadyRef.current) ||
        callbacks.current.request.kind === "local") &&
      id !== null &&
      !ended &&
      !disposed &&
      !moving &&
      !attaching &&
      callbacks.current.unlockSession === undefined &&
      challengeRef.current === null;
    const sendCommand = async (
      command: string,
      canDispatch: () => boolean,
      execute = true,
    ) => {
      const sessionId = id;
      const error = broadcastCommandError(command);
      if (error !== null) throw new Error(t(error));
      const data = execute ? command + "\r" : command;
      if (sessionId === null || !canSendCommand() || !canDispatch())
        throw new Error(t("此终端当前无法接收命令。"));
      const lockEpoch = inputLockEpoch.current;
      const write = inputQueue.then(async () => {
        if (
          id !== sessionId ||
          lockEpoch !== inputLockEpoch.current ||
          !canSendCommand() ||
          !canDispatch()
        )
          throw new Error(t("此终端当前无法接收命令。"));
        recordActivity();
        await invoke<void>("write_session", { id: sessionId, data });
      });
      // The command caller reports this original promise; keep the FIFO usable after rejection.
      inputQueue = write.catch(() => {});
      return write;
    };
    const workingDirectory = async () => {
      if (!local) throw new Error(t("仅本地终端可以读取工作目录。"));
      if (id === null || ended || disposed)
        throw new Error(t("终端尚未启动或已经结束"));
      if (!windows) return invoke<string>("local_session_directory", { id });
      if (reportedDirectory === null)
        throw new Error(t("当前 Shell 尚未报告工作目录，请手动填写。"));
      return reportedDirectory;
    };
    const normalContrast = term.options.minimumContrastRatio;
    let lastSearchQuery = "";
    searchAddon.onDidChangeResults(({ resultCount }) => {
      // Keep ANSI text readable on bright highlights without changing the saved palette.
      term.options.minimumContrastRatio = resultCount > 0 ? 4.5 : normalContrast;
    });
    const clearSearch = () => {
      if (disposed || lastSearchQuery === "") return;
      lastSearchQuery = "";
      searchAddon.clearDecorations();
      term.clearSelection();
      term.options.minimumContrastRatio = normalContrast;
    };
    const search = (query: string, previous = false) => {
      if (disposed || !callbacks.current.visible || callbacks.current.unlockSession !== undefined)
        return false;
      if (query === "") {
        clearSearch();
        return false;
      }
      const incremental = query !== lastSearchQuery;
      lastSearchQuery = query;
      return previous
        ? searchAddon.findPrevious(query, { decorations: searchDecorations })
        : searchAddon.findNext(query, { incremental, decorations: searchDecorations });
    };
    // send attaches the rejection handler to the same write promise before returning it.
    const input = term.onData((data) => {
      void enqueueInput(data, true);
    });
    const resize = () => {
      if (
        disposed ||
        moving ||
        attaching ||
        !callbacks.current.visible ||
        !container.current ||
        container.current.clientWidth < 2 ||
        container.current.clientHeight < 2
      )
        return;
      const size = fontSize.current;
      if (term.options.fontSize !== size) {
        term.options.fontSize = size;
        term.textarea!.style.fontSize = `${size}px`;
      }
      fitAddon.fit();
      if (
        id !== null &&
        !ended &&
        !serial &&
        (term.cols !== lastColumns || term.rows !== lastRows)
      ) {
        lastColumns = term.cols;
        lastRows = term.rows;
        void invoke(telnet ? "resize_telnet_session" : "resize_session", {
          id,
          cols: term.cols,
          rows: term.rows,
        }).catch(reportError);
      }
    };
    const fontZoom = {
      usesMetaKey: mac,
      onFontZoom(action: TerminalFontZoomAction) {
        if (
          disposed ||
          moving ||
          attaching ||
          !callbacks.current.active ||
          !callbacks.current.visible ||
          callbacks.current.unlockSession !== undefined
        )
          return;
        const next =
          action === "reset"
            ? DEFAULT_TERMINAL_FONT_SIZE
            : Math.min(
                MAX_TERMINAL_FONT_SIZE,
                Math.max(
                  MIN_TERMINAL_FONT_SIZE,
                  fontSize.current + (action === "increase" ? 1 : -1),
                ),
              );
        if (next === fontSize.current) return;
        fontSize.current = next;
        resize();
      },
    };
    term.attachCustomKeyEventHandler((event) => {
      // xterm skips scrollOnUserInput once stdin is disabled on exit.
      if (
        ended &&
        event.type === "keydown" &&
        event.key === "Enter" &&
        !isImeKeyEvent(event) &&
        !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey &&
        callbacks.current.active &&
        callbacks.current.unlockSession === undefined
      ) {
        event.preventDefault();
        term.scrollToBottom();
        return false;
      }
      return handleTerminalKeyEvent(event, callbacks.current.onSearchRequest, fontZoom);
    });
    const observer = new ResizeObserver(resize);
    resizeTerminal.current = resize;
    observer.observe(container.current!);
    resize();
    const channel =
      transfer === undefined ? new Channel<TerminalEvent>() : transfer.onEvent;
    function reportExit(code: number) {
      term.write(
        serial
          ? t("\r\n\u001B[90m[串口已关闭]\u001B[0m\r\n")
          : t("\r\n\u001B[90m[会话已结束 · 退出码 {value0}]\u001B[0m\r\n", {
              value0: code,
            }),
      );
      callbacks.current.onExit(code);
    }
    channel.onmessage = (event) => {
      if (disposed) return;
      if (event.type === "output") {
        term.write(new Uint8Array(event.data), () => {
          if (disposed) return;
          if (id === null) pendingAcknowledgement += event.data.length;
          else
            void invoke(ackCommand, { id, bytes: event.data.length }).catch(
              reportError,
            );
        });
      } else if (event.type === "transferPaused") {
        if (transferBarrier !== null) transferBarrier.resolve(event.transferId);
      } else if (event.type === "logError") {
        callbacks.current.onLogError(event.message);
      } else if (event.type === "idleTimeout") {
        stopActivity();
        term.write(t("\r\n\u001B[90m[空闲 {minutes} 分钟，正在断开会话]\u001B[0m\r\n", {
          minutes: event.minutes,
        }));
      } else if (event.type === "shellReady") {
        if (!ended) {
          shellReadyRef.current = true;
          // Channel events can arrive before the native start response assigns its ID.
          reportShellReady();
        }
      } else if (event.type === "shellReadyError") {
        if (!ended) {
          shellReadyRef.current = false;
          callbacks.current.onShellReadyError(event.message);
        }
      } else if (event.type === "shellIntegration") {
        if (local) historyNonce = event.nonce;
      } else if (event.type === "exit") {
        stopActivity();
        challengeRef.current = null;
        setChallenge(null);
        ended = true;
        shellReadyRef.current = false;
        updateInputState();
        term.options.cursorBlink = false;
        reportExit(event.code);
      } else if (event.type === "auth") {
        if (!ended) {
          challengeRef.current = event;
          setChallenge(event);
          callbacks.current.onAuthenticationRequested?.();
        }
      } else {
        callbacks.current.onError(event.message);
      }
    };
    const started = (async () => {
      if (transfer !== undefined) {
        await restoreTerminalSnapshot(term, transfer.snapshot);
        if (unmounted) throw new Error(t("这个会话已关闭。"));
        if (callbacks.current.canCommitTransfer?.() === false)
          throw new Error(t("会话状态已变化，已取消移动。"));
        // Enable native replies before commit releases queued output; physical input stays blocked.
        restoring = false;
        updateInputState();
        await invoke("commit_session_window", {
          transferId: transfer.transferId,
        });
        committed = true;
        attaching = false;
        return transfer.id;
      }
      if (connectionRevision > 0 && !callbacks.current.canReconnect())
        throw new Error(t("数据目录已切换，请从当前主机列表重新连接。"));
      const request = callbacks.current.request;
      if (request.kind === "serial")
        return invoke<string>("start_serial_session", {
          profile: request.profile,
          expectedDirectory: expectedDirectory.current,
          onEvent: channel,
        });
      if (request.kind === "telnet")
        return invoke<string>("start_telnet_session", {
          host: request.host,
          expectedDirectory: expectedDirectory.current,
          cols: term.cols,
          rows: term.rows,
          onEvent: channel,
        });
      return invoke<string>("start_session", {
        request,
        expectedDirectory: expectedDirectory.current,
        trackShell: request.kind === "ssh",
        managedAuth:
          request.kind === "ssh" && callbacks.current.managedAuth === true,
        onEvent: channel,
      });
    })();
    void started
      .then((sessionId) => {
        id = sessionId;
        if (disposed) return;
        if (pendingAcknowledgement > 0) {
          void invoke(ackCommand, {
            id: sessionId,
            bytes: pendingAcknowledgement,
          }).catch(reportError);
          pendingAcknowledgement = 0;
        }
        if (!ended) {
          updateInputState();
          callbacks.current.onStarted?.(sessionId);
          reportShellReady();
        }
        if (transfer !== undefined) callbacks.current.onTransferCommitted?.();
        resize();
        if (
          callbacks.current.active &&
          callbacks.current.visible &&
          callbacks.current.unlockSession === undefined &&
          !document.activeElement?.closest(
            '[role="menu"], dialog[open], [data-session-title-editor], [data-terminal-sidebar]',
          ) &&
          !container.current!.parentElement!.contains(document.activeElement)
        )
          term.focus();
      })
      .catch((error) => {
        if (disposed) return;
        challengeRef.current = null;
        setChallenge(null);
        ended = true;
        shellReadyRef.current = false;
        updateInputState();
        if (transfer !== undefined) {
          callbacks.current.onTransferError?.(String(error));
          return;
        }
        term.writeln(`\x1b[31m${String(error)}\x1b[0m`);
        callbacks.current.onError(String(error));
        callbacks.current.onExit(255);
      });
    function close() {
      if (transferred) return Promise.resolve();
      // A failed close stays failed: retrying a removed native ID cannot prove cleanup.
      if (closePromise !== null) return closePromise;
      stopActivity();
      disposed = true;
      challengeRef.current = null;
      if (transferBarrier !== null)
        transferBarrier.reject(new Error(t("这个会话已关闭。")));
      shellReadyRef.current = false;
      updateInputState();
      term.options.cursorBlink = false;
      closePromise = started.then(
        (sessionId) =>
          committed ? invoke<void>(closeCommand, { id: sessionId }) : undefined,
        // A failed start has no native session ID; its error is reported above.
        () => {},
      );
      return closePromise;
    }
    async function answerAuth(
      prompt: AuthChallenge,
      answer: string | null,
      useCredential: boolean,
    ) {
      if (disposed || unmounted || ended || challengeRef.current !== prompt)
        return;
      if (callbacks.current.unlockSession !== undefined)
        throw new Error(t("会话已锁定"));
      if (answer === null) {
        challengeRef.current = null;
        setChallenge(null);
        ended = true;
        try {
          await close();
          // Closing the native channel prevents its final Exit event from reaching this pane.
          if (!unmounted && !reconnecting) reportExit(255);
        } catch (error) {
          if (!unmounted && !reconnecting)
            callbacks.current.onError(
              t("无法关闭终端进程：{value0}", { value0: String(error) }),
            );
        }
        return;
      }
      await invoke("answer_session_auth", {
        id: prompt.sessionId,
        promptId: prompt.promptId,
        answer,
        useCredential,
      });
      if (!disposed && !unmounted && !ended && challengeRef.current === prompt) {
        challengeRef.current = null;
        setChallenge((current) => current === prompt ? null : current);
        reportShellReady();
      }
    }
    answerAuthentication.current = answerAuth;
    const cancelTransfer = async () => {
      if (transferred) return;
      if (transferId !== null) {
        await invoke("cancel_session_transfer", { transferId });
        transferId = null;
      }
      moving = false;
      transferPaused = false;
      updateInputState();
      resize();
    };
    callbacks.current.onReady({
      send,
      canSendInput,
      canSendCommand,
      sendCommand,
      workingDirectory,
      search,
      clearSearch,
      focus: () => {
        if (callbacks.current.unlockSession === undefined) term.focus();
      },
      cancelTransfer,
      markTransferred: () => {
        stopActivity();
        transferred = true;
        disposed = true;
        updateInputState();
      },
      prepareTransfer: async () => {
        if (
          id === null ||
          ended ||
          disposed ||
          moving ||
          attaching ||
          challengeRef.current !== null ||
          callbacks.current.blockInput === true ||
          callbacks.current.unlockSession !== undefined ||
          reconnectPromise !== null ||
          term.termfaroTransferState.composing
        )
          throw new Error(
            t("终端正在处理输入或未完成的输出，请稍后再移动窗口。"),
          );
        const sessionId = id;
        const activityFlush = activityPending && canRecordActivity()
          ? touchActivity()
          : Promise.resolve();
        stopActivity();
        moving = true;
        const paused = new Promise<string>((resolve, reject) => {
          transferBarrier = { resolve, reject };
        });
        // A close can reject the barrier before prepare's IPC response arrives.
        void paused.catch(() => {});
        try {
          await activityFlush;
          await inputQueue;
          if (unmounted || ended) throw new Error(t("这个会话已关闭。"));
          const preparedId = await invoke<string>("prepare_session_transfer", {
            id: sessionId,
            serial,
            ...(telnet ? { protocol: "telnet" } : {}),
          });
          transferId = preparedId;
          const barrierId = await paused;
          if (barrierId !== preparedId)
            throw new Error(t("终端窗口移交状态不一致，原连接保持不变。"));
          await new Promise<void>((resolve) => term.write("", resolve));
          await inputQueue;
          if (unmounted || ended) throw new Error(t("这个会话已关闭。"));
          transferPaused = true;
          updateInputState();
          const snapshot = captureTerminalSnapshot(
            term,
            serializeAddon,
            {
              historyNonce,
              historyAvailable,
              reportedDirectory,
              shellReady: shellReadyRef.current,
            },
            t,
          );
          return { id: sessionId, serial, transferId: preparedId, snapshot };
        } catch (error) {
          try {
            await cancelTransfer();
          } catch (cancelError) {
            throw new Error(`${String(error)}\n${String(cancelError)}`);
          }
          throw error;
        } finally {
          transferBarrier = null;
        }
      },
      reconnect: () => {
        if (reconnectPromise !== null) return reconnectPromise;
        reconnectPromise = (async () => {
          if (!telnet && callbacks.current.request.kind !== "ssh")
            throw new Error(t("此会话不支持重新连接。"));
          if (moving || attaching)
            throw new Error(
              t("终端正在处理输入或未完成的输出，请稍后再移动窗口。"),
            );
          if (!callbacks.current.canReconnect())
            throw new Error(t("数据目录已切换，请从当前主机列表重新连接。"));
          const { directory } =
            await invoke<DataDirectoryInfo>("get_data_directory");
          if (unmounted) return;
          if (!callbacks.current.canReconnect())
            throw new Error(t("数据目录已切换，请从当前主机列表重新连接。"));
          setChallenge(null);
          const closing = close();
          reconnecting = true;
          callbacks.current.onReconnecting();
          await closing.catch((error) => {
            const message = t("旧连接清理失败，请关闭此标签后重新打开：{error}", {
              error: String(error),
            });
            if (!unmounted) setCleanupError(message);
            throw new Error(message);
          });
          if (unmounted) return;
          if (!callbacks.current.canReconnect())
            throw new Error(t("数据目录已切换，请从当前主机列表重新连接。"));
          expectedDirectory.current = directory;
          setConnectionRevision((revision) => revision + 1);
        })().finally(() => {
          reconnectPromise = null;
        });
        return reconnectPromise;
      },
    });
    return () => {
      unmounted = true;
      void close().catch((error) =>
        callbacks.current.onError(
          t("无法关闭终端进程：{value0}", { value0: String(error) }),
        ),
      );
      observer.disconnect();
      resizeTerminal.current = null;
      updateInput.current = null;
      if (answerAuthentication.current === answerAuth)
        answerAuthentication.current = null;
      input.dispose();
      clipboardHandler.dispose();
      directoryHandler?.dispose();
      historyHandler?.dispose();
      for (const event of physicalInputEvents)
        element.removeEventListener(event, blockPhysicalInput, true);
      stopActivity();
      for (const event of activityEvents)
        element.removeEventListener(event, handleActivity, true);
      element.removeEventListener("mousedown", handleMouseDown, true);
      leaveLink();
      term.dispose();
      terminal.current = null;
    };
  }, [props.sessionKey, connectionRevision]);
  useLayoutEffect(() => {
    updateInput.current?.();
  }, [props.blockInput]);
  useLayoutEffect(() => {
    if (!locked) return;
    inputLockEpoch.current++;
    const term = terminal.current;
    if (term === null) return;
    term.textarea!.value = "";
    term.clearSelection();
    term.blur();
    container.current!.removeAttribute("title");
  }, [locked]);
  useLayoutEffect(() => {
    if (terminal.current && container.current) {
      terminal.current.options.theme = readTerminalTheme(container.current);
    }
  }, [props.theme, props.colorScheme]);
  useLayoutEffect(() => {
    if (terminal.current) {
      terminal.current.options.fontFamily = props.fontFamily;
      terminal.current.textarea!.style.fontFamily = props.fontFamily;
      resizeTerminal.current!();
    }
  }, [props.fontFamily]);
  useEffect(() => {
    if (props.visible) {
      const frame = requestAnimationFrame(() => {
        if (!callbacks.current.visible) return;
        resizeTerminal.current?.();
        const term = terminal.current;
        if (term !== null) term.refresh(0, term.rows - 1);
        if (
          callbacks.current.active &&
          callbacks.current.unlockSession === undefined &&
          !document.activeElement?.closest(
            '[role="menu"], dialog[open], [data-session-title-editor], [data-terminal-sidebar]',
          ) &&
          !container.current!.parentElement!.contains(document.activeElement)
        )
          terminal.current?.focus();
      });
      return () => cancelAnimationFrame(frame);
    }
  }, [props.visible, props.active, locked]);
  const answerCurrentChallenge = answerAuthentication.current;
  return (
    <div className="terminal-pane" hidden={!props.visible}>
      <div
        className="terminal-canvas"
        ref={container}
        aria-label={t("交互终端")}
        inert={locked}
      />
      {!locked && cleanupError !== null && (
        <div className="terminal-cleanup-error" role="alert">{cleanupError}</div>
      )}
      {props.visible && props.unlockSession !== undefined && (
        <SessionLockOverlay
          active={props.active}
          methods={props.unlockSession.methods}
          onUnlock={props.unlockSession.onUnlock}
        />
      )}
      {props.active && props.visible && !locked &&
        challenge !== null && answerCurrentChallenge !== null && (
        <SshAuthDialog
          key={challenge.promptId}
          challenge={challenge}
          hostName={
            props.request.kind === "local"
              ? t("本地终端")
              : props.request.kind === "serial"
                ? props.request.profile.name
                : props.request.host.name
          }
          onAnswer={(answer, useCredential) =>
            answerCurrentChallenge(challenge, answer, useCredential)
          }
        />
      )}
    </div>
  );
}
