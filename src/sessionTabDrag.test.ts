import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { newHost } from "./types.ts";
import type { Session } from "./sessionTypes";
import { sessionTheme } from "./sessionTheme.ts";
import { resolveAppAppearance } from "./appTheme.ts";
import { isImeKeyEvent } from "./terminalKeyboard.ts";
import {
  collectSessionKeys, findSessionGroup, getActiveSessionKey,
  initialSessionLayout, sessionLayoutReducer,
  type SessionLayoutAction,
} from "./sessionLayout.ts";

const source = ts.createSourceFile("App.tsx", readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const names = [
  "clearHover", "clearTerminalDrag", "tabDropAt", "showTabDrop", "scrollTerminalTabs",
  "beginTerminalDrag", "validDrop", "moveTerminalDrag", "finishTerminalDrag",
  "canOpenSessionWindow", "openSessionWindow", "cancelSessionWindowTransfer",
  "finishSessionWindowTransfer", "closeSessions", "selectGroup", "activateRestoredSession",
  "focusActiveTerminal",
];
const functions = new Map<string, string>();
let pointerEffect = "", keyboardEffect = "";
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name && names.includes(node.name.text))
    functions.set(node.name.text, node.getText(source));
  if (ts.isCallExpression(node) && node.expression.getText(source) === "useEffect") {
    const callback = node.arguments[0];
    const events: string[] = [];
    function eventsIn(child: ts.Node) {
      if (ts.isCallExpression(child) && child.expression.getText(source) === "window.addEventListener")
        events.push(child.arguments[0].getText(source));
      ts.forEachChild(child, eventsIn);
    }
    eventsIn(callback);
    if (events.includes('"pointermove"')) pointerEffect = callback.getText(source);
    if (events.includes('"keydown"')) keyboardEffect = callback.getText(source);
  }
  ts.forEachChild(node, visit);
}
visit(source);
assert.equal(functions.size, names.length);
assert.ok(pointerEffect && keyboardEffect);
const compilerOptions = { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 };
const compiled = ts.transpileModule([...functions.values()].join("\n") +
  `\nexports.api = {${names.join(",")}, pointerEffect:${pointerEffect}, keyboardEffect:${keyboardEffect}};`,
{ compilerOptions }).outputText;

class ElementStub extends EventTarget {
  dataset: Record<string, string> = {};
  parentElement: ElementStub | null = null;
  captures = new Set<number>();
  captureCalls: [string, number][] = [];
  readonly tagName: string;
  readonly attributes: Record<string, unknown>;
  constructor(tagName = "div", attributes: Record<string, unknown> = {}) {
    super(); this.tagName = tagName; this.attributes = attributes;
  }
  closest(selectors: string): ElementStub | null {
    for (let element: ElementStub | null = this; element !== null; element = element.parentElement) {
      if (selectors.split(",").some(selector => {
        const value = selector.trim();
        if (value.startsWith(".")) return String(element!.attributes.className).split(" ").includes(value.slice(1));
        if (value.startsWith("[")) return value.slice(1, -1) in element!.attributes;
        return element!.tagName === value;
      })) return element;
    }
    return null;
  }
  setPointerCapture(id: number) { this.captureCalls.push(["capture", id]); this.captures.add(id); }
  hasPointerCapture(id: number) { return this.captures.has(id); }
  releasePointerCapture(id: number) {
    assert.equal(this.captures.delete(id), true);
    this.captureCalls.push(["release", id]);
  }
}

