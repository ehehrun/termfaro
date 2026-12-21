import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { newHost } from "./types.ts";
import { sessionTheme } from "./sessionTheme.ts";
import { resolveAppAppearance } from "./appTheme.ts";
import {
  collectSessionKeys,
  getActiveSessionKey,
  findSessionGroup,
  initialSessionLayout,
  sessionLayoutReducer,
} from "./sessionLayout.ts";

const app = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
const names = [
  "canOpenSessionWindow",
  "openSessionWindow",
  "finishSessionWindowTransfer",
  "cancelSessionWindowTransfer",
  "receiveSessionReturn",
  "finishSessionReturn",
  "discardSessionReturn",
  "abortSessionReturn",
  "canReceiveSessionReturn",
  "closeSessions",
  "lockSession",
  "searchTerminalGroup",
  "clearTerminalSearch",
  "deleteTerminalSearchHistory",
];
const functions = new Map<string, string>();
let settingsListener = "";
let settingsEffect = "";
function visit(node: ts.Node) {
  if (
    ts.isFunctionDeclaration(node) &&
    node.name &&
    names.includes(node.name.text)
  )
    functions.set(node.name.text, node.getText(app));
  if (ts.isCallExpression(node) && node.expression.getText(app) === "listen") {
    if (node.arguments[0]?.getText(app) === '"open-settings"')
      settingsListener = node.arguments[1].getText(app);
  }
  if (
    ts.isCallExpression(node) &&
    node.expression.getText(app) === "useEffect" &&
    node.arguments[1]?.getText(app).includes("nativeSettingsRequested")
  )
    settingsEffect = node.arguments[0].getText(app);
  ts.forEachChild(node, visit);
}
visit(app);
assert.equal(functions.size, names.length);
assert.ok(settingsListener && settingsEffect);
const compiled = ts.transpileModule(
  [...functions.values()].join("\n") +
    `\nexports.api = {${names.join(",")}, settingsListener:${settingsListener}, settingsEffect:${settingsEffect}};`,
  {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  },
).outputText;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function fixture(kind: "ssh" | "vnc" = "ssh") {
  const host = Object.freeze({
    ...newHost(),
    id: "original-host",
    name: "原主机#名",
    ...(kind === "vnc"
      ? { protocol: kind, port: 5900 }
      : {
          username: "user#name",
          credentialId: "existing-credential",
          identityFile: "/not-read/private-key",
        }),
    theme: "nord" as const,
  });
  const session = {
    key: "same-session-key",
    title: "原会话",
    request: { kind, host },
    directoryRevision: 4,
    history: ["pwd"],
    historySupported: false,
    expectedDirectory: "/original/store",
    status: "running",
    theme: "tokyo-night",
  };
  const other = { ...session, key: "other-session", title: "另一窗格" };
  const prepared = {
    id: "same-native-id",
    serial: false,
    transferId: "ticket",
    snapshot: { data: "screen state" },
  };
  const order: string[] = [];
  const state = {
    sessions: [session, other],
    searchHistory: new Map([
      [session.key, ["source search"]],
      [other.key, ["other search"]],
    ]),
    moving: null as string | null,
    calls: [] as { command: string; args: any }[],
    attachments: new Map<string, any>(),
    navigation: [] as string[],
    notes: [] as string[],
    cancels: 0,
    marks: 0,
  };
  const controller = {
    clearSearch() {},
    prepareTransfer: async () => prepared,
    cancelTransfer: async () => {
      state.cancels++;
    },
    markTransferred: () => {
      state.marks++;
      order.push("mark");
    },
  };
  let layout = sessionLayoutReducer(initialSessionLayout, {
    type: "addSession",
    sessionKey: session.key,
    groupId: "group",
  });
  layout = sessionLayoutReducer(layout, {
    type: "splitSession",
    targetKey: session.key,
    newKey: other.key,
    edge: "right",
    splitId: "split",
  });
  const context: Record<string, any> = {
    exports: {},
    desktop: true,
    sessionWindowReady: true,
    page: "sessions",
    activeSession: session.key,
    sessionWindowContext: "origin-window-context",
    ready: true,
    workspaceLocked: false,
    dataDirectoryRevisionRef: { current: 4 },
    restoreDirectories: { current: new Map([[4, "/original/store"]]) },
    saveInFlight: { current: false },
    unlockInFlight: { current: false },
    mainWindowClosing: { current: false },
    broadcastInFlight: { current: false },
    snippetRunInFlight: { current: false },
    movingSessionRef: { current: null },
    sessionTransfers: { current: new Map() },
    sessionReturns: { current: new Map() },
    layoutRef: { current: layout },
    findSessionGroup,
    crypto: { randomUUID: () => "returned-group" },
    Channel: class {},
    controllers: { current: new Map([[session.key, controller]]) },
    vncControllers: { current: new Map() },
    broadcastEpoch: { current: 0 },
    broadcastContext: {
      current: {
        sessions: state.sessions,
        ready: true,
        workspaceLocked: false,
      },
    },
    sessionWindowAppearance: {
      current: {
        preferences: {
          theme: "system",
          appearance: "day",
          appFont: { kind: "system", family: "原字体" },
          terminalFont: { kind: "system", family: "Menlo" },
        },
        systemDark: true,
        resolvedLanguage: "ja",
      },
    },
    setMovingSession: (key: string | null) => {
      state.moving = key;
    },
    setSessionMenu: () => {},
    notify: (message: string) => state.notes.push(message),
    t: (key: string) => key,
    sessionTheme,
    resolveAppAppearance,
    invoke: async (command: string, args: any) => {
      state.calls.push({ command, args });
      return "session-window";
    },
    commitLayout: (action: Parameters<typeof sessionLayoutReducer>[1]) => {
      order.push("layout");
      layout = sessionLayoutReducer(layout, action);
      context.layoutRef.current = layout;
      return layout;
    },
    setSessions: (
      update: (value: typeof state.sessions) => typeof state.sessions,
    ) => {
      state.sessions = update(state.sessions);
      context.broadcastContext.current.sessions = state.sessions;
    },
    setTerminalSearchHistory: (
      update: (value: typeof state.searchHistory) => typeof state.searchHistory,
    ) => {
      state.searchHistory = update(state.searchHistory);
    },
    setSessionAttachments: (
      update: (current: typeof state.attachments) => typeof state.attachments,
    ) => {
      state.attachments = update(state.attachments);
    },
    nav: (page: string) => state.navigation.push(page),
    dispatchNavigation: () => {},
    focusActiveTerminal: () => {},
  };
  runInNewContext(compiled, context);
  return {
    api: context.exports.api,
    context,
    state,
    session,
    other,
    prepared,
    controller,
    order,
    layout: () => layout,
  };
}

