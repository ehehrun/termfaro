import { Channel, invoke } from "@tauri-apps/api/core";
import { Monitor, RotateCw } from "lucide-react";
import {
  useEffect, useId, useLayoutEffect, useRef, useState,
  type KeyboardEvent, type PointerEvent, type WheelEvent,
} from "react";
import { useI18n } from "../I18nContext";
import type { SessionUnlockMethods, SessionWindowController } from "../sessionTypes";
import type { Host } from "../types";
import { SessionLockOverlay } from "./SessionLockOverlay";
import "./VncPane.css";

type Input =
  | { kind: "key"; keysym: number; down: boolean }
  | { kind: "pointer"; x: number; y: number; buttons: number };
type Connection = {
  id: string;
  inputs: Input[];
  writing: Promise<void> | null;
  heldKeys: Set<number>;
  lastPointer: { x: number; y: number; buttons: number };
  owned: boolean;
  moving: boolean;
  ticket: string | null;
};

export interface VncAttachment {
  id: string;
  transferId: string;
  frameSize: { width: number; height: number };
  onEvent: Channel<ArrayBuffer>;
}

function createConnection(id: string, owned: boolean): Connection {
  return {
    id,
    inputs: [],
    writing: null,
    heldKeys: new Set(),
    lastPointer: { x: 0, y: 0, buttons: 0 },
    owned,
    moving: false,
    ticket: null,
  };
}

function frameRows(width: number, height: number, y: number): number {
  return Math.min(height - y, Math.floor(262_144 / (width * 4)));
}

const specialKeys = new Map([
  ["Backspace", 0xff08], ["Tab", 0xff09], ["Enter", 0xff0d],
  ["Pause", 0xff13], ["ScrollLock", 0xff14], ["Escape", 0xff1b],
  ["Home", 0xff50], ["ArrowLeft", 0xff51], ["ArrowUp", 0xff52],
  ["ArrowRight", 0xff53], ["ArrowDown", 0xff54], ["PageUp", 0xff55],
  ["PageDown", 0xff56], ["End", 0xff57], ["PrintScreen", 0xff61],
  ["Insert", 0xff63], ["ContextMenu", 0xff67], ["NumLock", 0xff7f],
  ["CapsLock", 0xffe5], ["Delete", 0xffff], ["AltGraph", 0xfe03],
]);
const modifierKeys = new Map([
  ["Shift", 0xffe1], ["Control", 0xffe3],
  ["Alt", 0xffe9], ["Meta", 0xffeb],
]);

function keysym(event: KeyboardEvent): number | undefined {
  const fixed = specialKeys.get(event.key);
  if (fixed !== undefined) return fixed;
  const modifier = modifierKeys.get(event.key);
  if (modifier !== undefined) return modifier + Number(event.location === 2);
  if (/^F(?:[1-9]|1[0-9]|2[0-4])$/.test(event.key))
    return 0xffbd + Number(event.key.slice(1));
  if (event.key.length === 0 || [...event.key].length !== 1) return;
  const codepoint = event.key.codePointAt(0)!;
  return codepoint <= 0xff ? codepoint : 0x01000000 | codepoint;
}

interface Props {
  host: Host;
  expectedDirectory?: string;
  active: boolean;
  visible: boolean;
  blockInput?: boolean;
  transfer?: VncAttachment;
  locked?: SessionUnlockMethods;
  canReconnect(): boolean;
  onUnlock(): void;
  onReconnecting(): void;
  onStarted(): void;
  onExit(code: number): void;
  onError(message: string): void;
  onReady(controller: SessionWindowController): void;
  canCommitTransfer?(): boolean;
  onTransferError?(message: string): void;
  onTransferCommitted?(): void;
}