function fixture(split = false) {
  const original: Session = {
    key: "source", title: "Original SSH", request: { kind: "ssh", host: newHost() },
    status: "running", directoryRevision: 4, history: ["pwd"], historySupported: false,
  };
  const other = { ...original, key: "other", title: "Other SSH" };
  const companion = { ...original, key: "companion", title: "Companion SSH" };
  let layout = sessionLayoutReducer(initialSessionLayout, { type: "addSession", sessionKey: original.key, groupId: "source-group" });
  if (split) layout = sessionLayoutReducer(layout, { type: "splitSession", targetKey: original.key, newKey: companion.key, edge: "right", splitId: "split" });
  layout = sessionLayoutReducer(layout, { type: "addSession", sessionKey: other.key, groupId: "other-group" });
  const state = {
    sessions: split ? [original, other, companion] : [original, other],
    calls: [] as { command: string; args: any }[],
    actions: [] as SessionLayoutAction[], notices: [] as string[], navigation: [] as string[],
    preparations: [] as string[], marks: [] as string[], cancellations: [] as string[],
    preview: null as any, tabDrop: null as any, splitDrop: null as any,
    dropTarget: null as null | { targetSessionKey: string; edge: "left" },
    moving: null as string | null,
  };
  const controllers = new Map(state.sessions.map(session => [session.key, {
    focus() {}, clearSearch() {},
    async prepareTransfer() {
      state.preparations.push(session.key);
      return { id: `native-${session.key}`, transferId: `ticket-${session.key}`, snapshot: { data: `retained-${session.key}` } };
    },
    async cancelTransfer() { state.cancellations.push(session.key); },
    markTransferred() { state.marks.push(session.key); },
  }]));
  const pointerWindow = Object.assign(new EventTarget(), { innerWidth: 1000, innerHeight: 700 });
  const frames = new Map<number, FrameRequestCallback>();
  const timers = new Map<number, { callback: () => void; delay: number }>();
  let sequence = 0;
  const tabs = ["source-group", "other-group"].map((id, index) => ({
    dataset: { sessionGroup: id },
    getBoundingClientRect: () => ({ left: 100 + index * 200, width: 200 }),
  }));
  const strip = {
    scrollLeft: 0,
    getBoundingClientRect: () => ({ left: 100, right: 900, top: 0, bottom: 48, width: 800 }),
    querySelectorAll: () => tabs,
  };
  const update = (current: any, next: any) => typeof next === "function" ? next(current) : next;
  const context: Record<string, any> = {
    exports: {}, window: pointerWindow, Element: ElementStub,
    document: { elementFromPoint: () => null },
    crypto: { randomUUID: () => `id-${++sequence}` },
    requestAnimationFrame(callback: FrameRequestCallback) { frames.set(++sequence, callback); return sequence; },
    cancelAnimationFrame(id: number) { frames.delete(id); },
    setTimeout(callback: () => void, delay: number) { timers.set(++sequence, { callback, delay }); return sequence; },
    clearTimeout(id: number) { timers.delete(id); },
    terminalDrag: { current: null }, tabHover: { current: null }, tabScrollFrame: { current: null },
    suppressTabClick: { current: false }, workspaceTabs: { current: strip },
    terminalWorkspace: { current: { hitTest(x: number, y: number) {
      return x >= 0 && x < 1000 && y >= 48 && y < 700 ? state.dropTarget : null;
    } } },
    desktop: true, sessionWindowReady: true, page: "sessions", activeSession: other.key,
    sessions: state.sessions, ready: true, workspaceLocked: false,
    dataDirectoryRevisionRef: { current: 4 }, restoreDirectories: { current: new Map([[4, "/original/store"]]) },
    saveInFlight: { current: false }, unlockInFlight: { current: false },
    broadcastInFlight: { current: false }, snippetRunInFlight: { current: false }, broadcastEpoch: { current: 0 },
    movingSessionRef: { current: null }, sessionTransfers: { current: new Map() }, sessionReturns: { current: new Map() },
    controllers: { current: controllers }, vncControllers: { current: new Map() }, layoutRef: { current: layout },
    broadcastContext: { current: { page: "sessions", ready: true, workspaceLocked: false, sessions: state.sessions } },
    sessionWindowContext: "source-context",
    sessionWindowAppearance: { current: { preferences: { theme: "system", appearance: "day" }, systemDark: true, resolvedLanguage: "zh-CN" } },
    findSessionGroup, getActiveSessionKey, collectSessionKeys, sessionTheme, resolveAppAppearance, isImeKeyEvent,
    t: (key: string) => key,
    notify: (message: string) => state.notices.push(message),
    setSessionMenu() {}, setRenameSession() {}, setMenuOpen() {}, setWorkspaceMenuOpen() {}, closeTransferDialog() {},
    setMovingSession: (key: string | null) => { state.moving = key; },
    setDragPreview: (next: any) => { state.preview = update(state.preview, next); },
    setTabDrop: (next: any) => { state.tabDrop = update(state.tabDrop, next); },
    setSplitDrop: (next: any) => { state.splitDrop = update(state.splitDrop, next); },
    setSessionAttachments() {}, setTerminalSearchHistory() {},
    setSessions(next: (sessions: Session[]) => Session[]) {
      state.sessions = next(state.sessions);
      context.sessions = state.sessions;
      context.broadcastContext.current.sessions = state.sessions;
    },
    commitLayout(action: SessionLayoutAction) {
      state.actions.push(action);
      layout = sessionLayoutReducer(layout, action);
      context.layoutRef.current = layout;
      context.activeSession = getActiveSessionKey(layout);
      return layout;
    },
    dispatchNavigation: (action: { page: string }) => state.navigation.push(action.page),
    async invoke(command: string, args: unknown) { state.calls.push({ command, args }); },
  };
  runInNewContext(compiled, context);
  const api = context.exports.api;
  context.dragHandlers = { current: { move: api.moveTerminalDrag, finish: api.finishTerminalDrag, cancel: api.clearTerminalDrag } };
  const cleanPointer = api.pointerEffect();
  const cleanKeyboard = api.keyboardEffect();
  const element = new ElementStub();
  const pointer = (type: string, x: number, y: number, pointerId = 1) => {
    pointerWindow.dispatchEvent(Object.assign(new Event(type), { clientX: x, clientY: y, pointerId }));
  };
  return {
    api, context, state, controllers, element, original, other, companion,
    layout: () => layout,
    begin(x = 150, y = 24, target = element, source: any = { kind: "group", groupId: "source-group" }) {
      api.beginTerminalDrag(source, { button: 0, pointerId: 1, clientX: x, clientY: y,
        ctrlKey: false, metaKey: false, altKey: false, target, currentTarget: element });
    },
    move: (x: number, y: number, id = 1) => pointer("pointermove", x, y, id),
    up: (x: number, y: number, id = 1) => pointer("pointerup", x, y, id),
    cancel(type: "pointercancel" | "blur" | "Escape") {
      pointerWindow.dispatchEvent(type === "Escape" ? Object.assign(new Event("keydown"), { key: "Escape", isComposing: false, keyCode: 27 }) : new Event(type));
    },
    cleanup() { cleanKeyboard(); cleanPointer(); },
  };
}