test("独立窗口只供当前桌面、运行中的交互会话，安全操作和命令发送期间不接管", () => {
  const f = fixture();
  assert.equal(f.api.canOpenSessionWindow(f.session), true);
  for (const property of ["desktop", "sessionWindowReady", "ready"] as const) {
    f.context[property] = false;
    assert.equal(f.api.canOpenSessionWindow(f.session), false);
    f.context[property] = true;
  }
  for (const reference of [
    "saveInFlight",
    "unlockInFlight",
    "broadcastInFlight",
    "snippetRunInFlight",
  ] as const) {
    f.context[reference].current = true;
    assert.equal(f.api.canOpenSessionWindow(f.session), false);
    f.context[reference].current = false;
  }
  assert.equal(
    f.api.canOpenSessionWindow({ ...f.session, directoryRevision: 3 }),
    false,
  );
  assert.equal(
    f.api.canOpenSessionWindow({ ...f.session, status: "starting" }),
    false,
  );
  assert.equal(
    f.api.canOpenSessionWindow({ ...f.session, request: { kind: "scp" } }),
    false,
  );
  f.context.activeSession = "other-session";
  assert.equal(f.api.canOpenSessionWindow(f.session), false);
});

test("缺少解锁方式时打开系统设置，PIN 可单独锁定选中的会话", async () => {
  const f = fixture();
  let methods = { pin: false, biometrics: false };
  const pages: string[] = [];
  f.context.nav = (page: string) => pages.push(page);
  f.context.setAppearanceSettingsOpen = () => {};
  f.context.invoke = async (command: string) => {
    assert.equal(command, "session_unlock_methods");
    return methods;
  };

  await f.api.lockSession(f.session.key);
  assert.deepEqual(pages, ["settings"]);
  assert.equal(f.state.sessions[0], f.session);

  methods = { pin: true, biometrics: false };
  let cleared = 0;
  f.context.controllers.current.get(f.session.key).clearSearch = () =>
    cleared++;
  await f.api.lockSession(f.session.key);
  const locked = f.state.sessions[0];
  assert.equal("locked" in locked && locked.locked, methods);
  assert.equal(f.state.sessions[1], f.other);
  assert.equal(f.api.canOpenSessionWindow(f.state.sessions[0]), false);
  assert.equal(cleared, 1);
});

