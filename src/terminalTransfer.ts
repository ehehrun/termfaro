import type { Terminal } from "@xterm/xterm";
import type { SerializeAddon } from "@xterm/addon-serialize";
import type { MessageKey } from "./i18n";

export interface TerminalTransferSnapshot {
  cols: number;
  rows: number;
  fontSize?: number;
  data: string;
  viewportY: number;
  cursorBlink: boolean;
  cursorStyle: "block" | "underline" | "bar";
  historyNonce: string | null;
  historyAvailable: boolean;
  reportedDirectory: string | null;
  shellReady: boolean;
  checkpoint: Terminal["termfaroTransferState"]["checkpoint"];
}

export interface PreparedTerminalTransfer {
  id: string;
  serial: boolean;
  transferId: string;
  snapshot: TerminalTransferSnapshot;
}

type LocalState = Pick<
  TerminalTransferSnapshot,
  "historyNonce" | "historyAvailable" | "reportedDirectory" | "shellReady"
>;

function restoreRegion(
  top: number,
  bottom: number,
  cursorX: number,
  cursorY: number,
  cols: number,
  rows: number,
  origin: boolean,
  t: (key: MessageKey) => string,
): string {
  if (top === 0 && bottom === rows - 1 && !origin) return "";
  // CUP cannot represent the pending wrap column. Retain the original terminal until it advances.
  if (cursorX === cols)
    throw new Error(t("终端正在完成一行输出，请稍后再移动窗口。"));
  return (
    `\x1b[?6l\x1b[${top + 1};${bottom + 1}r` +
    (origin ? "\x1b[?6h" : "") +
    `\x1b[${cursorY - (origin ? top : 0) + 1};${cursorX + 1}H`
  );
}

export function captureTerminalSnapshot(
  terminal: Terminal,
  serialize: SerializeAddon,
  local: LocalState,
  t: (key: MessageKey) => string,
): TerminalTransferSnapshot {
  const state = terminal.termfaroTransferState;
  if (!state.ready || state.composing)
    throw new Error(t("终端正在处理输入或未完成的输出，请稍后再移动窗口。"));
  if (!state.charsetSupported)
    throw new Error(
      t("当前终端使用特殊字符集，请回到普通命令行后再移动窗口。"),
    );
  if (state.hasLinks)
    throw new Error(
      t("当前终端含 OSC 8 超链接，暂不支持移动窗口；原连接保持不变。"),
    );
  const { cols, rows } = terminal;
  const normal = terminal.buffer.normal;
  const active = terminal.buffer.active;
  let data = serialize.serialize();
  if (active.type === "alternate") {
    const enterAlternate = "\x1b[?1049h";
    const index = data.indexOf(enterAlternate);
    if (index === -1)
      throw new Error(t("终端备用屏快照不完整，原连接保持不变。"));
    const normalRegion = restoreRegion(
      state.normalScrollTop,
      state.normalScrollBottom,
      normal.cursorX,
      normal.cursorY,
      cols,
      rows,
      false,
      t,
    );
    data = data.slice(0, index) + normalRegion + data.slice(index);
  }
  data += restoreRegion(
    active.type === "alternate"
      ? state.alternateScrollTop
      : state.normalScrollTop,
    active.type === "alternate"
      ? state.alternateScrollBottom
      : state.normalScrollBottom,
    active.cursorX,
    active.cursorY,
    cols,
    rows,
    terminal.modes.originMode,
    t,
  );
  data += state.cursorHidden ? "\x1b[?25l" : "\x1b[?25h";
  if (state.mouseEncoding === "SGR") data += "\x1b[?1006h";
  else if (state.mouseEncoding === "SGR_PIXELS") data += "\x1b[?1016h";
  else if (state.mouseEncoding !== "DEFAULT")
    throw new Error(t("当前终端鼠标模式不支持移动窗口，原连接保持不变。"));
  return {
    cols,
    rows,
    fontSize: terminal.options.fontSize,
    data,
    viewportY: active.viewportY,
    cursorBlink: terminal.options.cursorBlink!,
    cursorStyle: terminal.options.cursorStyle!,
    checkpoint: state.checkpoint,
    ...local,
  };
}

export async function restoreTerminalSnapshot(
  terminal: Terminal,
  snapshot: TerminalTransferSnapshot,
): Promise<void> {
  terminal.options.disableStdin = true;
  terminal.resize(snapshot.cols, snapshot.rows);
  terminal.options.cursorBlink = snapshot.cursorBlink;
  terminal.options.cursorStyle = snapshot.cursorStyle;
  await new Promise<void>((resolve) => terminal.write(snapshot.data, resolve));
  terminal.termfaroRestoreCheckpoint(snapshot.checkpoint);
  terminal.scrollToLine(snapshot.viewportY);
}