test("拖出整个viewport才移交非活动tab，复用原PTY快照且commit前保留原布局", async () => {
  const f = fixture();
  f.context.page = "hosts";
  assert.equal(f.api.canOpenSessionWindow(f.original), false);
  f.begin(); f.move(400, 100);
  assert.equal(f.state.calls.length, 0);
  f.move(1010, 150);
  assert.equal(f.state.calls.length, 0);
  f.up(1010, 150);
  await setImmediate();
  assert.deepEqual(f.element.captureCalls, [["capture", 1], ["release", 1]]);
  assert.equal(f.context.terminalDrag.current, null);
  assert.equal(f.state.preview, null);
  assert.equal(f.state.calls.length, 1);
  const request = f.state.calls[0];
  assert.equal(request.command, "open_session_window");
  assert.equal(request.args.transferId, "ticket-source");
  assert.equal(request.args.payload.session, f.original);
  assert.equal(request.args.payload.session.request, f.original.request);
  assert.equal(request.args.payload.terminal.data, "retained-source");
  assert.equal(request.args.payload.sourceDirectory, "/original/store");
  assert.equal(f.state.actions.length, 0);
  assert.equal(f.context.activeSession, f.other.key);
  assert.equal(f.state.sessions[0], f.original);
  f.api.selectGroup("source-group");
  assert.equal(f.context.activeSession, f.other.key);
  assert.deepEqual(f.state.navigation, []);
  f.api.finishSessionWindowTransfer("ticket-source");
  assert.deepEqual(f.state.marks, ["source"]);
  assert.equal(f.state.sessions.some(session => session.key === "source"), false);
  assert.equal(f.state.sessions[0], f.other);
  f.cleanup();
});