test("主窗口支持仅用 Touch ID 锁定选中的会话", async () => {
  const f = fixture();
  const methods = { pin: false, biometrics: true };
  f.context.invoke = async (command: string) => {
    assert.equal(command, "session_unlock_methods");
    return methods;
  };

  await f.api.lockSession(f.session.key);

  const locked = f.state.sessions[0];
  assert.equal("locked" in locked && locked.locked, methods);
  assert.equal(f.state.sessions[1], f.other);
});

test("移动只创建窗口，保留原Session、Host与画面；提交前原分屏完整", async () => {
  const f = fixture();
  const original = JSON.stringify(f.session);
  await f.api.openSessionWindow(f.session.key);
  assert.equal(f.state.calls.length, 1);
  const { command, args } = f.state.calls[0];
  assert.equal(command, "open_session_window");
  assert.equal(args.transferId, "ticket");
  assert.equal(args.payload.session, f.session);
  assert.equal(args.payload.sourceDirectory, "/original/store");
  assert.equal(args.payload.terminal, f.prepared.snapshot);
  assert.equal(args.payload.theme, f.session.theme);
  assert.equal(args.payload.appearance, "day");
  assert.equal(args.payload.colorScheme, "light");
  assert.equal(args.payload.language, "ja");
  assert.equal(args.payload.terminalFont.family, "Menlo");
  assert.equal(JSON.stringify(f.session), original);
  assert.equal(f.state.sessions.length, 2);
  assert.deepEqual(f.state.searchHistory.get(f.session.key), ["source search"]);
  assert.equal(f.state.marks, 0);
  assert.equal(collectSessionKeys(f.layout().groups[0].root).length, 2);
  f.api.finishSessionWindowTransfer("ticket");
  assert.deepEqual(f.order, ["mark", "layout"]);
  assert.equal(f.state.marks, 1);
  assert.equal(f.state.cancels, 0);
  assert.deepEqual(f.state.sessions, [f.other]);
  assert.equal(f.state.searchHistory.has(f.session.key), false);
  assert.deepEqual(f.state.searchHistory.get(f.other.key), ["other search"]);
  assert.deepEqual(collectSessionKeys(f.layout().groups[0].root), [
    f.other.key,
  ]);
  assert.equal(f.layout().groups[0].id, "group");
});