export function VncPane(props: Props) {
  const { t } = useI18n();
  const label = useId();
  const canvas = useRef<HTMLCanvasElement>(null);
  const connection = useRef<Connection | null>(null);
  const keys = useRef(new Map<string, number>());
  const pointer = useRef({ x: 0, y: 0, buttons: 0 });
  const callbacks = useRef(props);
  useLayoutEffect(() => { callbacks.current = props; });
  const [state, setState] = useState<"starting" | "password" | "attaching" | "running" | "closed">("starting");
  const [error, setError] = useState("");
  const busy = state === "starting";
  const canInteract = props.visible && !props.blockInput && props.locked === undefined;
  const screenVisible = state === "running" || state === "attaching";

  function close(current: Connection) {
    if (connection.current !== current) return;
    connection.current = null;
    keys.current.clear();
    pointer.current.buttons = 0;
    if (!current.owned) return;
    void invoke("close_vnc_session", { id: current.id }).catch((cause) =>
      callbacks.current.onError(String(cause)),
    );
  }

  function fail(current: Connection, cause: unknown) {
    if (connection.current !== current) return;
    close(current);
    setError(String(cause));
    setState("closed");
    callbacks.current.onError(String(cause));
  }

  function send(input: Input) {
    const current = connection.current;
    if (current === null || !current.owned) return;
    const tail = current.inputs.at(-1);
    if (input.kind === "pointer" && tail?.kind === "pointer" && input.buttons === tail.buttons)
      current.inputs[current.inputs.length - 1] = input;
    else current.inputs.push(input);
    if (current.inputs.length > 128) {
      fail(current, t("VNC 输入积压，连接已关闭。"));
      return;
    }
    if (current.writing !== null) return;
    current.writing = (async () => {
      try {
        while (connection.current === current && current.inputs.length > 0) {
          const next = current.inputs.shift()!;
          if (next.kind === "pointer") current.lastPointer = next;
          else if (next.down) current.heldKeys.add(next.keysym);
          else current.heldKeys.delete(next.keysym);
          await invoke("write_vnc_session", { id: current.id, input: next });
        }
      } catch (cause) {
        fail(current, cause);
      }
    })().finally(() => { current.writing = null; });
  }

  function releasePointer() {
    if (pointer.current.buttons !== 0) {
      pointer.current.buttons = 0;
      send({ kind: "pointer", ...pointer.current });
    }
  }
  function releaseInput() {
    keys.current.clear();
    pointer.current.buttons = 0;
    const current = connection.current;
    if (current === null) return;
    // Drops queued clicks and keystrokes before sending only the necessary releases.
    current.inputs.length = 0;
    for (const symbol of current.heldKeys)
      send({ kind: "key", keysym: symbol, down: false });
    if (current.lastPointer.buttons !== 0)
      send({ kind: "pointer", ...current.lastPointer, buttons: 0 });
  }
  useLayoutEffect(() => {
    if (!canInteract || !props.active) releaseInput();
  }, [canInteract, props.active]);
  useEffect(() => {
    window.addEventListener("blur", releaseInput);
    return () => window.removeEventListener("blur", releaseInput);
  }, [state]);

  function renderFrames(current: Connection, onEvent: Channel<ArrayBuffer>) {
    const screen = canvas.current!;
    const context = screen.getContext("2d", { alpha: false });
    if (context === null) throw new Error(t("无法初始化 VNC 画面。"));
    const acknowledge = () => invoke("ack_vnc_session", { id: current.id });
    onEvent.onmessage = (buffer) => {
      if (connection.current !== current) return;
      try {
        const data = new DataView(buffer);
        const kind = data.getUint8(0);
        if (kind === 2) {
          const message = new TextDecoder().decode(new Uint8Array(buffer, 1));
          if (message !== "") fail(current, message);
          else {
            close(current);
            setState("closed");
            callbacks.current.onExit(0);
          }
          return;
        }
        const x = data.getUint16(1), y = data.getUint16(3);
        const width = data.getUint16(5), height = data.getUint16(7);
        if (kind === 0) {
          const pixels = new Uint8ClampedArray(buffer, 9);
          context.putImageData(new ImageData(pixels, width, height), x, y);
        } else if (kind === 1) {
          context.drawImage(
            screen, data.getUint16(9), data.getUint16(11), width, height,
            x, y, width, height,
          );
        } else {
          throw new Error(t("无法更新 VNC 画面。"));
        }
        void acknowledge().catch((cause) => fail(current, cause));
      } catch (cause) {
        fail(current, cause);
      }
    };
    return { screen, context, acknowledge };
  }

  async function connect(password: string | null) {
    if (connection.current !== null) return;
    const { host, expectedDirectory } = callbacks.current;
    const current = createConnection(crypto.randomUUID(), true);
    connection.current = current;
    setState("starting");
    setError("");
    try {
      const onEvent = new Channel<ArrayBuffer>();
      const { screen, acknowledge } = renderFrames(current, onEvent);
      const { width, height } = await invoke<{ width: number; height: number }>("start_vnc_session", {
      id: current.id, host, expectedDirectory, password, onEvent,
      });
      if (connection.current !== current) {
        await invoke("close_vnc_session", { id: current.id }).catch((cause) =>
          callbacks.current.onError(String(cause)),
        );
        return;
      }
      screen.width = width;
      screen.height = height;
      await acknowledge();
      if (connection.current !== current) return;
      setState("running");
      callbacks.current.onStarted();
    } catch (cause) {
      if (connection.current !== current) return;
      if (cause === "vnc-password-required" || cause === "vnc-password-invalid") {
        close(current);
        if (cause === "vnc-password-invalid") setError(t("VNC 密码错误，请重试。"));
        setState("password");
      } else fail(current, cause);
    }
  }

  async function attach(transfer: VncAttachment) {
    const current = createConnection(transfer.id, false);
    connection.current = current;
    try {
      const { screen, context } = renderFrames(current, transfer.onEvent);
      const { width, height } = transfer.frameSize;
      screen.width = width;
      screen.height = height;
      for (let y = 0; y < height; ) {
        const rows = frameRows(width, height, y);
        const pixels = await invoke<ArrayBuffer>("read_vnc_transfer_frame", {
          id: transfer.id, transferId: transfer.transferId, offset: y * width * 4,
        });
        if (connection.current !== current) return;
        context.putImageData(new ImageData(new Uint8ClampedArray(pixels), width, rows), 0, y);
        y += rows;
      }
      if (callbacks.current.canCommitTransfer?.() === false)
        throw new Error(t("会话状态已变化，已取消移动。"));
      setState("attaching");
      await invoke("commit_session_window", { transferId: transfer.transferId });
      current.owned = true;
      if (canvas.current !== null) callbacks.current.onTransferCommitted?.();
      if (connection.current !== current) {
        await invoke("close_vnc_session", { id: current.id });
        return;
      }
      setState("running");
      callbacks.current.onStarted();
    } catch (cause) {
      if (connection.current !== current && !current.owned) return;
      close(current);
      callbacks.current.onTransferError?.(String(cause));
    }
  }

  async function cancelTransfer() {
    const current = connection.current;
    if (current === null || !current.moving) return;
    try {
      if (current.ticket !== null)
        await invoke("cancel_session_transfer", { transferId: current.ticket });
    } finally {
      current.ticket = null;
      current.moving = false;
    }
  }

  async function prepareTransfer() {
    const current = connection.current;
    const { locked, blockInput } = callbacks.current;
    if (current === null || !current.owned || current.moving || locked || blockInput)
      throw new Error(t("此会话当前无法移至独立窗口。"));
    current.moving = true;
    try {
      releaseInput();
      await current.writing;
      if (connection.current !== current) throw new Error(t("这个会话已关闭。"));
      const ticket = await invoke<string>("prepare_session_transfer", {
        id: current.id, serial: false, protocol: "vnc",
      });
      current.ticket = ticket;
      if (connection.current !== current || canvas.current === null)
        throw new Error(t("这个会话已关闭。"));
      const screen = canvas.current;
      const context = screen.getContext("2d", { alpha: false })!;
      for (let y = 0; y < screen.height; ) {
        if (connection.current !== current) throw new Error(t("这个会话已关闭。"));
        const rows = frameRows(screen.width, screen.height, y);
        const pixels = context.getImageData(0, y, screen.width, rows).data;
        await invoke("write_vnc_transfer_frame", new Uint8Array(pixels.buffer), {
          headers: {
            "session-id": current.id,
            "transfer-id": ticket,
            "frame-offset": String(y * screen.width * 4),
          },
        });
        y += rows;
      }
      if (connection.current !== current) throw new Error(t("这个会话已关闭。"));
      return { transferId: ticket };
    } catch (cause) {
      if (connection.current === current) await cancelTransfer();
      else if (current.ticket !== null)
        await invoke("cancel_session_transfer", { transferId: current.ticket });
      throw cause;
    }
  }

  useEffect(() => {
    callbacks.current.onReady({
      prepareTransfer,
      cancelTransfer,
      markTransferred: () => { connection.current = null; },
      focus: () => {
        if (!callbacks.current.locked && !callbacks.current.blockInput)
          canvas.current?.focus({ preventScroll: true });
      },
    });
    if (props.transfer !== undefined) void attach(props.transfer);
    else void connect(null);
    return () => {
      if (connection.current !== null) close(connection.current);
    };
  }, []);

  function onKey(event: KeyboardEvent<HTMLCanvasElement>, down: boolean) {
    event.stopPropagation();
    if (!canInteract || state !== "running" || connection.current?.moving || event.nativeEvent.isComposing) return;
    const key = event.code || event.key;
    const held = keys.current.get(key);
    const symbol = down ? held ?? keysym(event) : held;
    if (symbol === undefined) return;
    event.preventDefault();
    if (down) keys.current.set(key, symbol);
    else keys.current.delete(key);
    send({ kind: "key", keysym: symbol, down });
  }

  function movePointer(event: PointerEvent<HTMLCanvasElement> | WheelEvent<HTMLCanvasElement>) {
    const screen = event.currentTarget;
    const bounds = screen.getBoundingClientRect();
    pointer.current = {
      x: Math.max(0, Math.min(screen.width - 1, Math.floor((event.clientX - bounds.left) * screen.width / bounds.width))),
      y: Math.max(0, Math.min(screen.height - 1, Math.floor((event.clientY - bounds.top) * screen.height / bounds.height))),
      buttons: (event.buttons & 1) | ((event.buttons & 2) << 1) | ((event.buttons & 4) >> 1),
    };
  }

  function onPointer(event: PointerEvent<HTMLCanvasElement>) {
    if (!canInteract || state !== "running" || connection.current?.moving || !event.isPrimary) return;
    if (event.type === "pointerdown") {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      event.currentTarget.setPointerCapture(event.pointerId);
    }
    movePointer(event);
    send({ kind: "pointer", ...pointer.current });
  }

  return (
    <div className="vnc-pane">
      <canvas
        ref={canvas}
        hidden={!screenVisible}
        inert={!canInteract || state !== "running"}
        tabIndex={0}
        aria-label={t("VNC 远程桌面")}
        onBlur={releaseInput}
        onKeyDown={(event) => onKey(event, true)}
        onKeyUp={(event) => onKey(event, false)}
        onPointerDown={onPointer}
        onPointerMove={onPointer}
        onPointerUp={onPointer}
        onPointerCancel={releasePointer}
        onLostPointerCapture={releasePointer}
        onContextMenu={(event) => event.preventDefault()}
        onWheel={(event) => {
          if (!canInteract || state !== "running" || connection.current?.moving) return;
          movePointer(event);
          const wheel = event.deltaY < 0 ? 8 : event.deltaY > 0 ? 16 : event.deltaX < 0 ? 32 : event.deltaX > 0 ? 64 : 0;
          if (wheel !== 0) {
            send({ kind: "pointer", ...pointer.current, buttons: pointer.current.buttons | wheel });
            send({ kind: "pointer", ...pointer.current });
          }
        }}
      />
      {!screenVisible && (
        <form
          className="panel vnc-status"
          aria-labelledby={label}
          inert={!canInteract}
          onSubmit={(event) => {
            event.preventDefault();
            if (!canInteract || busy || !props.canReconnect()) return;
            const password = state === "password"
              ? String(new FormData(event.currentTarget).get("password"))
              : null;
            event.currentTarget.reset();
            props.onReconnecting();
            connect(password);
          }}
        >
          <Monitor size={22} aria-hidden="true" />
          <strong id={label}>{t("VNC 远程桌面")}</strong>
          {state === "password" && (
            <label>
              {t("VNC 密码")}
              <input name="password" type="password" autoComplete="off" required />
            </label>
          )}
          {busy ? <span role="status">{t("正在连接…")}</span> : (
            <button type="submit" className="button primary small" disabled={!props.canReconnect()}>
              {state === "password" ? t("连接") : <><RotateCw size={14} />{t("重新连接")}</>}
            </button>
          )}
          {error !== "" && <p className="form-error" role="alert">{error}</p>}
        </form>
      )}
      {props.visible && props.locked !== undefined && (
        <SessionLockOverlay active={props.active} methods={props.locked} onUnlock={props.onUnlock} />
      )}
    </div>
  );
}
