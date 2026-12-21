import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { buildSync } from "esbuild";
import ts from "typescript";
import { handleTerminalKeyEvent, isImeKeyEvent } from "./terminalKeyboard.ts";

const project = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const xterm = resolve(project, "node_modules/@xterm/xterm");
const bundle = readFileSync(resolve(xterm, "lib/xterm.js"), "utf8");
const helperSource = readFileSync(
  resolve(xterm, "src/browser/input/CompositionHelper.ts"),
  "utf8",
);
const sha256 = (content: string) =>
  createHash("sha256").update(content).digest("hex");
const patchXtermFile: (
  path: string,
  content: string,
  version: string,
) => string = (
  await import(new URL("../scripts/patch-xterm.mjs", import.meta.url).href)
).patchXtermFile;
const transferPatches = (
  await import(new URL("../scripts/patch-xterm.mjs", import.meta.url).href)
).transferPatches;
const selectionPatches = (
  await import(new URL("../scripts/patch-xterm.mjs", import.meta.url).href)
).selectionPatches as Record<string, {
  base: string;
  previous?: string;
  patched: string;
  replacements: [string, string][];
  followUps?: [string, string][];
}>;

function reverseSelection(path: string, content: string, previousOnly = false) {
  const patch = selectionPatches[path];
  assert.equal(sha256(content), patch.patched);
  const edits = previousOnly
    ? patch.followUps!
    : [...patch.replacements, ...(patch.followUps ?? [])];
  for (const [before, after] of [...edits].reverse()) {
    assert.notEqual(content.indexOf(after), -1);
    assert.equal(content.indexOf(after), content.lastIndexOf(after));
    content = content.replace(after, before);
  }
  assert.equal(sha256(content), previousOnly ? patch.previous : patch.base);
  return content;
}
const selectionBaseBundle = reverseSelection("lib/xterm.js", bundle);
const previousSelectionBundle = reverseSelection("lib/xterm.js", bundle, true);

// Reconstruct exact published bytes; the fixed hashes make these real upstream/v1 fixtures.
const patchScript = readFileSync(
  resolve(project, "scripts/patch-xterm.mjs"),
  "utf8",
);
const patchTargets = (
  await import(
    "data:text/javascript," +
      encodeURIComponent(
        patchScript.replace("const targets = {", "export const targets = {"),
      )
  )
).targets as Record<
  string,
  {
    original: string;
    previous: string;
    replacements: [string, string][];
    followUps: [string, string][];
    transfer?: [string, string][];
  }
>;
function reversePatch(
  path: string,
  content: string,
  stage: "replacements" | "followUps",
) {
  const target = patchTargets[path];
  if (stage === "followUps") {
    const transfers = (
      transferPatches as Record<
        string,
        {
          replacements: [string, string][];
          followUps?: [string, string][];
        }
      >
    )[path];
    if (transfers !== undefined)
      for (const [before, after] of [
        ...transfers.replacements,
        ...(transfers.followUps ?? []),
      ].reverse()) {
        assert.notEqual(content.indexOf(after), -1);
        assert.equal(content.indexOf(after), content.lastIndexOf(after));
        content = content.replace(after, before);
      }
  }
  for (const [before, after] of [...target[stage]].reverse()) {
    if (after === "") content += before;
    else {
      assert.notEqual(content.indexOf(after), -1);
      assert.equal(content.indexOf(after), content.lastIndexOf(after));
      content = content.replace(after, before);
    }
  }
  assert.equal(
    sha256(content),
    stage === "followUps" ? target.previous : target.original,
  );
  return content;
}
const previousBundle = reversePatch("lib/xterm.js", selectionBaseBundle, "followUps");
const previousHelper = reversePatch(
  "src/browser/input/CompositionHelper.ts",
  helperSource,
  "followUps",
);
assert.equal(
  sha256(previousBundle),
  "969a525e341c4bbe2da9564ea81a8c624a4c59fbbe782a7d9a0944189b208f4f",
);
assert.equal(
  sha256(previousHelper),
  "bda5e5b5508b43b8045abc37a8f3481788a0c887bc88fcbfb52820143c99b069",
);
const stockBundle = reversePatch(
  "lib/xterm.js",
  previousBundle,
  "replacements",
);
const stockHelper = reversePatch(
  "src/browser/input/CompositionHelper.ts",
  previousHelper,
  "replacements",
);
assert.equal(
  sha256(stockBundle),
  "1f991ac3b4b283ebf96e60ae23a00a52765dd3a2e46fa6fdda9f1aab032f7495",
);
assert.equal(
  sha256(stockHelper),
  "ae8b41615a9278b3dba36a0c09e6fb83f83b16e0a9395fe3b9ec27c230a72aa6",
);
const bundles = [stockBundle, previousBundle, bundle];
assert.equal(sha256(selectionBaseBundle), transferPatches["lib/xterm.js"].patched);
const helpers = [stockHelper, previousHelper, helperSource].map(
  (contents) =>
    buildSync({
      stdin: {
        contents: `${contents}\nexport { handlePasteEvent } from 'browser/Clipboard';`,
        resolveDir: resolve(xterm, "src/browser/input"),
        loader: "ts",
      },
      bundle: true,
      platform: "node",
      format: "cjs",
      write: false,
      nodePaths: [resolve(xterm, "src")],
      tsconfigRaw: { compilerOptions: { experimentalDecorators: true } },
      logLevel: "silent",
    }).outputFiles[0].text,
);

interface CompositionHelper {
  readonly isComposing: boolean;
  readonly isSendingComposition: boolean;
  compositionstart(): void;
  compositionupdate(event: Pick<CompositionEvent, "data">): void;
  compositionend(): void;
}
interface Core {
  textarea: HTMLTextAreaElement;
  element: HTMLElement;
  browser: { isMac: boolean; isWindows: boolean };
  _bufferService: unknown;
  optionsService: unknown;
  coreService: unknown;
  _compositionHelper: CompositionHelper;
  _keyDown(event: KeyboardEvent): boolean | undefined;
  _keyUp(event: KeyboardEvent): void;
  _keyPress(event: KeyboardEvent): boolean;
  _inputEvent(event: InputEvent): boolean;
}

function keyboardEvent(
  type: string,
  key: string,
  keyCode: number,
  options: Partial<KeyboardEvent> = {},
): KeyboardEvent {
  return {
    type,
    key,
    keyCode,
    which: keyCode,
    charCode: 0,
    isComposing: false,
    defaultPrevented: false,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    preventDefault() {
      Object.defineProperty(this, "defaultPrevented", { value: true });
    },
    stopPropagation() {},
    getModifierState() {
      return false;
    },
    ...options,
  } as KeyboardEvent;
}