test("未跨6px或错误pointerup不移交，最终pointerup决定是否越过四个viewport边界", async () => {
  const small = fixture();
  small.begin(2, 24); small.move(-1, 24); small.up(-1, 24);
  await setImmediate();
  assert.equal(small.state.calls.length, 0);
  assert.deepEqual(small.element.captureCalls, []);
  small.cleanup();
  for (const [x, y] of [[-1, 24], [1000, 24], [150, -1], [150, 700]]) {
    const f = fixture();
    f.begin(); f.move(x, y); f.up(x, y, 2);
    assert.notEqual(f.context.terminalDrag.current, null);
    f.up(x, y); f.up(x, y);
    await setImmediate();
    assert.equal(f.state.calls.length, 1);
    assert.deepEqual(f.state.preparations, ["source"]);
    f.cleanup();
  }
  for (const [x, y] of [[0, 24], [999, 24], [20, 0], [150, 699]]) {
    const f = fixture();
    f.begin(); f.move(1010, 150); f.up(x, y);
    await setImmediate();
    assert.equal(f.state.calls.length, 0);
    f.cleanup();
  }
});

test("拖出后回到窗口沿用排序和分屏，paneheader拖出保持取消行为", async () => {
  const reorder = fixture();
  reorder.begin(); reorder.move(1010, 150); reorder.up(500, 24);
  await setImmediate();
  assert.equal(reorder.state.calls.length, 0);
  assert.equal(reorder.state.actions[0].type, "reorderGroup");
  assert.deepEqual(reorder.layout().groups.map(group => group.id), ["other-group", "source-group"]);
  reorder.cleanup();
  const split = fixture();
  split.state.dropTarget = { targetSessionKey: "other", edge: "left" };
  split.begin(); split.move(1010, 150); split.up(600, 200);
  await setImmediate();
  assert.equal(split.state.calls.length, 0);
  assert.equal(split.state.actions[0].type, "dockGroup");
  assert.deepEqual(collectSessionKeys(split.layout().groups[0].root).sort(), ["other", "source"]);
  split.cleanup();
  const pane = fixture();
  pane.context.terminalWorkspace.current.hitTest = () => ({ targetSessionKey: "other", edge: "left" });
  pane.begin(150, 100, pane.element, { kind: "session", sessionKey: "source" });
  pane.move(1010, 150); pane.up(1010, 150);
  await setImmediate();
  assert.equal(pane.state.calls.length, 0);
  assert.equal(pane.state.actions.length, 0);
  pane.cleanup();
});

test("pointercancel、blur和Escape均释放捕获，不因迟到的外部pointerup移交", async () => {
  for (const reason of ["pointercancel", "blur", "Escape"] as const) {
    const f = fixture();
    f.begin(); f.move(1010, 150); f.cancel(reason); f.up(1010, 150);
    await setImmediate();
    assert.equal(f.context.terminalDrag.current, null);
    assert.deepEqual(f.element.captureCalls, [["capture", 1], ["release", 1]]);
    assert.equal(f.state.calls.length, 0);
    assert.equal(f.state.actions.length, 0);
    f.cleanup();
  }
});

test("分屏tab只移动当前focused pane，commit后其他pane和原连接保留", async () => {
  const f = fixture(true);
  assert.equal(f.layout().groups[0].focusedKey, f.companion.key);
  f.begin(); f.move(1010, 150); f.up(1010, 150);
  await setImmediate();
  assert.deepEqual(f.state.preparations, ["companion"]);
  assert.equal(f.state.calls[0].args.payload.session, f.companion);
  assert.equal(collectSessionKeys(f.layout().groups[0].root).length, 2);
  f.api.finishSessionWindowTransfer("ticket-companion");
  assert.deepEqual(collectSessionKeys(f.layout().groups[0].root), ["source"]);
  assert.equal(f.state.sessions.find(session => session.key === "source"), f.original);
  assert.deepEqual(f.state.marks, ["companion"]);
  f.cleanup();
});