test("分屏搜索遍历全部窗格，非焦点命中有效，历史和清除操作不跨组", () => {
  const f = fixture();
  const { context, session, other, api } = f;
  const outside = { ...other, key: "outside" };
  context.terminalSearchKeys = collectSessionKeys(f.layout().groups[0].root);
  context.focusedSession = session;
  context.sessions = [session, { ...other, status: "exited" }, outside];
  const calls: string[] = [];
  for (const { key } of context.sessions) {
    context.controllers.current.set(key, {
      search(query: string, previous: boolean) {
        calls.push(key);
        return previous ? query === "first" && key === session.key : query === "second" && key === other.key;
      },
      clearSearch() { calls.push("clear:" + key); },
    });
  }
  assert.equal(api.searchTerminalGroup("second", false, true), true);
  assert.equal(f.state.searchHistory.get(session.key)![0], "second");
  assert.deepEqual(f.state.searchHistory.get(other.key), ["other search"]);
  assert.equal(api.searchTerminalGroup("first", true), true);
  api.clearTerminalSearch();
  assert.deepEqual(calls, [
    session.key, other.key, session.key, other.key, "clear:" + session.key, "clear:" + other.key,
  ]);
  for (const skip of [{ locked: { pin: true } }, { status: "idle" }, { request: { kind: "vnc" } }]) {
    calls.length = 0;
    context.sessions[1] = { ...other, ...skip };
    assert.equal(api.searchTerminalGroup("second", false), false);
    assert.deepEqual(calls, [session.key]);
  }
  calls.length = 0;
  context.workspaceLocked = true;
  assert.equal(api.searchTerminalGroup("first", true), false);
  assert.deepEqual(calls, []);
});

test("逐条和批量删除搜索历史只影响指定会话", () => {
  const f = fixture();
  f.state.searchHistory.set(f.session.key, ["one", "two", "three", "four"]);
  f.api.deleteTerminalSearchHistory(f.session.key, ["two"]);
  assert.deepEqual(f.state.searchHistory.get(f.session.key), [
    "one",
    "three",
    "four",
  ]);
  f.api.deleteTerminalSearchHistory(f.session.key, ["four", "one"]);
  assert.deepEqual(f.state.searchHistory.get(f.session.key), ["three"]);
  f.api.deleteTerminalSearchHistory(f.session.key, ["three"]);
  assert.equal(f.state.searchHistory.has(f.session.key), false);
  assert.deepEqual(f.state.searchHistory.get(f.other.key), ["other search"]);
});

test("窗口创建失败会撤销移交，保留原连接和窗格", async () => {
  const f = fixture();
  f.context.invoke = async () => {
    throw new Error("native window creation failed");
  };
  await f.api.openSessionWindow(f.session.key);
  assert.equal(f.state.cancels, 1);
  assert.equal(f.state.marks, 0);
  assert.equal(f.state.sessions.length, 2);
  assert.equal(f.state.moving, null);
  assert.match(f.state.notes[0], /native window creation failed/);
});

test("排空期间目录或控制器改变会取消，未打开新窗口也未删除原会话", async () => {
  for (const change of ["directory", "controller"] as const) {
    const f = fixture();
    const pending = deferred<typeof f.prepared>();
    f.controller.prepareTransfer = () => pending.promise;
    const moving = f.api.openSessionWindow(f.session.key);
    if (change === "directory") f.context.dataDirectoryRevisionRef.current++;
    else f.context.controllers.current.delete(f.session.key);
    pending.resolve(f.prepared);
    await moving;
    assert.equal(f.state.calls.length, 0);
    assert.equal(f.state.cancels, 1);
    assert.equal(f.state.sessions.length, 2);
    assert.match(f.state.notes[0], /会话状态已变化/);
  }
});

test("双击不会产生第二张移交票据，早到提交也只移除源窗格一次", async () => {
  const f = fixture();
  const pending = deferred<typeof f.prepared>();
  let preparations = 0;
  f.controller.prepareTransfer = () => {
    preparations++;
    return pending.promise;
  };
  const moving = f.api.openSessionWindow(f.session.key);
  await f.api.openSessionWindow(f.session.key);
  assert.equal(preparations, 1);
  f.context.invoke = async (command: string, args: any) => {
    f.state.calls.push({ command, args });
    f.api.finishSessionWindowTransfer(args.transferId);
    return "session-window";
  };
  pending.resolve(f.prepared);
  await moving;
  f.api.finishSessionWindowTransfer("ticket");
  assert.equal(f.state.marks, 1);
  assert.equal(f.state.calls.length, 1);
  assert.equal(f.state.cancels, 0);
  assert.deepEqual(f.state.sessions, [f.other]);
});