function fixture(
  variant: "stock" | "previous" | "current" = "current",
  screenReaderMode = false,
) {
  const index = { stock: 0, previous: 1, current: 2 }[variant];
  let nextTimer = 0;
  const timers = new Map<number, () => void>();
  const context = vm.createContext({
    process: { title: "node" },
    navigator: {
      platform: "MacIntel",
      userAgent: "Termfaro input test",
      maxTouchPoints: 0,
    },
    setTimeout(callback: () => void) {
      timers.set(++nextTimer, callback);
      return nextTimer;
    },
    clearTimeout(id: number) {
      timers.delete(id);
    },
  });
  function load(code: string) {
    const module = { exports: {} };
    context.module = module;
    context.exports = module.exports;
    vm.runInContext(code, context);
    return module.exports;
  }
  const marker = "t.CompositionHelper=class{get isComposing()";
  const runtime = bundles[index];
  assert.notEqual(runtime.indexOf(marker), -1);
  assert.equal(runtime.indexOf(marker), runtime.lastIndexOf(marker));
  const { Terminal } = load(
    runtime.replace(
      marker,
      "t.CompositionHelper=globalThis.__TermfaroCompositionHelper=class{get isComposing()",
    ),
  ) as typeof import("@xterm/xterm");
  const CompositionHelper = context.__TermfaroCompositionHelper as new (
    ...services: unknown[]
  ) => CompositionHelper;
  const { handlePasteEvent } = load(helpers[index]) as {
    handlePasteEvent: (...services: unknown[]) => void;
  };
  const terminal = new Terminal({ screenReaderMode });
  const core = (terminal as unknown as { _core: Core })._core;
  const textarea = {
    value: "",
    style: {},
    focus() {},
  } as unknown as HTMLTextAreaElement;
  const view = {
    style: {},
    classList: { add() {}, remove() {} },
    getBoundingClientRect: () => ({ width: 24, height: 18 }),
  } as unknown as HTMLElement;
  core.textarea = textarea;
  core.element = view;
  core.browser = { isMac: true, isWindows: false };
  const helper = new CompositionHelper(
    textarea,
    view,
    core._bufferService,
    core.optionsService,
    core.coreService,
    { dimensions: { css: { cell: { width: 8, height: 18 } } } },
  );
  core._compositionHelper = helper;
  terminal.attachCustomKeyEventHandler((event) =>
    handleTerminalKeyEvent(event, () =>
      assert.fail("Unexpected terminal search"),
    ),
  );
  const sent: string[] = [];
  terminal.onData((data) => sent.push(data));
  return {
    terminal,
    core,
    textarea,
    helper,
    sent,
    flush() {
      while (timers.size > 0) {
        const [id, callback] = timers.entries().next().value!;
        timers.delete(id);
        callback();
      }
    },
    down(key: string, code = 229, options: Partial<KeyboardEvent> = {}) {
      const event = keyboardEvent("keydown", key, code, options);
      core._keyDown(event);
      return event;
    },
    up(key: string, code: number) {
      core._keyUp(keyboardEvent("keyup", key, code));
    },
    input(data: string | null, inputType = "insertText", isComposing = false) {
      return core._inputEvent({
        data,
        inputType,
        isComposing,
        composed: true,
        preventDefault() {},
        stopPropagation() {},
      } as unknown as InputEvent);
    },
    insert(data: string) {
      textarea.value += data;
      this.input(data);
    },
    nativePaste(data: string) {
      handlePasteEvent(
        {
          stopPropagation() {},
          clipboardData: {
            getData(type: string) {
              assert.equal(type, "text/plain");
              return data;
            },
          },
        },
        textarea,
        core.coreService,
        core.optionsService,
      );
    },
  };
}

type Fixture = ReturnType<typeof fixture>;