test("未运行、锁定、不支持或本地操作忙时均不移交，也不激活空闲tab产生连接", async () => {
  const changes = [
    (f: ReturnType<typeof fixture>) => { f.original.status = "idle"; },
    (f: ReturnType<typeof fixture>) => { f.original.status = "exited"; },
    (f: ReturnType<typeof fixture>) => { f.original.status = "starting"; },
    (f: ReturnType<typeof fixture>) => { f.original.locked = { pin: true, biometrics: false }; },
    (f: ReturnType<typeof fixture>) => { f.original.request = { kind: "sftp", host: newHost() }; },
    ...["desktop", "ready", "sessionWindowReady"].map(key => (f: ReturnType<typeof fixture>) => { f.context[key] = false; }),
    (f: ReturnType<typeof fixture>) => { f.context.workspaceLocked = true; },
    ...["saveInFlight", "unlockInFlight", "broadcastInFlight", "snippetRunInFlight"].map(key => (f: ReturnType<typeof fixture>) => { f.context[key].current = true; }),
    (f: ReturnType<typeof fixture>) => { f.context.dataDirectoryRevisionRef.current++; },
    (f: ReturnType<typeof fixture>) => { f.controllers.delete("source"); },
  ];
  for (const change of changes) {
    const f = fixture(); change(f);
    const status = f.original.status;
    f.begin(); f.move(1010, 150); f.up(1010, 150);
    await setImmediate();
    f.api.selectGroup("source-group");
    assert.equal(f.state.calls.length, 0);
    assert.deepEqual(f.state.preparations, []);
    assert.equal(f.state.actions.length, 0);
    assert.equal(f.original.status, status);
    f.cleanup();
  }
});

test("窗口创建失败撤销原snapshot移交，保留会话和布局，不重连", async () => {
  const f = fixture();
  f.context.invoke = async (command: string, args: unknown) => {
    f.state.calls.push({ command, args });
    throw new Error("Could not create window");
  };
  f.begin(); f.move(1010, 150); f.up(1010, 150);
  await setImmediate();
  assert.equal(f.state.calls[0].command, "open_session_window");
  assert.deepEqual(f.state.cancellations, ["source"]);
  assert.equal(f.state.sessions[0], f.original);
  assert.equal(f.state.sessions.length, 2);
  assert.equal(f.layout().groups.length, 2);
  assert.equal(f.state.moving, null);
  assert.equal(f.state.marks.length, 0);
  assert.match(f.state.notices[0], /Could not create window/);
  f.cleanup();
});

test("重命名输入与其他可编辑元素的拖选不会成为tab拖动", async () => {
  const editorModule: any = {};
  const editor = ts.transpileModule(readFileSync(new URL("./components/SessionTitleEditor.tsx", import.meta.url), "utf8"), {
    compilerOptions: { ...compilerOptions, jsx: ts.JsxEmit.ReactJSX },
  }).outputText;
  runInNewContext(editor, { exports: editorModule, require(name: string) {
    if (name === "react") return { useState: (value: string) => [value, () => {}], useRef: () => ({ current: null }), useLayoutEffect() {} };
    if (name === "react/jsx-runtime") return { jsx: (type: string, props: Record<string, unknown>) => ({ type, props }) };
    if (name === "../I18nContext") return { useI18n: () => ({ t: (key: string) => key }) };
    if (name.endsWith(".css")) return {};
    throw new Error(name);
  } });
  const input = editorModule.SessionTitleEditor({ initialTitle: "SSH", onConfirm() {}, onCancel() {} });
  const marked = new ElementStub("div", { "data-session-title-editor": true });
  const child = new ElementStub("span"); child.parentElement = marked;
  for (const target of [new ElementStub(input.type, input.props), new ElementStub("textarea"), new ElementStub("div", { contenteditable: true }), child, new ElementStub("button", { className: "close-tab" })]) {
    const f = fixture();
    f.begin(150, 24, target); f.move(1010, 150); f.up(1010, 150);
    await setImmediate();
    assert.equal(f.context.terminalDrag.current, null);
    assert.deepEqual(f.element.captureCalls, []);
    assert.equal(f.state.calls.length, 0);
    f.cleanup();
  }
});