test("目标取消或超时只回滚当前票据，晚到取消不影响已移交的连接", async () => {
  const f = fixture();
  await f.api.openSessionWindow(f.session.key);
  await f.api.cancelSessionWindowTransfer("not-this-transfer", "unrelated");
  assert.equal(f.state.cancels, 0);
  await f.api.cancelSessionWindowTransfer("ticket", "target closed");
  assert.equal(f.state.cancels, 1);
  assert.equal(f.state.marks, 0);
  assert.equal(f.state.sessions.length, 2);
  assert.match(f.state.notes[0], /target closed/);
  await f.api.openSessionWindow(f.session.key);
  f.api.finishSessionWindowTransfer("ticket");
  await f.api.cancelSessionWindowTransfer("ticket", "late cancellation");
  assert.equal(f.state.cancels, 1);
  assert.equal(f.state.marks, 1);
});

function returnedClaim(f: ReturnType<typeof fixture>) {
  const returned = { ...f.session, key: "returned-session", directoryRevision: 8 };
  const claim = {
    id: f.prepared.id,
    serial: f.prepared.serial,
    transferId: f.prepared.transferId,
    accessBlocked: false,
    payload: {
      session: returned,
      sourceContext: "previous-main-window",
      sourceDirectory: "/original/store",
      terminal: f.prepared.snapshot,
    },
  };
  f.context.invoke = async (command: string, args: unknown) => {
    f.state.calls.push({ command, args });
    if (command === "claim_session_window") return claim;
    assert.equal(command, "cancel_session_transfer");
  };
  return { returned, claim };
}

test("主窗口接收原会话与原进程，提交后才切换到返回的标签", async () => {
  const f = fixture();
  const { returned } = returnedClaim(f);
  const active = getActiveSessionKey(f.layout());

  await f.api.receiveSessionReturn("ticket");
  await f.api.receiveSessionReturn("ticket");
  assert.equal(f.state.calls.length, 1);
  assert.equal(f.state.calls[0].command, "claim_session_window");
  assert.equal(f.state.calls[0].args.transferId, "ticket");
  const staged = f.state.sessions.at(-1)!;
  assert.equal(staged.key, returned.key);
  assert.equal(staged.request, returned.request);
  assert.equal(staged.directoryRevision, f.context.dataDirectoryRevisionRef.current);
  assert.equal(staged.status, "starting");
  const attachment = f.state.attachments.get(returned.key)!;
  assert.equal(attachment.id, f.prepared.id);
  assert.equal(attachment.snapshot, f.prepared.snapshot);
  assert.equal(attachment.onEvent, f.state.calls[0].args.onEvent);
  assert.equal(getActiveSessionKey(f.layout()), active);
  assert.deepEqual(f.state.navigation, []);

  f.api.finishSessionReturn("ticket");
  f.api.finishSessionReturn("ticket");
  assert.equal(getActiveSessionKey(f.layout()), returned.key);
  assert.deepEqual(f.state.navigation, ["sessions"]);
  assert.equal(f.state.attachments.has(returned.key), false);
  assert.equal(f.state.calls.length, 1);
});

