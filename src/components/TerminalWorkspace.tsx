import { useI18n } from "../I18nContext";
import {
  forwardRef,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import { Cable, GripVertical, Play, Plug, Server, Terminal, X } from "lucide-react";
import {
  layoutRects,
  type DropEdge,
  type SessionLayoutState,
} from "../sessionLayout";
import type { Session, SessionAttachment, SessionWindowController } from "../sessionTypes";
import { sessionStatusText } from "../sessionStatus";
import {
  TerminalPane,
  type TerminalController,
} from "./TerminalPane";
import { resolveAppTheme, themeKey, type ThemeId } from "../appTheme";
import { sessionTheme } from "../sessionTheme";
import { VncPane } from "./VncPane";
import "./TerminalWorkspace.css";
export type DragSource =
  | {
      kind: "group";
      groupId: string;
    }
  | {
      kind: "session";
      sessionKey: string;
    };
export interface SplitDrop {
  targetSessionKey: string;
  edge: DropEdge;
}
export interface TerminalWorkspaceHandle {
  hitTest(
    clientX: number,
    clientY: number,
  ):
    | (SplitDrop & {
        bounds: DOMRect;
      })
    | null;
}
interface Props {
  sessions: Session[];
  layout: SessionLayoutState;
  visible: boolean;
  systemDark: boolean;
  terminalTheme: ThemeId;
  fontFamily: string;
  dropTarget: SplitDrop | null;
  broadcastKeys: readonly string[];
  snippetRunKey: string | null;
  attachments: ReadonlyMap<string, SessionAttachment>;
  canCommitTransfer(transferId: string, key: string): boolean;
  onTransferError(transferId: string, message: string): void;
  onTransferCommitted(transferId: string): void;
  onFocusSession(key: string): void;
  onActivateSession(key: string): void;
  onResizeSplit(id: string, ratio: number): void;
  onClosePane(key: string): void;
  onUnlockSession(key: string): void;
  onContextMenu(key: string, x: number, y: number): void;
  onBeginPaneDrag(key: string, event: PointerEvent<HTMLElement>): void;
  onReady(key: string, controller: TerminalController): void;
  onVncReady(key: string, controller: SessionWindowController): void;
  canReconnect(key: string): boolean;
  onReconnecting(key: string): void;
  onSearchRequest(key: string): void;
  onHistoryAvailable(key: string): void;
  onCommand(key: string, command: string): void;
  onStarted(key: string): void;
  onShellReady(key: string): void;
  onShellReadyError(key: string, message: string): void;
  onLogError(message: string): void;
  onExit(key: string, code: number): void;
  onError(key: string, message: string): void;
  onLinkError(message: string): void;
  onInputError(message: string): void;
}
interface ResizeDrag {
  pointerId: number;
  id: string;
  direction: "row" | "column";
  origin: number;
  usableSize: number;
}
const dropLabels = {
  left: "在左侧分屏",
  right: "在右侧分屏",
  top: "在上方分屏",
  bottom: "在下方分屏",
} as const satisfies Record<DropEdge, string>;

function IdleSession({
  session,
  onActivate,
}: {
  session: Session;
  onActivate(key: string): void;
}) {
  const { t } = useI18n();
  const nameId = useId();
  const { request, title, key } = session;
  const local = request.kind === "local";
  const serial = request.kind === "serial";
  const Icon = local ? Terminal : serial ? Cable : Server;
  const kind = local
    ? t("本地终端")
    : serial
      ? t("串口")
      : request.kind.toUpperCase();
  const target = local
    ? request.profile?.workingDirectory
    : serial
      ? request.profile.port
      : request.host.jumpserver?.asset ?? request.host.hostname;
  const details = target ? `${kind} · ${target}` : kind;

  return (
    <div className="terminal-session-idle">
      <div className="panel terminal-idle-card">
        <div className="terminal-idle-identity">
          <span className="terminal-idle-icon" aria-hidden="true">
            <Icon size={22} />
          </span>
          <div className="terminal-idle-name">
            <strong id={nameId} className="truncate" title={title}>
              {title}
            </strong>
            {details !== title && (
              <span className="truncate" title={details}>
                {details}
              </span>
            )}
          </div>
        </div>
        <div className="terminal-idle-actions">
          <span className="terminal-idle-status">
            <span className="terminal-session-indicator idle" title={sessionStatusText(session, t)} aria-hidden="true" />
            {t(local ? "待启动" : "未连接")}
          </span>
          <button
            type="button"
            className="button primary small"
            aria-describedby={nameId}
            onClick={() => onActivate(key)}
          >
            {local ? (
              <Play size={14} aria-hidden="true" />
            ) : (
              <Plug size={14} aria-hidden="true" />
            )}
            {t(local ? "启动" : "重新连接")}
          </button>
        </div>
      </div>
    </div>
  );
}

export const TerminalWorkspace = forwardRef<TerminalWorkspaceHandle, Props>(
  function TerminalWorkspace(props, ref) {
    const { t } = useI18n();
    const workspace = useRef<HTMLDivElement>(null);
    const paneElements = useRef(new Map<string, HTMLDivElement>());
    const resizeDrag = useRef<ResizeDrag | null>(null);
    const [size, setSize] = useState({ width: 0, height: 0 });
    const [resizingId, setResizingId] = useState<string | null>(null);
    const group = props.layout.groups.find(
      (item) => item.id === props.layout.activeGroupId,
    );
    const geometry =
      group === undefined
        ? { panes: [], dividers: [] }
        : layoutRects(group.root, size.width, size.height);
    const paneRects = new Map(
      geometry.panes.map((pane) => [pane.sessionKey, pane]),
    );
    const showHeaders = geometry.panes.length > 1;
    useLayoutEffect(() => {
      const element = workspace.current!;
      const observer = new ResizeObserver(([entry]) => {
        const { width, height } = entry.contentRect;
        if (width <= 0 || height <= 0) return;
        setSize((current) =>
          current.width === width && current.height === height
            ? current
            : { width, height },
        );
      });
      observer.observe(element);
      return () => observer.disconnect();
    }, []);
    useImperativeHandle(ref, () => ({
      hitTest(clientX, clientY) {
        if (!props.visible || group === undefined) return null;
        for (const pane of geometry.panes) {
          const element = paneElements.current.get(pane.sessionKey);
          if (element === undefined) continue;
          const bounds = element.getBoundingClientRect();
          if (
            bounds.width === 0 ||
            bounds.height === 0 ||
            clientX < bounds.left ||
            clientX > bounds.right ||
            clientY < bounds.top ||
            clientY > bounds.bottom
          )
            continue;
          const distances: [DropEdge, number][] = [
            ["left", (clientX - bounds.left) / bounds.width],
            ["right", (bounds.right - clientX) / bounds.width],
            ["top", (clientY - bounds.top) / bounds.height],
            ["bottom", (bounds.bottom - clientY) / bounds.height],
          ];
          let nearest = distances[0];
          for (const distance of distances)
            if (distance[1] < nearest[1]) nearest = distance;
          return nearest[1] <= 0.3
            ? { targetSessionKey: pane.sessionKey, edge: nearest[0], bounds }
            : null;
        }
        return null;
      },
    }));
    function resize(event: PointerEvent<HTMLDivElement>) {
      const drag = resizeDrag.current;
      if (drag === null || drag.pointerId !== event.pointerId) return;
      const coordinate =
        drag.direction === "row" ? event.clientX : event.clientY;
      props.onResizeSplit(
        drag.id,
        Math.min(
          0.85,
          Math.max(0.15, (coordinate - drag.origin) / drag.usableSize),
        ),
      );
    }
    function stopResize(event: PointerEvent<HTMLDivElement>) {
      if (resizeDrag.current?.pointerId !== event.pointerId) return;
      resizeDrag.current = null;
      setResizingId(null);
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    function resizeWithKeyboard(
      event: KeyboardEvent<HTMLDivElement>,
      id: string,
      direction: "row" | "column",
      ratio: number,
    ) {
      const decrease = direction === "row" ? "ArrowLeft" : "ArrowUp";
      const increase = direction === "row" ? "ArrowRight" : "ArrowDown";
      let next: number;
      if (event.key === decrease) next = Math.max(0.15, ratio - 0.05);
      else if (event.key === increase) next = Math.min(0.85, ratio + 0.05);
      else if (event.key === "Home") next = 0.15;
      else if (event.key === "End") next = 0.85;
      else return;
      event.preventDefault();
      event.stopPropagation();
      props.onResizeSplit(id, next);
    }
    const target =
      props.dropTarget === null
        ? undefined
        : paneRects.get(props.dropTarget.targetSessionKey);
    let previewStyle: CSSProperties | undefined;
    if (target !== undefined && props.dropTarget !== null) {
      const { edge } = props.dropTarget;
      previewStyle = {
        left: target.x + (edge === "right" ? target.width / 2 : 0),
        top: target.y + (edge === "bottom" ? target.height / 2 : 0),
        width:
          edge === "left" || edge === "right" ? target.width / 2 : target.width,
        height:
          edge === "top" || edge === "bottom"
            ? target.height / 2
            : target.height,
      };
    }
    return (
      <div
        ref={workspace}
        className={`terminal-split-workspace${showHeaders ? " split" : ""}`}
        hidden={!props.visible}
        aria-label={t("终端工作区")}
      >
        {props.sessions.map((session) => {
          const pane = paneRects.get(session.key);
          const visible = props.visible && pane !== undefined;
          const active = visible && group?.focusedKey === session.key;
          const theme = sessionTheme(session, props.terminalTheme);
          const resolvedTheme = resolveAppTheme(theme, props.systemDark);
          const broadcastNumber = props.broadcastKeys.indexOf(session.key) + 1;
          const attachment = props.attachments.get(session.key);
          const terminalAttachment =
            attachment !== undefined && "snapshot" in attachment ? attachment : undefined;
          const vncAttachment =
            attachment !== undefined && "frameSize" in attachment ? attachment : undefined;
          return (
            <div
              key={session.key}
              ref={(element) => {
                if (element === null) paneElements.current.delete(session.key);
                else paneElements.current.set(session.key, element);
              }}
              className={`terminal-session-pane${active ? " focused" : ""}`}
              hidden={!visible}
              data-theme={themeKey(theme)}
              data-color-scheme={resolvedTheme.colorScheme}
              style={{
                ...resolvedTheme.style,
                colorScheme: resolvedTheme.colorScheme,
                ...(pane === undefined
                  ? undefined
                  : {
                      left: pane.x,
                      top: pane.y,
                      width: pane.width,
                      height: pane.height,
                    }),
              }}
              aria-label={session.title}
              onPointerDownCapture={(event) => {
                if (
                  event.button === 0 &&
                  !(
                    event.target instanceof Element &&
                    event.target.closest(".terminal-pane-close")
                  )
                )
                  props.onFocusSession(session.key);
              }}
              onFocusCapture={(event) => {
                if (
                  !active &&
                  !(
                    event.target instanceof Element &&
                    event.target.closest(".terminal-pane-close")
                  )
                )
                  props.onFocusSession(session.key);
              }}
            >
              <header
                className="terminal-session-header"
                hidden={!showHeaders}
                onContextMenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  props.onContextMenu(
                    session.key,
                    event.clientX,
                    event.clientY,
                  );
                }}
                onPointerDown={(event) => {
                  if (
                    event.button !== 0 ||
                    (event.target instanceof Element &&
                      event.target.closest("button"))
                  )
                    return;
                  props.onBeginPaneDrag(session.key, event);
                }}
              >
                <GripVertical size={13} aria-hidden="true" />
                <span
                  className={`terminal-session-indicator ${session.status}`}
                  title={sessionStatusText(session, t)}
                />
                {broadcastNumber > 0 && (
                  <span className="terminal-session-number">
                    {broadcastNumber}
                  </span>
                )}
                <span className="terminal-session-title">{session.title}</span>
                <button
                  type="button"
                  className="terminal-pane-close"
                  aria-label={t("关闭 {value0}", { value0: session.title })}
                  title={t("关闭终端窗格")}
                  onClick={() => props.onClosePane(session.key)}
                >
                  <X size={13} />
                </button>
              </header>
              {session.status === "idle" ? (
                <IdleSession
                  session={session}
                  onActivate={props.onActivateSession}
                />
              ) : session.request.kind === "vnc" ? (
                <VncPane
                  host={session.request.host}
                  transfer={vncAttachment}
                  expectedDirectory={session.expectedDirectory}
                  visible={visible}
                  active={active}
                  locked={session.locked}
                  canReconnect={() => props.canReconnect(session.key)}
                  onUnlock={() => props.onUnlockSession(session.key)}
                  onReconnecting={() => props.onReconnecting(session.key)}
                  onStarted={() => props.onStarted(session.key)}
                  onReady={(controller) => props.onVncReady(session.key, controller)}
                  canCommitTransfer={vncAttachment === undefined ? undefined : () =>
                    props.canCommitTransfer(vncAttachment.transferId, session.key)
                  }
                  onTransferError={vncAttachment === undefined ? undefined : (message) =>
                    props.onTransferError(vncAttachment.transferId, message)
                  }
                  onTransferCommitted={vncAttachment === undefined ? undefined : () =>
                    props.onTransferCommitted(vncAttachment.transferId)
                  }
                  onExit={(code) => props.onExit(session.key, code)}
                  onError={(message) => props.onError(session.key, message)}
                />
              ) : (
                <TerminalPane
                  sessionKey={session.key}
                  request={session.request}
                  transfer={terminalAttachment}
                  canCommitTransfer={
                    attachment === undefined
                      ? undefined
                      : () =>
                          props.canCommitTransfer(
                            attachment.transferId,
                            session.key,
                          )
                  }
                  onTransferError={
                    attachment === undefined
                      ? undefined
                      : (message) =>
                          props.onTransferError(attachment.transferId, message)
                  }
                  onTransferCommitted={
                    attachment === undefined
                      ? undefined
                      : () => props.onTransferCommitted(attachment.transferId)
                  }
                  managedAuth={session.managedAuth}
                  blockInput={props.snippetRunKey === session.key}
                  unlockSession={
                    session.locked === undefined
                      ? undefined
                      : {
                          methods: session.locked,
                          onUnlock: () => props.onUnlockSession(session.key),
                        }
                  }
                  expectedDirectory={session.expectedDirectory}
                  colorScheme={resolvedTheme.colorScheme}
                  theme={theme}
                  fontFamily={props.fontFamily}
                  visible={visible}
                  active={active}
                  onReady={(controller) =>
                    props.onReady(session.key, controller)
                  }
                  canReconnect={() => props.canReconnect(session.key)}
                  onReconnecting={() => props.onReconnecting(session.key)}
                  onSearchRequest={() => props.onSearchRequest(session.key)}
                  onHistoryAvailable={() => props.onHistoryAvailable(session.key)}
                  onCommand={(command) => props.onCommand(session.key, command)}
                  onStarted={() => props.onStarted(session.key)}
                  onShellReady={() => props.onShellReady(session.key)}
                  onAuthenticationRequested={
                    session.request.kind === "ssh" && session.request.host.jumpserverMenu === true
                      ? () => props.onFocusSession(session.key)
                      : undefined
                  }
                  onShellReadyError={(message) =>
                    props.onShellReadyError(session.key, message)
                  }
                  onLogError={props.onLogError}
                  onExit={(code) => props.onExit(session.key, code)}
                  onError={(message) => props.onError(session.key, message)}
                  onLinkError={props.onLinkError}
                  onInputError={props.onInputError}
                />
              )}
            </div>
          );
        })}
        {geometry.dividers.map((divider) => (
          <div
            key={divider.id}
            className={`terminal-split-divider ${divider.direction}${resizingId === divider.id ? " resizing" : ""}`}
            style={{
              left: divider.x,
              top: divider.y,
              width: divider.width,
              height: divider.height,
            }}
            role="separator"
            tabIndex={0}
            aria-label={
              divider.direction === "row"
                ? t("调整左右分屏")
                : t("调整上下分屏")
            }
            aria-orientation={
              divider.direction === "row" ? "vertical" : "horizontal"
            }
            aria-valuemin={15}
            aria-valuemax={85}
            aria-valuenow={Math.round(divider.ratio * 100)}
            title={t("拖动调整分屏，方向键微调")}
            onPointerDown={(event) => {
              if (
                !event.isPrimary ||
                event.button !== 0 ||
                divider.usableSize <= 0
              )
                return;
              event.preventDefault();
              event.stopPropagation();
              const coordinate =
                divider.direction === "row" ? event.clientX : event.clientY;
              resizeDrag.current = {
                pointerId: event.pointerId,
                id: divider.id,
                direction: divider.direction,
                origin: coordinate - divider.ratio * divider.usableSize,
                usableSize: divider.usableSize,
              };
              setResizingId(divider.id);
              event.currentTarget.focus();
              event.currentTarget.setPointerCapture(event.pointerId);
            }}
            onPointerMove={resize}
            onPointerUp={stopResize}
            onPointerCancel={stopResize}
            onLostPointerCapture={() => {
              resizeDrag.current = null;
              setResizingId(null);
            }}
            onKeyDown={(event) =>
              resizeWithKeyboard(
                event,
                divider.id,
                divider.direction,
                divider.ratio,
              )
            }
          />
        ))}
        {previewStyle !== undefined && props.dropTarget !== null && (
          <div
            className="terminal-split-preview"
            style={previewStyle}
            aria-hidden="true"
          >
            <span>{t(dropLabels[props.dropTarget.edge])}</span>
          </div>
        )}
      </div>
    );
  },
);