const paneSource = ts.createSourceFile(
  "TerminalPane.tsx",
  readFileSync(resolve(project, "src/components/TerminalPane.tsx"), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
function paneExpression(select: (node: ts.Node) => ts.Expression | undefined) {
  const matches: ts.Expression[] = [];
  function visit(node: ts.Node) {
    const expression = select(node);
    if (expression !== undefined) matches.push(expression);
    ts.forEachChild(node, visit);
  }
  visit(paneSource);
  assert.equal(matches.length, 1);
  return ts.transpileModule(`(${matches[0].getText(paneSource)})`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
}
const paneTerminalOptions = paneExpression((node) =>
  ts.isNewExpression(node) && node.expression.getText(paneSource) === "Terminal"
    ? node.arguments![0]
    : undefined,
);
const paneMouseDown = paneExpression((node) =>
  ts.isVariableDeclaration(node) &&
  ts.isIdentifier(node.name) &&
  node.name.text === "handleMouseDown"
    ? node.initializer
    : undefined,
);
const paneKeyHandler = paneExpression((node) =>
  ts.isCallExpression(node) &&
  node.expression.getText(paneSource) === "term.attachCustomKeyEventHandler"
    ? node.arguments[0]
    : undefined,
);

const selectionSourceRuntime = buildSync({
  stdin: {
    contents: `export { Terminal } from 'browser/public/Terminal';
      export { SelectionService } from 'browser/services/SelectionService';
      export { MouseService } from 'browser/services/MouseService';
      export { CompositionHelper } from 'browser/input/CompositionHelper';`,
    resolveDir: resolve(xterm, "src"),
    loader: "ts",
  },
  bundle: true,
  platform: "node",
  format: "cjs",
  write: false,
  nodePaths: [resolve(xterm, "src")],
  resolveExtensions: [".ts", ".d.ts", ".js"],
  tsconfigRaw: { compilerOptions: { experimentalDecorators: true } },
  logLevel: "silent",
}).outputFiles[0].text;

function selectionFixture(
  protectContextClick = true,
  variant: "current" | "previous" | "selection" | "source" = "current",
) {
  const document = new EventTarget();
  const bounds = () => ({ left: 0, top: 0, width: 640, height: 432 });
  const element = Object.assign(new EventTarget(), {
    classList: { add() {}, remove() {} },
    getBoundingClientRect: bounds,
  });
  const screen = {
    ownerDocument: document,
    getBoundingClientRect: bounds,
  };
  let selectedTextarea = "";
  const textarea = Object.assign(new EventTarget(), {
    value: "",
    style: {},
    focus() {},
    select() { selectedTextarea = this.value; },
  });
  let nextInterval = 0;
  const intervals = new Map<number, () => void>();
  const window = {
    getComputedStyle: () => ({ getPropertyValue: () => "0" }),
    requestAnimationFrame: () => 1,
    setInterval(callback: () => void) {
      intervals.set(++nextInterval, callback);
      return nextInterval;
    },
    clearInterval(id: number) { intervals.delete(id); },
  };
  const context = vm.createContext({
    module: { exports: {} },
    navigator: { platform: "MacIntel", userAgent: "AppleWebKit", maxTouchPoints: 0 },
    window, setTimeout, clearTimeout,
    transfer: undefined,
    callbacks: { current: {
      fontFamily: "monospace", active: true, visible: true,
      onSearchRequest: () => assert.fail("Unexpected search"),
    } },
    handleTerminalKeyEvent, isImeKeyEvent, fontZoom: undefined, ended: false,
    fontSize: { current: 14 },
    container: { current: element },
    readTerminalTheme: () => ({}),
    activateLink() {}, hoverLink() {}, leaveLink() {}, mac: true,
  });
  context.exports = context.module.exports;
  let runtime = { current: bundle, previous: selectionBaseBundle, selection: previousSelectionBundle, source: selectionSourceRuntime }[variant];
  if (variant !== "source") {
    for (const name of ["SelectionService", "MouseService", "CompositionHelper"]) {
      const marker = `t.${name}=class`;
      assert.notEqual(runtime.indexOf(marker), -1);
      assert.equal(runtime.indexOf(marker), runtime.lastIndexOf(marker));
      runtime = runtime.replace(marker, `t.${name}=globalThis.__${name}=class`);
    }
  }
  vm.runInContext(runtime, context);
  if (variant === "source")
    for (const name of ["SelectionService", "MouseService", "CompositionHelper"])
      context[`__${name}`] = (context.module.exports as Record<string, unknown>)[name];
  const { Terminal } = context.module.exports as typeof import("@xterm/xterm");
  const terminal = new Terminal(vm.runInContext(paneTerminalOptions, context));
  terminal.options.disableStdin = false;
  const core = (terminal as unknown as { _core: Core & {
    screenElement: unknown;
    _document: unknown;
    viewport: unknown;
    _mouseService: unknown;
    _selectionService: {
      handleMouseDown(event: Event): void;
      onRequestScrollLines(callback: (event: { amount: number; suppressScrollEvent: boolean }) => void): { dispose(): void };
    };
    _bufferService: { scrollLines(amount: number, suppressScrollEvent: boolean): void };
    _initGlobal(): void;
    bindMouse(): void;
    register<T>(service: T): T;
  } })._core;
  const render = { dimensions: { css: {
    cell: { width: 8, height: 18 }, canvas: { width: 640, height: 432 },
  } } };
  const MouseService = context.__MouseService as new (...services: unknown[]) => unknown;
  const SelectionService = context.__SelectionService as new (...services: unknown[]) => typeof core._selectionService;
  const CompositionHelper = context.__CompositionHelper as new (...services: unknown[]) => CompositionHelper;
  core.element = element as unknown as HTMLElement;
  core.textarea = textarea as unknown as HTMLTextAreaElement;
  core.screenElement = screen;
  core._document = document;
  core.viewport = {
    getLinesScrolled: (event: WheelEvent) => Math.sign(event.deltaY),
    scrollLines: (amount: number) => core._bufferService.scrollLines(amount, false),
  };
  core.browser = { isMac: true, isWindows: false };
  core._mouseService = new MouseService(render, { hasValidSize: true });
  core._selectionService = core.register(new SelectionService(
    element, screen, {}, core._bufferService, core.coreService,
    core._mouseService, core.optionsService, render, { window },
  ));
  core.register(core._selectionService.onRequestScrollLines((event) =>
    core._bufferService.scrollLines(event.amount, event.suppressScrollEvent),
  ));
  core._compositionHelper = new CompositionHelper(
    textarea, screen, core._bufferService, core.optionsService, core.coreService, render,
  );
  element.addEventListener("mousedown", (event) => core._selectionService.handleMouseDown(event));
  core._initGlobal();
  core.bindMouse();
  context.term = terminal;
  terminal.attachCustomKeyEventHandler(vm.runInContext(paneKeyHandler, context));
  vm.runInContext("var linkPress", context);
  const captureMouseDown = vm.runInContext(paneMouseDown, context) as (event: Event) => void;
  const sent: string[] = [];
  terminal.onData((data) => sent.push(data));
  return {
    terminal, sent,
    onDocumentMouseUp(listener: (event: Event) => void) {
      document.addEventListener("mouseup", listener);
    },
    onDocumentMouseMove(listener: (event: Event) => void) {
      document.addEventListener("mousemove", listener);
    },
    onElementMouseMove(listener: (event: Event) => void) {
      element.addEventListener("mousemove", listener);
    },
    dragScroll() { for (const callback of intervals.values()) callback(); },
    get activeDragTimers() { return intervals.size; },
    scroll(amount: number) { core._bufferService.scrollLines(amount, false); },
    write(data: string) { return new Promise<void>((done) => terminal.write(data, done)); },
    exit() {
      context.ended = true;
      terminal.options.disableStdin = true;
    },
    enter(options: Partial<KeyboardEvent> = {}) {
      const event = keyboardEvent("keydown", "Enter", 13, options);
      core._keyDown(event);
      return event;
    },
    mouse(type: string, col: number, row: number, options: Partial<MouseEvent & WheelEvent> = {}) {
      const event = Object.assign(new Event(type, { cancelable: true, bubbles: true }), {
        clientX: col * 8, clientY: row * 18 + 9,
        button: 0, buttons: type === "mouseup" ? 0 : 1,
        detail: 1, altKey: false, ctrlKey: false, shiftKey: false, metaKey: false,
        ...options,
      });
      // Node has no DOM tree: run capture, bound terminal listeners, then document listeners.
      if (type === "mousedown" && protectContextClick) captureMouseDown(event);
      if (!event.cancelBubble) element.dispatchEvent(event);
      if (!event.cancelBubble) document.dispatchEvent(event);
      return event;
    },
    commandCopy() {
      const key = keyboardEvent("keydown", "c", 67, { metaKey: true });
      core._keyDown(key);
      assert.equal(key.defaultPrevented, false, "Cmd+C must permit the browser copy event");
      let copied: string | undefined;
      const event = Object.assign(new Event("copy", { cancelable: true }), {
        clipboardData: { setData(type: string, value: string) {
          assert.equal(type, "text/plain"); copied = value;
        } },
      });
      element.dispatchEvent(event);
      assert.equal(event.defaultPrevented, true);
      return copied;
    },
    contextCopy(col: number, row: number, ctrlKey = false) {
      const event = this.mouse("mousedown", col, row, { button: ctrlKey ? 0 : 2, ctrlKey });
      assert.equal(event.defaultPrevented, false, "Keep the native context menu available");
      element.dispatchEvent(Object.assign(new Event("contextmenu"), {
        clientX: col * 8, clientY: row * 18 + 9, button: 2,
      }));
      return selectedTextarea;
    },
  };
}

test("真实搜索插件高亮全部命中，切换当前项并在清空时释放标记和恢复对比度", async (t) => {
  const f = selectionFixture();
  const term = f.terminal;
  t.after(() => term.dispose());
  const normalContrast = term.options.minimumContrastRatio;
  const module = { exports: {} };
  const window = { clearTimeout, setTimeout: (fn: () => void, ms: number) => setTimeout(fn, ms).unref() };
  vm.runInNewContext(readFileSync(resolve(project, "node_modules/@xterm/addon-search/lib/addon-search.js"), "utf8"), {
    module, exports: module.exports, self: {}, window, setTimeout,
  });
  const { SearchAddon } = module.exports as typeof import("@xterm/addon-search");
  const searchAddon = new SearchAddon();
  term.loadAddon(searchAddon);
  const results: { resultIndex: number; resultCount: number }[] = [];
  searchAddon.onDidChangeResults(({ resultIndex, resultCount }) =>
    results.push({ resultIndex, resultCount }));
  const decorations = paneExpression(node =>
    ts.isVariableDeclaration(node) && node.name.getText(paneSource) === "searchDecorations"
      ? node.initializer : undefined);
  const code = paneSource.text.slice(
    paneSource.text.indexOf("const normalContrast ="),
    paneSource.text.indexOf("const input = term.onData"),
  );
  const { search, clearSearch } = vm.runInNewContext(ts.transpileModule(code + "\n({search, clearSearch})", {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText, {
    term, searchAddon, searchDecorations: vm.runInNewContext(decorations),
    callbacks: { current: { visible: true } }, disposed: false,
  });
  await f.write("WARN: warn\r\n\x1b[32m中文 warn\x1b[0m");
  assert.equal(search("warn"), true);
  assert.equal(term.markers.length, 4);
  assert.equal(term.getSelection(), "WARN");
  assert.ok(term.options.minimumContrastRatio! >= 4.5);
  assert.equal(search("warn"), true);
  assert.equal(search("warn", true), true);
  assert.deepEqual(results, [
    { resultIndex: 0, resultCount: 3 }, { resultIndex: 1, resultCount: 3 },
    { resultIndex: 0, resultCount: 3 },
  ]);
  clearSearch();
  assert.equal(term.markers.length, 0);
  assert.equal(term.hasSelection(), false);
  assert.equal(term.options.minimumContrastRatio, normalContrast);
  assert.equal(search("中文", true), true);
  assert.equal(term.getSelection(), "中文");
  assert.equal(search("absent"), false);
  assert.equal(term.markers.length, 0);
  assert.deepEqual(f.sent, []);
});

test("会话结束后回车只滚动到末尾，在线时仍发送一次回车", async (t) => {
  const f = selectionFixture();
  t.after(() => f.terminal.dispose());
  await f.write("output\r\n".repeat(70));
  const buffer = f.terminal.buffer.active;
  f.scroll(-30);
  assert.ok(buffer.viewportY < buffer.baseY);
  f.enter();
  assert.equal(buffer.viewportY, buffer.baseY);
  assert.deepEqual(f.sent, ["\r"]);

  f.exit();
  await f.write("[会话已结束 · 退出码 255]\r\n");
  f.scroll(-30);
  const before = buffer.viewportY;
  assert.ok(before < buffer.baseY);
  assert.equal(f.enter({ isComposing: true }).defaultPrevented, false);
  f.enter({ shiftKey: true });
  assert.equal(buffer.viewportY, before);
  assert.equal(f.enter().defaultPrevented, true);
  assert.equal(buffer.viewportY, buffer.baseY);
  assert.deepEqual(f.sent, ["\r"]);
});

const selectionText = "起点😀 café\n第二行 e\u0301 /tmp/路径\n最終行 Ω end";
const vimScreen = "\x1b[?1049h\x1b[?1002h\x1b[?1006h" + selectionText.replaceAll("\n", "\r\n");
function dragSelection(f: ReturnType<typeof selectionFixture>, backwards = false, altKey = false) {
  const start = backwards ? [13, 2] : [0, 0];
  const end = backwards ? [0, 0] : [13, 2];
  f.mouse("mousedown", start[0], start[1], { altKey });
  f.mouse("mousemove", end[0], end[1], { altKey });
  f.mouse("mouseup", end[0], end[1], { altKey });
}

test("Vim SGR 鼠标模式中普通正反跨行选区保留完整 Unicode，Cmd+C 走原生复制且不发送", async (t) => {
  for (const backwards of [false, true]) {
    const f = selectionFixture();
    t.after(() => f.terminal.dispose());
    await f.write(vimScreen);
    assert.equal(f.terminal.buffer.active.type, "alternate");
    dragSelection(f, backwards);
    assert.equal(f.terminal.getSelection(), selectionText);
    assert.equal(f.commandCopy(), selectionText);
    assert.deepEqual(f.sent, []);
  }
});

test("Vim 选区外的右键和 Control-click 保留完整原生菜单复制，未选中的右键仍上报远端", async (t) => {
  for (const ctrlKey of [false, true]) {
    const f = selectionFixture();
    t.after(() => f.terminal.dispose());
    await f.write(vimScreen);
    dragSelection(f);
    assert.equal(f.contextCopy(32, 5, ctrlKey), selectionText);
    assert.equal(f.terminal.getSelection(), selectionText);
    assert.deepEqual(f.sent, []);
    f.terminal.clearSelection();
    f.mouse("mousedown", 32, 5, { button: ctrlKey ? 0 : 2, ctrlKey });
    assert.deepEqual(f.sent, ctrlKey ? [] : ["\x1b[<2;33;6M"]);
  }
});

test("仅禁用右键选词仍会被实际鼠标上报清空选区，生产 capture 必须保留", async (t) => {
  const f = selectionFixture(false);
  t.after(() => f.terminal.dispose());
  await f.write(vimScreen);
  dragSelection(f);
  assert.equal(f.terminal.getSelection(), selectionText);
  f.mouse("mousedown", 32, 5, { button: 2 });
  assert.deepEqual(f.sent, ["\x1b[<2;33;6M"]);
  assert.equal(f.terminal.getSelection(), "");
});

test("Option+Vim 拖动发送无 Alt 修饰的远端 SGR，退出 alternate 后恢复普通拖选和复制", async (t) => {
  const f = selectionFixture();
  t.after(() => f.terminal.dispose());
  await f.write("原始 shell\r\n");
  await f.write(vimScreen);
  dragSelection(f, false, true);
  assert.equal(f.terminal.hasSelection(), false);
  assert.deepEqual(f.sent, ["\x1b[<0;1;1M", "\x1b[<32;14;3M", "\x1b[<0;14;3m"]);
  dragSelection(f);
  await f.write("\x1b[?1002l\x1b[?1006l\x1b[?1049l");
  assert.equal(f.terminal.buffer.active.type, "normal");
  assert.equal(f.terminal.getSelection(), "");
  f.sent.length = 0;
  f.mouse("mousedown", 0, 0);
  f.mouse("mousemove", 12, 0);
  f.mouse("mouseup", 12, 0);
  assert.equal(f.commandCopy(), "原始 shell");
  assert.deepEqual(f.sent, []);
});

const nmcliText = "nmcli connection modify ens33 ipv4.method manual\nnmcli connection up ens33\nip addr show ens33";
const nmcliEnd = nmcliText.split("\n")[2].length;
const nmcliScreen = "\x1b[?1049h\x1b[?1002h\x1b[?1006h" + nmcliText.replaceAll("\n", "\r\n");

test("固定上一版真实 UMD 复现反向释放到 n 左侧却仍丢 nm，正向也漏掉最终尾部", async (t) => {
  for (const backwards of [false, true]) {
    const f = selectionFixture(true, "previous");
    t.after(() => f.terminal.dispose());
    await f.write(nmcliScreen);
    f.mouse("mousedown", backwards ? nmcliEnd : 0, backwards ? 2 : 0, { altKey: true });
    f.mouse("mousemove", backwards ? 2 : nmcliEnd - 2, backwards ? 0 : 2, { altKey: true });
    f.mouse("mouseup", backwards ? 0 : nmcliEnd, backwards ? 0 : 2, { altKey: true });
    assert.equal(f.commandCopy(), backwards ? nmcliText.slice(2) : nmcliText.slice(0, -2));
  }
});

test("固定 0.1.75 UMD 在 Vim 中无修饰拖动只有远端鼠标报告，没有可供 Cmd+C 的本地选区", async (t) => {
  const f = selectionFixture(true, "selection");
  t.after(() => f.terminal.dispose());
  await f.write(vimScreen);
  dragSelection(f);
  assert.equal(f.terminal.hasSelection(), false);
  assert.deepEqual(f.sent, ["\x1b[<0;1;1M", "\x1b[<32;14;3M", "\x1b[<0;14;3m"]);
});

test("新鼠标策略的公开选项默认关闭，未启用的 xterm 保留上游默认值", (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  assert.equal(f.terminal.options.termfaroMouseSelection, false);
  assert.equal(f.terminal.options.macOptionClickForcesSelection, false);
});

for (const variant of ["current", "source"] as const) {
  test(`${variant}: 1000/1002/1003 切换后普通拖选 echo 首字完整，ANY hover 后 Cmd+C 和右键仍可复制`, async (t) => {
    const f = selectionFixture(true, variant);
    t.after(() => f.terminal.dispose());
    assert.equal(f.terminal.options.termfaroMouseSelection, true);
    const text = "echo hello\nsystemctl status nginx\nnmcli connection show";
    const end = text.split("\n")[2].length;
    await f.write("shell saved\r\n\x1b[?1049h\x1b[H\x1b[?1006h" + text.replaceAll("\n", "\r\n"));
    for (const protocol of [1000, 1002, 1003]) {
      await f.write(`\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?${protocol}h`);
      for (const backwards of [false, true]) {
        f.mouse("mousedown", backwards ? end : 0, backwards ? 2 : 0);
        f.mouse("mousemove", backwards ? 1 : end - 1, backwards ? 0 : 2);
        f.mouse("mouseup", backwards ? 0 : end, backwards ? 0 : 2);
        f.mouse("mousemove", 32, 5, { buttons: 0 });
        assert.equal(f.commandCopy(), text);
        assert.equal(f.contextCopy(32, 5), text);
        assert.deepEqual(f.sent, [], `Protocol ${protocol} must keep unmodified drag and hover local`);
      }
    }
    await f.write("\x1b[?1003l\x1b[?1049l");
    f.mouse("mousedown", 0, 0);
    f.mouse("mousemove", 11, 0);
    f.mouse("mouseup", 11, 0);
    assert.equal(f.commandCopy(), "shell saved");
    assert.deepEqual(f.sent, []);
  });

  test(`${variant}: 真实 element→document 顺序保留拖选，按下时确定归属，中途切换 Option 不改道`, async (t) => {
    const f = selectionFixture(true, variant);
    t.after(() => f.terminal.dispose());
    await f.write(nmcliScreen + "\x1b[?1003h");
    const order: string[] = [];
    f.onElementMouseMove(() => order.push("element"));
    f.onDocumentMouseMove(() => order.push("document-before"));
    f.mouse("mousedown", 0, 0);
    f.onDocumentMouseMove(() => order.push("document-after"));
    f.mouse("mousemove", nmcliEnd, 2, { altKey: true });
    assert.deepEqual(order, ["element", "document-before"], "Local selection must stop later document mouse listeners");
    f.mouse("mouseup", nmcliEnd, 2, { altKey: true });
    assert.equal(f.commandCopy(), nmcliText);
    assert.deepEqual(f.sent, []);
    f.mouse("mousedown", 0, 0, { altKey: true });
    f.mouse("mousemove", nmcliEnd, 2);
    f.mouse("mouseup", nmcliEnd, 2);
    assert.equal(f.terminal.hasSelection(), false);
    assert.deepEqual(f.sent, ["\x1b[<0;1;1M", "\x1b[<32;19;3M", "\x1b[<0;19;3m"]);
  });

  test(`${variant}: 本地零字或单字手势释放前按 Option，不发送光标键且不清单字选区`, async (t) => {
    for (const end of [0, 1]) {
      const f = selectionFixture(true, variant);
      t.after(() => f.terminal.dispose());
      await f.write("\x1b[?1049h\x1b[?1002h\x1b[?1006hecho hello");
      f.mouse("mousedown", 0, 0);
      f.mouse("mouseup", end, 0, { altKey: true });
      assert.equal(f.terminal.getSelection(), end === 0 ? "" : "e");
      if (end === 1) assert.equal(f.commandCopy(), "e");
      assert.deepEqual(f.sent, []);
    }
  });

  test(`${variant}: Vim 的 Shift-click 扩展原本地 anchor，公开选项关闭后仍是上游 Option 强制选择`, async (t) => {
    const f = selectionFixture(true, variant);
    t.after(() => f.terminal.dispose());
    await f.write(nmcliScreen);
    f.mouse("mousedown", 0, 0);
    f.mouse("mousemove", 5, 0);
    f.mouse("mouseup", 5, 0);
    f.mouse("mousedown", nmcliEnd, 2, { shiftKey: true });
    f.mouse("mouseup", nmcliEnd, 2, { shiftKey: true });
    assert.equal(f.commandCopy(), nmcliText);
    assert.deepEqual(f.sent, []);
    f.terminal.options.termfaroMouseSelection = false;
    dragSelection(f);
    assert.equal(f.terminal.hasSelection(), false);
    assert.deepEqual(f.sent, ["\x1b[<0;1;1M", "\x1b[<32;14;3M", "\x1b[<0;14;3m"]);
    f.sent.length = 0;
    f.mouse("mousedown", 0, 0, { altKey: true });
    f.mouse("mousemove", nmcliEnd, 2, { altKey: true });
    f.mouse("mouseup", nmcliEnd, 2, { altKey: true });
    assert.equal(f.terminal.getSelection(), nmcliText);
    assert.deepEqual(f.sent, []);
  });

  test(`${variant}: 滚轮仍按原修饰键发送远端，Option hover 明确进入无 Alt 位的远端路径`, async (t) => {
    const f = selectionFixture(true, variant);
    t.after(() => f.terminal.dispose());
    await f.write(nmcliScreen + "\x1b[?1003h");
    f.mouse("wheel", 10, 1, { deltaY: 1 });
    f.mouse("wheel", 10, 1, { deltaY: 1, altKey: true });
    assert.deepEqual(f.sent, ["\x1b[<65;11;2M", "\x1b[<73;11;2M"]);
    f.sent.length = 0;
    f.mouse("mousemove", 32, 5, { buttons: 0 });
    assert.deepEqual(f.sent, []);
    f.mouse("mousemove", 32, 5, { buttons: 0, altKey: true });
    assert.deepEqual(f.sent, ["\x1b[<35;33;6M"]);
  });

  test(`${variant}: 普通拖选差异 mouseup 正反向均完整复制 nmcli，没有 mousemove 也不丢字`, async (t) => {
    for (const backwards of [false, true]) {
      for (const moved of [false, true]) {
        const f = selectionFixture(true, variant);
        t.after(() => f.terminal.dispose());
        await f.write(nmcliScreen);
        f.mouse("mousedown", backwards ? nmcliEnd : 0, backwards ? 2 : 0);
        if (moved)
          f.mouse("mousemove", backwards ? 2 : nmcliEnd - 2, backwards ? 0 : 2);
        let propagated = false;
        f.onDocumentMouseUp(() => { propagated = true; });
        f.mouse("mouseup", backwards ? 0 : nmcliEnd, backwards ? 0 : 2);
        assert.equal(propagated, true, "Finalizing selection must not swallow document mouseup");
        assert.equal(f.commandCopy(), nmcliText);
        assert.equal(f.contextCopy(32, 5), nmcliText);
        assert.deepEqual(f.sent, []);
        assert.equal(f.activeDragTimers, 0);
      }
    }
  });

  test(`${variant}: 静止及亚字符抖动的单击、双击、wrapped 三击、Shift 延伸和 Option-click 保持上一版语义`, async (t) => {
    const wrapped = "nmcli " + "abcdef".repeat(29);
    for (const gesture of ["single", "double", "triple", "shift", "option"] as const) {
      const results = [];
      for (const runtime of ["previous", variant] as const) {
        const f = selectionFixture(true, runtime);
        t.after(() => f.terminal.dispose());
        await f.write(gesture === "triple" || gesture === "shift"
          ? wrapped + "\r\nextra line"
          : "alpha beta gamma");
        if (gesture === "shift") {
          f.mouse("mousedown", 4.2, 1, { detail: 3 });
          f.mouse("mouseup", 4.3, 1);
          f.mouse("mousedown", 5.2, 3, { shiftKey: true });
          f.mouse("mouseup", 5.3, 3, { shiftKey: true });
        } else {
          const col = gesture === "triple" ? 4.2 : 7.2;
          const row = gesture === "triple" ? 1 : 0;
          f.mouse("mousedown", col, row, {
            detail: gesture === "triple" ? 3 : gesture === "double" ? 2 : 1,
            altKey: gesture === "option",
          });
          f.mouse("mouseup", col + 0.1, row, { altKey: gesture === "option" });
        }
        results.push({ selection: f.terminal.getSelection(), position: JSON.stringify(f.terminal.getSelectionPosition()), sent: f.sent });
      }
      assert.deepEqual(results[1], results[0], gesture);
      if (gesture === "double") assert.equal(results[1].selection, "beta");
      if (gesture === "triple") assert.equal(results[1].selection, wrapped);
      if (gesture === "option") assert.notEqual(results[1].sent.length, 0, "Keep native Option-click cursor movement");
    }
  });

  test(`${variant}: 其他鼠标键释放不提前终止左键拖选，返回起点不会留下旧选区`, async (t) => {
    const f = selectionFixture(true, variant);
    t.after(() => f.terminal.dispose());
    await f.write(nmcliScreen);
    f.mouse("mousedown", 0, 0);
    f.mouse("mousemove", 2, 0);
    f.mouse("mouseup", 12, 1, { button: 2 });
    assert.equal(f.activeDragTimers, 1);
    f.mouse("mouseup", nmcliEnd, 2);
    assert.equal(f.commandCopy(), nmcliText);
    assert.deepEqual(f.sent, []);
    f.mouse("mousedown", 0, 0);
    f.mouse("mousemove", 12, 1);
    f.mouse("mouseup", 0, 0);
    assert.equal(f.terminal.getSelection(), "");
  });

  test(`${variant}: 释放才跨越视口上下边界时与真实最终 mousemove 相同`, async (t) => {
    for (const below of [false, true]) {
      const results = [];
      for (const finalMove of [false, true]) {
        const f = selectionFixture(true, variant);
        t.after(() => f.terminal.dispose());
        await f.write(nmcliScreen);
        f.mouse("mousedown", below ? 0 : nmcliEnd, below ? 0 : 2);
        f.mouse("mousemove", 2, below ? 23 : 0);
        if (finalMove) f.mouse("mousemove", 2, below ? 24 : -1);
        f.mouse("mouseup", 2, below ? 24 : -1);
        results.push({ selection: f.terminal.getSelection(), position: JSON.stringify(f.terminal.getSelectionPosition()) });
        assert.equal(f.activeDragTimers, 0);
        assert.deepEqual(f.sent, []);
      }
      assert.deepEqual(results[0], results[1]);
      if (!below) assert.equal(results[0].selection, nmcliText);
    }
  });

  test(`${variant}: 真实 drag-scroll 后同位置或同越界侧微移释放不倒退末行，停止滚动计时器`, async (t) => {
    for (const jitter of [0, 0.1]) {
      const f = selectionFixture(true, variant);
      t.after(() => f.terminal.dispose());
      await f.write(Array.from({ length: 70 }, (_, i) => `row-${i} 内容`).join("\r\n"));
      f.scroll(-30);
      const beforeScroll = f.terminal.buffer.active.viewportY;
      f.mouse("mousedown", 0, 5);
      f.mouse("mousemove", 2, 24.1);
      f.dragScroll();
      assert.ok(f.terminal.buffer.active.viewportY > beforeScroll);
      const position = f.terminal.getSelectionPosition();
      const selection = f.terminal.getSelection();
      assert.equal(position!.end.y, f.terminal.buffer.active.viewportY + f.terminal.rows);
      f.mouse("mouseup", 2, 24.1 + jitter);
      assert.deepEqual(f.terminal.getSelectionPosition(), position);
      assert.equal(f.commandCopy(), selection);
      assert.equal(f.activeDragTimers, 0);
      const viewport = f.terminal.buffer.active.viewportY;
      f.dragScroll();
      assert.equal(f.terminal.buffer.active.viewportY, viewport);
    }
  });
}

function rollover(
  f: Fixture,
  timing: "tight" | "keyup" | "held" | "slow",
  first = "j",
  second = "k",
) {
  f.insert(first);
  f.down(first);
  if (timing === "keyup" || timing === "slow") f.up(first, 74);
  if (timing === "held" || timing === "slow") f.flush();
  f.insert(second);
  f.down(second);
  f.up(first, 74);
  f.up(second, 75);
  f.flush();
}

function press(
  f: Fixture,
  key: string,
  code: number,
  options: Partial<KeyboardEvent> = {},
) {
  const down = f.down(key, code, options);
  if (!down.defaultPrevented) {
    const event = keyboardEvent("keypress", key, code, {
      charCode: key.charCodeAt(0),
      ...options,
    });
    f.core._keyPress(event);
    if (!event.defaultPrevented) f.insert(key);
  }
  f.up(key, code);
}

function preedit(f: Fixture, text: string, reportedText = text) {
  const prefix = f.textarea.value;
  f.helper.compositionstart();
  f.helper.compositionupdate({ data: reportedText });
  f.textarea.value = prefix + text;
  f.input(text, "insertCompositionText", true);
}

test("固定上游 UMD 真实复现重叠按键丢失、重复及 Shift 首个标点丢失", (t) => {
  for (const [timing, expected] of [
    ["tight", ["j", "k"]],
    ["keyup", ["j", "k", "k"]],
    ["held", ["j"]],
    ["slow", ["j", "k"]],
  ] as const) {
    const f = fixture("stock");
    t.after(() => f.terminal.dispose());
    rollover(f, timing);
    assert.deepEqual(f.sent, expected, timing);
  }
  const f = fixture("stock");
  t.after(() => f.terminal.dispose());
  f.down("Shift", 16);
  f.insert("！");
  f.down("！");
  f.up("！", 49);
  f.flush();
  assert.deepEqual(f.sent, []);
});

test("修补后的真实 UMD 保留所有重叠时序，重复文字、Unicode 和 Shift 标点各发送一次", (t) => {
  for (const timing of ["tight", "keyup", "held", "slow"] as const) {
    for (const [first, second] of [
      ["j", "k"],
      ["m", "m"],
      ["中", "😀"],
      ["é", "！"],
    ]) {
      const f = fixture();
      t.after(() => f.terminal.dispose());
      rollover(f, timing, first, second);
      assert.deepEqual(f.sent, [first, second], timing);
    }
  }
  const f = fixture();
  t.after(() => f.terminal.dispose());
  f.down("Shift", 16);
  for (const data of ["！", "？", "#", '"']) {
    f.insert(data);
    f.down(data);
  }
  f.flush();
  assert.equal(f.sent.join(""), '！？#"');
});

test("229 的两种 input/keydown 顺序和无等待的千次连续输入保留原文", (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  const expected = "a1中😀".repeat(250);
  let before = false;
  for (const character of expected) {
    if (before) f.down(character);
    f.insert(character);
    if (!before) f.down(character);
    before = !before;
  }
  f.flush();
  assert.equal(f.sent.join(""), expected);
});

test("快速 229 数字后立即 Enter 不再丢字或产生旧 textarea 差分的幽灵退格", (t) => {
  for (const stock of [true, false]) {
    const f = fixture(stock ? "stock" : "current");
    t.after(() => f.terminal.dispose());
    f.down("1");
    f.insert("1");
    f.down("2");
    f.insert("2");
    f.down("Enter", 13);
    f.flush();
    assert.deepEqual(f.sent, stock ? ["\r", "\x7f"] : ["1", "2", "\r"]);
  }
});

test("普通及大写 keypress 取消原生二次插入，连发字母数字和标点不重复", (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  for (let index = 0; index < 100; index++) {
    for (const key of "abc123") press(f, key, key.toUpperCase().charCodeAt(0));
    for (const key of "XYZ")
      press(f, key, key.charCodeAt(0), { shiftKey: true });
    press(f, "!", 49, { shiftKey: true });
  }
  f.flush();
  assert.equal(f.sent.join(""), "abc123XYZ!".repeat(100));
});

test("真正的中日文组合及待提交的 insertText 保留原生候选流程，仅结束后发送一次", (t) => {
  for (const text of ["你好", "日本語", "한글"]) {
    const f = fixture();
    t.after(() => f.terminal.dispose());
    f.helper.compositionstart();
    f.down("Process", 229, { isComposing: true });
    f.helper.compositionupdate({ data: text });
    f.textarea.value = text;
    assert.equal(f.input(text, "insertCompositionText", true), false);
    assert.equal(f.input(null, "deleteContentBackward", true), false);
    f.flush();
    f.down("Enter", 13, { isComposing: true });
    assert.deepEqual(f.sent, []);
    f.helper.compositionend();
    assert.equal(f.helper.isSendingComposition, true);
    assert.equal(f.input(text), false);
    assert.deepEqual(f.sent, []);
    f.flush();
    assert.equal(f.helper.isSendingComposition, false);
    assert.deepEqual(f.sent, [text]);
    press(f, "x", 88);
    assert.deepEqual(f.sent, [text, "x"]);
  }
});

test("上一版真实补丁仍复现组合末尾立即按键丢字及新候选启动吃掉前次提交", (t) => {
  for (const next of ["Enter", "x"]) {
    const f = fixture("previous");
    t.after(() => f.terminal.dispose());
    preedit(f, "中文");
    f.helper.compositionend();
    if (next === "Enter") f.down("Enter", 13);
    else press(f, "x", 88);
    f.flush();
    assert.deepEqual(f.sent, next === "Enter" ? ["", "\r"] : ["", "x"]);
  }
  const f = fixture("previous");
  t.after(() => f.terminal.dispose());
  preedit(f, "你");
  f.helper.compositionend();
  preedit(f, "好");
  f.flush();
  assert.deepEqual(f.sent, []);
  f.helper.compositionend();
  f.flush();
  assert.deepEqual(f.sent, ["好"]);
});

test("组合范围尚无计时器更新时，紧跟 Enter、空格、箭头或普通字母仍按顺序发送全文", (t) => {
  for (const text of ["中文", "日本語", "é", "한글", "😀"]) {
    for (const [key, code, expected] of [
      ["Enter", 13, "\r"],
      [" ", 32, " "],
      ["ArrowRight", 39, "\x1b[C"],
      ["x", 88, "x"],
    ] as const) {
      const f = fixture();
      t.after(() => f.terminal.dispose());
      preedit(f, text);
      f.helper.compositionend();
      press(f, key, code);
      f.flush();
      assert.deepEqual(f.sent, [text, expected]);
    }
  }
});

test("同步结算组合后迟到的 compositionend 不再重新认领或发送相同范围", (t) => {
  for (const [key, code, expected] of [
    ["Enter", 13, "\r"],
    ["x", 88, "x"],
    ["ArrowRight", 39, "\x1b[C"],
  ] as const) {
    const f = fixture();
    t.after(() => f.terminal.dispose());
    preedit(f, "漢字");
    f.down(key, code);
    assert.deepEqual(f.sent, ["漢字", expected]);
    f.helper.compositionend();
    f.helper.compositionend();
    f.flush();
    assert.equal(f.helper.isSendingComposition, false);
    assert.deepEqual(f.sent, ["漢字", expected]);
  }
});

test("新候选开始前先结算上次提交，旧传播回调不能消费新候选或重发相同内容", (t) => {
  for (const [first, second] of [
    ["你", "好"],
    ["日", "本語"],
    ["你", "你"],
    ["각", "가"],
  ]) {
    for (const finishSecond of [true, false]) {
      const f = fixture();
      t.after(() => f.terminal.dispose());
      preedit(f, first);
      f.helper.compositionend();
      preedit(f, second);
      assert.deepEqual(f.sent, [first]);
      if (finishSecond) f.helper.compositionend();
      f.flush();
      if (!finishSecond) {
        assert.equal(f.helper.isComposing, true);
        assert.deepEqual(f.sent, [first]);
        f.helper.compositionend();
        f.flush();
      }
      assert.deepEqual(f.sent, [first, second]);
    }
  }
});

test("真正提交读取 textarea，支持 input 在 end 前后、旧组合标记、空 data 和不可靠 update 文本", (t) => {
  for (const afterEnd of [true, false]) {
    for (const oldCompositionFlag of [true, false]) {
      for (const data of ["갈", "", null]) {
        const f = fixture();
        t.after(() => f.terminal.dispose());
        f.helper.compositionstart();
        f.helper.compositionupdate({ data: "가" });
        if (afterEnd) f.helper.compositionend();
        f.textarea.value = "갈";
        f.input(data, "insertText", oldCompositionFlag);
        if (!afterEnd) f.helper.compositionend();
        assert.deepEqual(f.sent, []);
        f.flush();
        assert.deepEqual(f.sent, ["갈"]);
      }
    }
  }
});

test("取消、空组合和连续相同提交不产生空输入，也不会用内容去重吃掉第二次提交", (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  f.insert("prefix ");
  preedit(f, "取消");
  f.textarea.value = "prefix ";
  f.input(null, "deleteCompositionText", true);
  f.helper.compositionend();
  f.flush();
  f.helper.compositionstart();
  f.helper.compositionend();
  f.down("Enter", 13);
  f.flush();
  assert.deepEqual(f.sent, ["prefix ", "\r"]);
  for (const text of ["你", "你", "你"]) {
    preedit(f, text);
    f.helper.compositionend();
  }
  f.flush();
  assert.deepEqual(f.sent, ["prefix ", "\r", "你", "你", "你"]);
  preedit(f, "终");
  f.helper.compositionend();
  f.insert("2");
  f.down("2");
  f.flush();
  assert.deepEqual(f.sent, ["prefix ", "\r", "你", "你", "你", "终2"]);
  preedit(f, "前");
  f.helper.compositionend();
  const committed = f.textarea.value;
  preedit(f, "取消");
  f.textarea.value = committed;
  f.helper.compositionend();
  f.flush();
  assert.deepEqual(f.sent, ["prefix ", "\r", "你", "你", "你", "终2", "前"]);
});

test("繁忙时连续混合组合与普通键不重排，screen reader 的快速组合也只提交一次", (t) => {
  for (const screenReaderMode of [false, true]) {
    const f = fixture("current", screenReaderMode);
    t.after(() => f.terminal.dispose());
    const expected: string[] = [];
    for (let round = 0; round < 100; round++) {
      for (const text of ["é", "ü", "中", "本語", "각"]) {
        preedit(f, text);
        f.helper.compositionend();
        press(f, " ", 32);
        expected.push(text, " ");
      }
    }
    f.flush();
    assert.deepEqual(f.sent, expected);
  }
});

test("229 退格和 Delete 从同步 input 发送，普通控制键不产生第二份删除", (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  f.down("Backspace");
  assert.equal(f.input(null, "deleteContentBackward"), true);
  f.down("Delete");
  assert.equal(f.input(null, "deleteContentForward"), true);
  f.flush();
  assert.deepEqual(f.sent, ["\x7f", "\x1b[3~"]);
  const backspace = f.down("Backspace", 8);
  const forward = f.down("Delete", 46);
  assert.equal(backspace.defaultPrevented, true);
  assert.equal(forward.defaultPrevented, true);
  assert.deepEqual(f.sent, ["\x7f", "\x1b[3~", "\x7f", "\x1b[3~"]);
});

test("保留 screen reader 的可编辑 textarea、keypress 和旧式 229 差分路径", (t) => {
  const f = fixture("current", true);
  t.after(() => f.terminal.dispose());
  const event = keyboardEvent("keypress", "A", 65, { charCode: 65 });
  f.core._keyPress(event);
  assert.equal(event.defaultPrevented, false);
  f.insert("A");
  assert.deepEqual(f.sent, ["A"]);
  f.down("2");
  f.insert("2");
  f.flush();
  assert.deepEqual(f.sent, ["A", "2"]);
  assert.equal(f.textarea.value, "A2");
});

test("真实原生粘贴和 terminal.paste 保留 Unicode、控制符和括号粘贴，禁用输入或关闭后不发送", async (t) => {
  const f = fixture();
  t.after(() => f.terminal.dispose());
  const payload = "中文😀\nnext\r\n\x03\x1b[31m";
  const expected = "中文😀\rnext\r\x03\x1b[31m";
  f.terminal.paste(payload);
  f.nativePaste(payload);
  assert.equal(f.input(payload, "insertFromPaste"), false);
  assert.deepEqual(f.sent, [expected, expected]);
  const enabled = new Promise<void>((resolve) =>
    f.terminal.write("\x1b[?2004h", resolve),
  );
  f.flush();
  await enabled;
  f.terminal.paste(payload);
  f.nativePaste(payload);
  assert.equal(f.input(payload, "insertFromPaste"), false);
  const bracketed = `\x1b[200~${expected}\x1b[201~`;
  assert.deepEqual(f.sent, [expected, expected, bracketed, bracketed]);
  const previous = [...f.sent];
  f.terminal.options.disableStdin = true;
  f.insert("q");
  press(f, "x", 88);
  f.terminal.input("未发送");
  f.terminal.paste(payload);
  f.nativePaste(payload);
  f.input(null, "deleteContentBackward");
  f.helper.compositionstart();
  f.helper.compositionupdate({ data: "未提交" });
  f.textarea.value = "未提交";
  f.helper.compositionend();
  f.terminal.dispose();
  f.flush();
  assert.deepEqual(f.sent, previous);
});

test("xterm 修补只接受固定原件或已修补哈希，未知版本和改动明确失败", () => {
  const transfer = transferPatches["lib/xterm.js"];
  const legacyBundle = selectionBaseBundle
    .replaceAll("termfaroTransferState", "termatoTransferState")
    .replaceAll("termfaroRestoreCheckpoint", "termatoRestoreCheckpoint");
  assert.equal(sha256(legacyBundle), transfer.legacy);
  const previousTransferBundle = transfer.followUps.reduceRight(
    (content: string, [before, after]: [string, string]) => content.replace(after, before),
    legacyBundle,
  );
  assert.equal(sha256(previousTransferBundle), transfer.previous);
  assert.equal(patchXtermFile("lib/xterm.js", stockBundle, "5.5.0"), bundle);
  assert.equal(patchXtermFile("lib/xterm.js", previousBundle, "5.5.0"), bundle);
  assert.equal(patchXtermFile("lib/xterm.js", previousTransferBundle, "5.5.0"), bundle);
  assert.equal(patchXtermFile("lib/xterm.js", legacyBundle, "5.5.0"), bundle);
  assert.equal(patchXtermFile("lib/xterm.js", selectionBaseBundle, "5.5.0"), bundle);
  assert.equal(patchXtermFile("lib/xterm.js", bundle, "5.5.0"), bundle);
  assert.throws(
    () => patchXtermFile("lib/xterm.js", stockBundle, "6.0.0"),
    /requires/,
  );
  assert.throws(
    () => patchXtermFile("lib/xterm.js", bundle + " ", "5.5.0"),
    /SHA-256/,
  );
  assert.throws(() => patchXtermFile("__proto__", bundle, "5.5.0"), /Unknown/);
  assert.equal(bundle.includes("sourceMappingURL="), false);
  for (const [path, metadata] of Object.entries(transferPatches) as [string, { legacy?: string }][]) {
    if (metadata.legacy === undefined) continue;
    const current = readFileSync(resolve(xterm, path), "utf8");
    const transferCurrent = Object.hasOwn(selectionPatches, path) ? reverseSelection(path, current) : current;
    const legacy = transferCurrent
      .replaceAll("termfaroTransferState", "termatoTransferState")
      .replaceAll("termfaroRestoreCheckpoint", "termatoRestoreCheckpoint")
      .replaceAll("ITermfaro", "ITermato");
    assert.equal(sha256(legacy), metadata.legacy, path);
    assert.equal(patchXtermFile(path, legacy, "5.5.0"), current, path);
  }
  for (const path of Object.keys(selectionPatches)) {
    const current = readFileSync(resolve(xterm, path), "utf8");
    const base = reverseSelection(path, current);
    assert.equal(patchXtermFile(path, base, "5.5.0"), current);
    assert.equal(patchXtermFile(path, current, "5.5.0"), current);
    if (selectionPatches[path].previous !== undefined)
      assert.equal(patchXtermFile(path, reverseSelection(path, current, true), "5.5.0"), current);
    assert.throws(() => patchXtermFile(path, base + " ", "5.5.0"), /SHA-256/);
    assert.throws(() => patchXtermFile(path, current, "6.0.0"), /requires/);
  }
});