test("返回过程取消只移除本次暂存的标签，晚到提交不切换页面", async () => {
  const f = fixture();
  const { returned } = returnedClaim(f);
  const before = f.layout();
  await f.api.receiveSessionReturn("ticket");

  f.api.discardSessionReturn("unrelated", "ignore");
  assert.equal(f.state.sessions.at(-1)?.key, returned.key);
  f.api.discardSessionReturn("ticket", "source resumed");
  f.api.finishSessionReturn("ticket");
  assert.deepEqual([...f.state.sessions], [f.session, f.other]);
  assert.deepEqual(f.layout(), before);
  assert.equal(f.state.attachments.has(returned.key), false);
  assert.deepEqual(f.state.navigation, []);
  assert.equal(f.state.calls.length, 1);
  assert.match(f.state.notes[0], /source resumed/);
});

test("VNC moves and returns on the binary frame channel without an xterm snapshot", async () => {
  const f = fixture("vnc");
  const controller = {
    ...f.controller,
    prepareTransfer: async () => ({ transferId: "ticket" }),
  };
  f.context.controllers.current.delete(f.session.key);
  f.context.vncControllers.current.set(f.session.key, controller);

  await f.api.openSessionWindow(f.session.key);
  const moved = f.state.calls.at(-1)!;
  assert.equal(moved.command, "open_session_window");
  assert.equal(moved.args.payload.session.request, f.session.request);
  assert.equal(moved.args.payload.terminal, undefined);
  f.api.finishSessionWindowTransfer("ticket");
  assert.equal(f.state.marks, 1);
  assert.equal(f.state.sessions.includes(f.session), false);

  const frameSize = { width: 1920, height: 1080 };
  f.context.invoke = async (command: string, args: any) => {
    f.state.calls.push({ command, args });
    assert.equal(command, "claim_session_window");
    return {
      id: "same-native-id", serial: false, accessBlocked: false, frameSize,
      payload: moved.args.payload,
    };
  };
  await f.api.receiveSessionReturn("return-ticket");
  const attachment = f.state.attachments.get(f.session.key);
  assert.equal(attachment?.id, "same-native-id");
  assert.equal(attachment?.frameSize, frameSize);
  assert.equal(attachment?.onEvent, f.state.calls.at(-1)!.args.onVncEvent);
  assert.equal(attachment?.snapshot, undefined);
  f.api.finishSessionReturn("return-ticket");
  assert.equal(getActiveSessionKey(f.layout()), f.session.key);
  assert.equal(f.state.attachments.has(f.session.key), false);
});

test("来自不同工作区的会话不会挂载，主窗口请求恢复源窗口的控制权", async () => {
  const f = fixture();
  const { claim } = returnedClaim(f);
  claim.payload.sourceDirectory = "/different/store";
  await f.api.receiveSessionReturn("ticket");

  assert.deepEqual(f.state.sessions, [f.session, f.other]);
  assert.equal(f.state.attachments.size, 0);
  assert.deepEqual(
    f.state.calls.map((call) => [call.command, call.args.transferId]),
    [["claim_session_window", "ticket"], ["cancel_session_transfer", "ticket"]],
  );
});

test("重建主窗口忙于解锁时保留设置请求，结束后才打开原系统设置", () => {
  const f = fixture();
  const changes: string[] = [];
  f.context.nativeSettingsRequested = false;
  f.context.setNativeSettingsRequested = (value: boolean) => {
    f.context.nativeSettingsRequested = value;
  };
  f.context.setAppearanceSettingsOpen = () => changes.push("appearance-close");
  f.context.dispatchNavigation = (action: { type: string; page: string }) => {
    assert.equal(action.type, "navigate");
    assert.equal(action.page, "settings");
    changes.push("settings-open");
  };
  f.context.unlocking = true;
  f.context.saving = false;
  f.context.unlockInFlight.current = true;
  f.api.settingsListener();
  f.api.settingsEffect();
  assert.equal(f.context.nativeSettingsRequested, true);
  assert.equal(changes.length, 0);
  f.context.unlocking = false;
  f.context.unlockInFlight.current = false;
  f.api.settingsEffect();
  assert.equal(f.context.nativeSettingsRequested, false);
  assert.deepEqual(changes, ["appearance-close", "settings-open"]);
});
