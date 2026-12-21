import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import ts from "typescript";
import type { TerminalFontZoomAction } from "./terminalKeyboard.ts";

const paneSource = ts.createSourceFile(
  "TerminalPane.tsx",
  readFileSync(
    new URL("./components/TerminalPane.tsx", import.meta.url),
    "utf8",
  ),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
const workspaceSource = ts.createSourceFile(
  "TerminalWorkspace.tsx",
  readFileSync(
    new URL("./components/TerminalWorkspace.tsx", import.meta.url),
    "utf8",
  ),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
function productionFunction(
  source: ts.SourceFile,
  select: (node: ts.Node) => ts.Expression | undefined,
) {
  const matches: ts.Expression[] = [];
  function visit(node: ts.Node) {
    const selected = select(node);
    if (selected !== undefined) matches.push(selected);
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.equal(matches.length, 1);
  return ts.transpileModule(`(${matches[0].getText(source)})`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
}
const resizeFunction = productionFunction(paneSource, (node) =>
  ts.isVariableDeclaration(node) &&
  ts.isIdentifier(node.name) &&
  node.name.text === "resize"
    ? node.initializer
    : undefined,
);
const fontZoomHandlers = productionFunction(paneSource, (node) =>
  ts.isVariableDeclaration(node) &&
  ts.isIdentifier(node.name) &&
  node.name.text === "fontZoom"
    ? node.initializer
    : undefined,
);
const revealFunction = productionFunction(paneSource, (node) =>
  ts.isCallExpression(node) &&
  ts.isIdentifier(node.expression) &&
  node.expression.text === "useEffect" &&
  node.arguments.length === 2 &&
  ts.isArrayLiteralExpression(node.arguments[1]) &&
  node.arguments[1].elements.some(
    (element) => element.getText(paneSource) === "props.visible",
  )
    ? node.arguments[0]
    : undefined,
);
const workspaceFunction = productionFunction(workspaceSource, (node) =>
  ts.isNewExpression(node) &&
  ts.isIdentifier(node.expression) &&
  node.expression.text === "ResizeObserver"
    ? node.arguments![0]
    : undefined,
);
const xtermRuntime = readFileSync(
  new URL("../node_modules/@xterm/xterm/lib/xterm.js", import.meta.url),
  "utf8",
);
const fitRuntime = readFileSync(
  new URL("../node_modules/@xterm/addon-fit/lib/addon-fit.js", import.meta.url),
  "utf8",
);

function fixture() {
  const canvas = {
    width: 640,
    height: 432,
    get clientWidth() {
      return this.width;
    },
    get clientHeight() {
      return this.height;
    },
    parentElement: { contains: () => false },
  };
  const nativeCalls: {
    command: string;
    id: string;
    cols: number;
    rows: number;
  }[] = [];
  const refreshes: [number, number][] = [];
  const frames = new Map<number, () => void>();
  let frameId = 0;
  let fitCalls = 0;
  const props = { visible: true, active: false };
  const context = vm.createContext({
    process: { title: "node" },
    navigator: {
      platform: "MacIntel",
      userAgent: "Termfaro resize test",
      maxTouchPoints: 0,
    },
    setTimeout,
    clearTimeout,
    window: {
      getComputedStyle(element: { width: number; height: number }) {
        return {
          getPropertyValue(name: string) {
            if (name === "width") return `${element.width}px`;
            if (name === "height") return `${element.height}px`;
            return "0px";
          },
        };
      },
    },
    props,
    callbacks: { current: props },
    container: { current: canvas },
    fontSize: { current: 13 },
    DEFAULT_TERMINAL_FONT_SIZE: 13,
    MIN_TERMINAL_FONT_SIZE: 8,
    MAX_TERMINAL_FONT_SIZE: 32,
    mac: true,
    document: { activeElement: null },
    disposed: false,
    ended: false,
    moving: false,
    attaching: false,
    serial: false,
    telnet: false,
    id: "existing-session",
    lastColumns: 0,
    lastRows: 0,
    invoke(command: string, args: { id: string; cols: number; rows: number }) {
      nativeCalls.push({ command, ...args });
      return Promise.resolve();
    },
    reportError(error: unknown) {
      assert.fail(String(error));
    },
    requestAnimationFrame(callback: () => void) {
      frames.set(++frameId, callback);
      return frameId;
    },
    cancelAnimationFrame(id: number) {
      frames.delete(id);
    },
  });
  context.self = context;
  function load(runtime: string) {
    const module = { exports: {} };
    context.module = module;
    context.exports = module.exports;
    vm.runInContext(runtime, context);
    return module.exports;
  }
  const { Terminal } = load(xtermRuntime) as typeof import("@xterm/xterm");
  const { FitAddon } = load(fitRuntime) as typeof import("@xterm/addon-fit");
  const term = new Terminal({
    cols: 80,
    rows: 24,
    fontSize: 13,
    theme: { background: "#141622", foreground: "#2dcc78" },
  });
  const textarea = { style: { fontSize: "13px" } };
  Object.defineProperty(term, "textarea", { value: textarea });
  const fitAddon = new FitAddon();
  // Only layout measurements are supplied; fitting and buffer resizing use shipped runtimes.
  fitAddon.activate({
    get cols() {
      return term.cols;
    },
    get rows() {
      return term.rows;
    },
    options: term.options,
    element: { parentElement: canvas },
    _core: {
      _renderService: {
        dimensions: {
          css: {
            get cell() {
              return term.options.fontSize === 14
                ? { width: 9, height: 20 }
                : { width: 8, height: 18 };
            },
          },
        },
        clear() {},
      },
      viewport: { scrollBarWidth: 0 },
    },
    resize(cols: number, rows: number) {
      term.resize(cols, rows);
    },
  } as unknown as import("@xterm/xterm").Terminal);
  const actualFit = fitAddon.fit.bind(fitAddon);
  fitAddon.fit = () => {
    fitCalls++;
    actualFit();
  };
  context.term = term;
  context.fitAddon = fitAddon;
  context.fit = { current: fitAddon };
  context.terminal = {
    current: {
      get rows() {
        return term.rows;
      },
      refresh(start: number, end: number) {
        refreshes.push([start, end]);
      },
      focus() {
        assert.fail("Inactive pane must not take focus");
      },
    },
  };
  const resize = vm.runInContext(resizeFunction, context) as () => void;
  context.resize = resize;
  context.resizeTerminal = { current: resize };
  const fontZoom = vm.runInContext(fontZoomHandlers, context) as {
    onFontZoom(action: TerminalFontZoomAction): void;
  };
  const reveal = vm.runInContext(revealFunction, context) as () =>
    | (() => void)
    | undefined;
  return {
    canvas,
    term,
    fitAddon,
    fontZoom,
    textarea,
    props,
    context,
    nativeCalls,
    refreshes,
    resize,
    reveal,
    get fitCalls() {
      return fitCalls;
    },
    write(data: string) {
      return new Promise<void>((resolve) => term.write(data, resolve));
    },
    lines() {
      return Array.from({ length: term.rows }, (_, row) =>
        term.buffer.active.getLine(row)!.translateToString(true),
      );
    },
    flushFrame() {
      for (const [id, callback] of frames) {
        frames.delete(id);
        callback();
      }
    },
  };
}

test("真实 FitAddon 的零面积测量会把终端缩为 2×1，恢复尺寸仍丢失原屏幕行", async () => {
  const f = fixture();
  try {
    await f.write("\x1b[?1049h\x1b[HROW ONE\r\nROW TWO\r\nROW THREE");
    const before = f.lines();
    f.canvas.width = 0;
    f.canvas.height = 0;
    f.fitAddon.fit();
    assert.equal(f.term.cols, 2);
    assert.equal(f.term.rows, 1);
    f.canvas.width = 640;
    f.canvas.height = 432;
    f.fitAddon.fit();
    assert.equal(f.term.cols, 80);
    assert.equal(f.term.rows, 24);
    assert.notDeepEqual(f.lines(), before);
    assert.equal(f.lines()[0], "ROW THREE");
  } finally {
    f.term.dispose();
  }
});

test("工作区真实测量回调保留最后有效几何，不提交隐藏后的零面积", () => {
  let size = { width: 640, height: 432 };
  const original = size;
  const context = vm.createContext({
    setSize(update: (current: typeof size) => typeof size) {
      size = update(size);
    },
  });
  const measure = vm.runInContext(workspaceFunction, context) as (
    entries: { contentRect: typeof size }[],
  ) => void;
  for (const contentRect of [
    { width: 0, height: 0 },
    { width: 0, height: 432 },
    { width: 640, height: 0 },
  ]) {
    measure([{ contentRect }]);
    assert.strictEqual(size, original);
  }
  measure([{ contentRect: { width: 720, height: 500 } }]);
  assert.equal(size.width, 720);
  assert.equal(size.height, 500);
  const current = size;
  measure([{ contentRect: { width: 720, height: 500 } }]);
  assert.strictEqual(size, current);
});

test("Home 隐藏与零尺寸显露不会适配或损坏缓冲区，显露后按有效尺寸刷新", async () => {
  const f = fixture();
  try {
    await f.write("\x1b[?1049h\x1b[HROW ONE\r\nROW TWO\r\nROW THREE");
    f.resize();
    const before = f.lines();
    const palette = f.term.options.theme;
    f.props.visible = false;
    f.canvas.width = 0;
    f.canvas.height = 0;
    f.resize();
    f.props.visible = true;
    f.reveal();
    f.flushFrame();
    assert.equal(f.fitCalls, 1);
    assert.equal(f.term.cols, 80);
    assert.equal(f.term.rows, 24);
    assert.deepEqual(f.lines(), before);
    f.canvas.width = 640;
    f.canvas.height = 432;
    f.resize();
    f.reveal();
    f.flushFrame();
    assert.deepEqual(f.lines(), before);
    assert.strictEqual(f.term.options.theme, palette);
    assert.deepEqual(f.nativeCalls, [
      { command: "resize_session", id: "existing-session", cols: 80, rows: 24 },
    ]);
    assert.deepEqual(f.refreshes, [
      [0, 23],
      [0, 23],
    ]);
  } finally {
    f.term.dispose();
  }
});

test("显露时使用统一尺寸同步；隐藏测量不发送 PTY resize，取消帧不触发适配", () => {
  const f = fixture();
  try {
    f.resize();
    f.props.visible = false;
    f.canvas.width = 800;
    f.canvas.height = 540;
    f.resize();
    assert.equal(f.fitCalls, 1);
    assert.equal(f.nativeCalls.length, 1);
    f.props.visible = true;
    const cancel = f.reveal()!;
    cancel();
    f.flushFrame();
    assert.equal(f.fitCalls, 1);
    f.reveal();
    f.flushFrame();
    assert.equal(f.term.cols, 100);
    assert.equal(f.term.rows, 30);
    assert.deepEqual(f.nativeCalls[1], {
      command: "resize_session",
      id: "existing-session",
      cols: 100,
      rows: 30,
    });
    assert.deepEqual(f.refreshes, [[0, 29]]);
    assert.strictEqual(f.context.term, f.term);
  } finally {
    f.term.dispose();
  }
});

test("移交原终端或恢复目标期间冻结尺寸，取消或提交后才向原 PTY 同步新尺寸", async () => {
  for (const phase of ["moving", "attaching"]) {
    const f = fixture();
    try {
      await f.write("\x1b[?1049h\x1b[HROW ONE\r\nROW TWO\r\nROW THREE");
      const before = f.lines();
      f.context[phase] = true;
      f.canvas.width = 800;
      f.canvas.height = 540;
      f.resize();
      f.reveal();
      f.flushFrame();
      assert.equal(f.fitCalls, 0, phase);
      assert.equal(f.nativeCalls.length, 0, phase);
      assert.equal(f.term.cols, 80);
      assert.equal(f.term.rows, 24);
      assert.deepEqual(f.lines(), before);
      f.context[phase] = false;
      f.resize();
      assert.equal(f.fitCalls, 1);
      assert.deepEqual(f.nativeCalls, [
        {
          command: "resize_session",
          id: "existing-session",
          cols: 100,
          rows: 30,
        },
      ]);
    } finally {
      f.term.dispose();
    }
  }
});

test("排队的显露帧读取最新可见与焦点状态，不刷新已隐藏的窗格或抢走焦点", () => {
  const f = fixture();
  try {
    f.props.active = true;
    f.reveal();
    f.context.callbacks.current = { visible: false, active: false };
    f.flushFrame();
    assert.equal(f.fitCalls, 0);
    assert.equal(f.refreshes.length, 0);
    assert.equal(f.nativeCalls.length, 0);
    f.context.callbacks.current = { visible: true, active: false };
    f.reveal();
    f.flushFrame();
    assert.equal(f.fitCalls, 1);
    assert.deepEqual(f.refreshes, [[0, 23]]);
    assert.equal(f.nativeCalls.length, 1);
    let focused = 0;
    f.context.terminal.current.focus = () => focused++;
    f.context.callbacks.current = {
      visible: true,
      active: true,
      unlockSession: () => {},
    };
    f.reveal();
    f.flushFrame();
    assert.equal(focused, 0);
    f.context.callbacks.current = { visible: true, active: true };
    f.reveal();
    f.flushFrame();
    assert.equal(focused, 1);
  } finally {
    f.term.dispose();
  }
});

test("连接尚未启动、串口、已结束与已销毁实例不向 PTY 发送尺寸", () => {
  const f = fixture();
  try {
    f.context.id = null;
    f.resize();
    assert.equal(f.nativeCalls.length, 0);
    f.context.id = "existing-session";
    f.resize();
    assert.equal(f.nativeCalls.length, 1);
    f.canvas.width = 800;
    f.context.serial = true;
    f.resize();
    assert.equal(f.nativeCalls.length, 1);
    f.context.serial = false;
    f.context.ended = true;
    f.resize();
    assert.equal(f.nativeCalls.length, 1);
    const fits = f.fitCalls;
    f.context.disposed = true;
    f.resize();
    assert.equal(f.fitCalls, fits);
    assert.equal(f.nativeCalls.length, 1);
  } finally {
    f.term.dispose();
  }
});

test("只有可见的活动终端应用字号变化，并以新行列同步现有 PTY 一次", () => {
  const f = fixture();
  try {
    f.resize();
    f.fontZoom.onFontZoom("increase");
    f.props.active = true;
    f.props.visible = false;
    f.fontZoom.onFontZoom("increase");
    assert.equal(f.term.options.fontSize, 13);
    assert.equal(f.nativeCalls.length, 1);

    f.props.visible = true;
    f.fontZoom.onFontZoom("increase");
    f.resize();
    assert.equal(f.term.options.fontSize, 14);
    assert.equal(f.textarea.style.fontSize, "14px");
    assert.equal(f.term.cols, 71);
    assert.equal(f.term.rows, 21);
    assert.deepEqual(f.nativeCalls, [
      { command: "resize_session", id: "existing-session", cols: 80, rows: 24 },
      { command: "resize_session", id: "existing-session", cols: 71, rows: 21 },
    ]);
  } finally {
    f.term.dispose();
  }
});
