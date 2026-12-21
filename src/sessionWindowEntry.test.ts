import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import type { SessionWindowPayload } from "./SessionWindow";
import type { SessionUnlockMethods } from "./sessionTypes";
import { resolveAppAppearance, resolveAppTheme, themeKey } from "./appTheme.ts";
import { sessionStatusText } from "./sessionStatus.ts";
import { translate } from "./i18n.ts";

type Element = { type: any; props: Record<string, any> };
type Claim = {
  payload: SessionWindowPayload;
  id: string;
  serial: boolean;
  transferId: string;
  accessBlocked: boolean;
};
type LocalClaim = { payload: SessionWindowPayload; accessBlocked: boolean; start: "local" };
type MoveCommand = "open_session_window" | "return_session_window";

const compilerOptions = {
  module: ts.ModuleKind.CommonJS,
  jsx: ts.JsxEmit.ReactJSX,
  target: ts.ScriptTarget.ES2022,
};
const compiled = ts.transpileModule(
  readFileSync(
    new URL("./SessionWindow.tsx", import.meta.url),
    "utf8",
  ).replaceAll("import.meta.env.TAURI_ENV_PLATFORM", '"darwin"'),
  { compilerOptions },
).outputText;
const lockOverlay = ts.transpileModule(
  readFileSync(
    new URL("./components/SessionLockOverlay.tsx", import.meta.url),
    "utf8",
  ),
  { compilerOptions },
).outputText;
const systemTheme = ts.transpileModule(
  readFileSync(new URL("./useSystemTheme.ts", import.meta.url), "utf8"),
  { compilerOptions },
).outputText;

function payload(): Claim {
  const buffer = () => ({
    savedX: 0,
    savedY: 0,
    savedCurAttrData: {
      fg: 0,
      bg: 0,
      extended: {
        underlineStyle: 0,
        underlineColor: 0,
        underlineVariantOffset: 0,
        urlId: 0,
      },
    },
    tabs: {},
  });
  return {
    id: "native-original",
    serial: false,
    transferId: "transfer-original",
    accessBlocked: false,
    payload: {
      sourceContext: "origin-window-context",
      session: {
        key: "pane-original",
        title: "Existing SSH",
        directoryRevision: 7,
        status: "running",
        history: ["pwd"],
        historySupported: false,
        request: {
          kind: "ssh",
          host: {
            id: "host-original",
            name: "Host",
            hostname: "host.example",
            port: 22,
            username: "deploy",
            group: "",
            tags: [],
            identityFile: "",
            credentialId: "credential-original",
            proxyJump: "",
            note: "",
            favorite: false,
          },
        },
      },
      appearance: "day",
      theme: "graphite-dark",
      colorScheme: "light",
      language: "zh-CN",
      appFont: { kind: "system", family: "System Family" },
      terminalFont: { kind: "imported", id: "font-original" },
      terminal: {
        cols: 100,
        rows: 32,
        data: "existing terminal output",
        viewportY: 3,
        cursorBlink: true,
        cursorStyle: "bar",
        historyNonce: null,
        historyAvailable: false,
        reportedDirectory: null,
        shellReady: true,
        checkpoint: {
          normal: buffer(),
          alternate: buffer(),
          joinState: 0,
          cursorInitialized: false,
        },
      },
    },
  };
}

function localPayload(): LocalClaim {
  const { terminal: _snapshot, ...original } = payload().payload;
  return {
    start: "local",
    accessBlocked: false,
    payload: {
      ...original,
      sourceDirectory: "/current-store",
      session: {
        ...original.session,
        title: "本地终端",
        request: { kind: "local" },
        status: "starting",
        history: [],
        historySupported: false,
        expectedDirectory: "/current-store",
      },
    },
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function mount(
  options: {
    claim?: () => Promise<Claim | LocalClaim>;
    font?: (selection: unknown) => Promise<void>;
    close?: () => Promise<void>;
    move?: (command: MoveCommand) => Promise<void>;
    sessionUnlockMethods?: SessionUnlockMethods;
    authenticateBiometrics?: () => Promise<void>;
    verifyPin?: () => Promise<void>;
    mediaDark?: boolean;
    nativeTheme?: "light" | "dark" | null;
    subject?: "AttachedSessionWindow" | "SessionLockOverlay";
    props?: Record<string, any>;
  } = {},
) {
  const calls: { command: string; args?: any }[] = [];
  const listeners = new Map<string, (event: any) => void>();
  const appearanceListeners = new Set<() => void>();
  const systemAppearance = {
    matches: options.mediaDark === undefined ? true : options.mediaDark,
    addEventListener(_name: string, listener: () => void) {
      appearanceListeners.add(listener);
    },
    removeEventListener(_name: string, listener: () => void) {
      appearanceListeners.delete(listener);
    },
  };
  const document = {
    documentElement: { lang: "", style: {} as Record<string, unknown> },
  };
  let nativeTheme = options.nativeTheme === undefined ? "dark" : options.nativeTheme;
  const nativeWindow = {
    async listen(name: string, callback: (event: any) => void) {
      calls.push({ command: "listen", args: name });
      listeners.set(name, callback);
      return () => {
        listeners.delete(name);
      };
    },
    async onCloseRequested(callback: (event: any) => void) {
      return this.listen("tauri://close-requested", callback);
    },
    async onThemeChanged(callback: (event: { payload: "light" | "dark" }) => void) {
      return this.listen("tauri://theme-changed", callback);
    },
    async theme() {
      calls.push({ command: "read-theme" });
      return nativeTheme;
    },
    async close() {
      calls.push({ command: "close" });
      await options.close?.();
    },
    async show() {
      calls.push({ command: "show" });
    },
    async setFocus() {
      calls.push({ command: "focus-window" });
    },
    async setTheme(theme: unknown) {
      calls.push({ command: "theme", args: theme });
    },
    async setBackgroundColor(color: unknown) {
      calls.push({ command: "background", args: color });
    },
  };
  const cells: any[] = [];
  let index = 0,
    dirty = true;
  let effects: (() => void)[] = [];
  let tree!: Element;
  function effect(fn: () => any, deps: unknown[]) {
    const slot = index++,
      previous = cells[slot];
    if (
      previous === undefined ||
      deps.some((item, i) => !Object.is(item, previous.deps[i]))
    )
      effects.push(() => {
        previous?.cleanup?.();
        cells[slot] = { deps, cleanup: fn() };
      });
  }
  const hooks = {
    useRef(initial: unknown) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: initial };
      return cells[slot];
    },
    useState(initial: unknown) {
      const slot = index++;
      if (!(slot in cells))
        cells[slot] = typeof initial === "function" ? initial() : initial;
      return [
        cells[slot],
        (value: any) => {
          const next = typeof value === "function" ? value(cells[slot]) : value;
          if (!Object.is(next, cells[slot])) {
            cells[slot] = next;
            dirty = true;
          }
        },
      ];
    },
    useMemo(fn: () => unknown, deps: unknown[]) {
      const slot = index++,
        previous = cells[slot];
      if (
        previous === undefined ||
        deps.some((item, i) => !Object.is(item, previous.deps[i]))
      )
        cells[slot] = { deps, value: fn() };
      return cells[slot].value;
    },
    useEffect: effect,
    useLayoutEffect: effect,
  };
  const jsx = (type: any, props: Record<string, any>) => {
    if (props.ref) props.ref.current = { dataset: {}, focus() {} };
    return { type, props };
  };
  const systemThemeModule: any = {};
  runInNewContext(systemTheme, {
    exports: systemThemeModule,
    window: { matchMedia: () => systemAppearance },
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "@tauri-apps/api/webviewWindow")
        return { getCurrentWebviewWindow: () => nativeWindow };
      throw new Error("Unexpected system theme import " + name);
    },
  });
  const exported: any = {};
  runInNewContext(
    options.subject === "SessionLockOverlay"
      ? lockOverlay
      : compiled + "\nexports.AttachedSessionWindow = AttachedSessionWindow;",
    {
      exports: exported,
      document,
      navigator: {},
      window: { matchMedia: () => systemAppearance },
      require(name: string) {
        if (name === "react") return hooks;
        if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
        if (name === "@tauri-apps/api/core")
          return {
            Channel: class {
              onmessage!: (event: unknown) => void;
            },
            isTauri: () => true,
            invoke: async (command: string, args: unknown) => {
              calls.push({ command, args });
              if (command === "claim_session_window")
                return options.claim === undefined
                  ? payload()
                  : options.claim();
              if (
                command === "open_session_window" ||
                command === "return_session_window"
              )
                return options.move?.(command);
              if (command === "cancel_session_transfer") return;
              if (command === "session_unlock_methods")
                return options.sessionUnlockMethods ?? {
                  pin: false,
                  biometrics: false,
                };
              if (command === "open_session_security_settings") return;
              if (command === "authenticate_session_biometrics")
                return options.authenticateBiometrics?.();
              if (command === "verify_session_pin")
                return options.verifyPin?.();
              throw new Error("Unexpected native command " + command);
            },
          };
        if (name === "@tauri-apps/api/event")
          return {
            emitTo: async (target: string, name: string, args: unknown) => {
              calls.push({ command: "emit", args: { target, name, args } });
            },
          };
        if (name === "@tauri-apps/api/webviewWindow")
          return { getCurrentWebviewWindow: () => nativeWindow };
        if (name === "lucide-react")
          return new Proxy({}, { get: (_, key) => String(key) });
        if (name === "./I18nContext") return { I18nProvider: "I18nProvider" };
        if (name === "../I18nContext")
          return { useI18n: () => ({ t: (key: string) => key }) };
        if (name === "./appTheme")
          return { resolveAppAppearance, resolveAppTheme, themeKey };
        if (name === "./useSystemTheme") return systemThemeModule;
        if (name === "./sessionStatus") return { sessionStatusText };
        if (name === "./fonts")
          return {
            fontFamily: (selection: unknown) => JSON.stringify(selection),
            loadFont: async (selection: unknown) => {
              calls.push({ command: "load-font", args: selection });
              await options.font?.(selection);
            },
          };
        if (name === "./i18n")
          return {
            loadLanguage: async (language: string) => {
              calls.push({ command: "load-language", args: language });
            },
            translate,
          };
        if (name === "./platform")
          return { detectPlatform: () => "macos", usesMetaKey: () => true };
        if (name === "./terminalKeyboard" || name === "../terminalKeyboard")
          return {
            isImeKeyEvent: (event: any) =>
              event.isComposing || event.keyCode === 229,
          };
        if (name === "./components/TerminalPane")
          return { TerminalPane: "TerminalPane" };
        if (name === "./components/VncPane")
          return { VncPane: "VncPane" };
        if (name.endsWith(".css")) return {};
        throw new Error("Unexpected import " + name);
      },
    },
  );
  const props =
    options.props === undefined ? { initialLanguage: "en" } : options.props;
  function render() {
    let count = 0;
    while (dirty) {
      assert.ok(++count < 25, "render loop");
      dirty = false;
      index = 0;
      effects = [];
      tree =
        exported[
          options.subject === undefined ? "SessionWindow" : options.subject
        ](props);
      for (const run of effects) run();
    }
  }
  render();
  return {
    calls,
    listeners,
    state: cells,
    props,
    updateProps(next: Record<string, unknown>) {
      Object.assign(props, next);
      dirty = true;
      render();
    },
    setSystemDark(dark: boolean) {
      nativeTheme = dark ? "dark" : "light";
      listeners.get("tauri://theme-changed")?.({ payload: nativeTheme });
      render();
    },
    setMediaDark(dark: boolean) {
      systemAppearance.matches = dark;
      for (const listener of appearanceListeners) listener();
      render();
    },
    get tree() {
      return tree;
    },
    async settle() {
      await setImmediate();
      render();
    },
    cleanup() {
      for (const cell of cells) cell?.cleanup?.();
    },
  };
}

function nodes(element: Element, type: unknown): Element[] {
  const output: Element[] = [];
  function walk(value: any) {
    if (value === null || typeof value !== "object") return;
    if (Array.isArray(value)) {
      for (const item of value) walk(item);
      return;
    }
    if (value.type === type) output.push(value);
    walk(value.props.children);
  }
  walk(element);
  return output;
}

test("独立窗口先监听再claim，恢复原id/快照并载入原语言和两种字体，不启动新连接", async () => {
  const original = payload();
  const pending = deferred<void>();
  const app = mount({
    claim: async () => original,
    font: async () => pending.promise,
  });
  await app.settle();
  assert.equal(app.tree.type, "main");
  assert.deepEqual(
    app.calls
      .slice(0, 3)
      .map((call) => [
        call.command,
        call.command === "listen" ? call.args : "claim",
      ]),
    [
      ["listen", "session-window-access"],
      ["listen", "close-active-tab"],
      ["claim_session_window", "claim"],
    ],
  );
  pending.resolve();
  await app.settle();
  const prepared = app.tree.props.prepared;
  assert.equal(prepared.claim.payload, original.payload);
  assert.equal(prepared.transfer.id, original.id);
  assert.equal(prepared.transfer.transferId, original.transferId);
  assert.equal(prepared.transfer.snapshot, original.payload.terminal);
  assert.equal(
    prepared.transfer.onEvent,
    app.calls.find((call) => call.command === "claim_session_window")!.args
      .onEvent,
  );
  assert.equal(
    app.calls.find((call) => call.command === "load-language")!.args,
    original.payload.language,
  );
  assert.deepEqual(
    app.calls
      .filter((call) => call.command === "load-font")
      .map((call) => call.args),
    [original.payload.appFont, original.payload.terminalFont],
  );
  assert.equal(app.tree.props.blocked, false);
  assert.deepEqual(
    app.calls.filter(({ command }) => command === "background"),
    [{ command: "background", args: resolveAppAppearance("day", true).style["--background"] }],
  );
  assert.equal(app.calls.some(({ command }) => command === "theme"), false);
  assert.equal(
    app.calls.some(
      (call) => call.command.startsWith("start_") || call.command === "show",
    ),
    false,
  );
  app.cleanup();
  assert.equal(app.listeners.size, 0);
});

test("claim旧回执不覆盖先到的锁定事件，后续解锁更新原窗口", async () => {
  const pending = deferred<Claim>();
  const app = mount({ claim: () => pending.promise });
  await app.settle();
  app.listeners.get("session-window-access")!({ payload: { blocked: true } });
  pending.resolve(payload());
  await app.settle();
  assert.equal(app.tree.props.blocked, true);
  app.listeners.get("session-window-access")!({ payload: { blocked: false } });
  await app.settle();
  assert.equal(app.tree.props.blocked, false);
  assert.equal(
    app.calls.filter((call) => call.command === "claim_session_window").length,
    1,
  );
  app.cleanup();
});

test("导入字体失败回滚同一次移交，不降级字体、挂载终端或创建连接", async () => {
  const app = mount({
    font: async () => {
      throw new Error("Font could not be read");
    },
  });
  await app.settle();
  assert.equal(app.tree.type, "main");
  const cancelled = app.calls.filter(
    (call) => call.command === "cancel_session_transfer",
  );
  assert.equal(cancelled.length, 1);
  assert.equal(cancelled[0].args.transferId, "transfer-original");
  assert.match(cancelled[0].args.error, /Font could not be read/);
  assert.equal(
    app.calls.some((call) =>
      ["background", "theme", "show", "start_session", "emit"].includes(
        call.command,
      ),
    ),
    false,
  );
  app.cleanup();
});

test("claim失败向源窗口报告并关闭目标；原生关闭失败不会卸载已恢复的终端", async () => {
  const failed = mount({
    claim: async () => {
      throw new Error("Transfer has expired");
    },
  });
  await failed.settle();
  assert.equal(
    failed.calls.find((call) => call.command === "emit")!.args.name,
    "session-window-error",
  );
  assert.equal(
    failed.calls.filter((call) => call.command === "close").length,
    1,
  );
  assert.equal(
    failed.calls.some((call) => call.command === "cancel_session_transfer"),
    false,
  );
  failed.cleanup();

  const live = mount({
    close: async () => {
      throw new Error("Window close failed");
    },
  });
  await live.settle();
  const type = live.tree.type,
    prepared = live.tree.props.prepared;
  live.tree.props.onClose();
  await live.settle();
  assert.equal(live.tree.type, type);
  assert.equal(live.tree.props.prepared, prepared);
  assert.match(live.tree.props.closeError, /Window close failed/);
  assert.equal(
    live.calls.some((call) =>
      ["cancel_session_transfer", "close_session"].includes(call.command),
    ),
    false,
  );
  live.cleanup();
});

test("恢复后的运行错误只报告状态；访问锁保留同一个TerminalPane并隐藏认证交互", async () => {
  const claim = payload();
  const errors: string[] = [];
  const app = mount({
    subject: "AttachedSessionWindow",
    props: {
      prepared: {
        claim,
        transfer: {
          id: claim.id,
          serial: claim.serial,
          transferId: claim.transferId,
          snapshot: claim.payload.terminal,
          onEvent: {},
        },
      },
      blocked: false,
      closeError: "",
      outgoingTransfer: { current: null },
      canMoveWindow: () => true,
      onDismissCloseError() {},
      onTransferError: (message: string) => errors.push(message),
      onClose() {},
    },
  });
  let pane = nodes(app.tree, "TerminalPane")[0];
  // The pane's attaching phase blocks physical input; protocol replies must work at native commit.
  assert.equal(pane.props.blockInput, false);
  let focus = 0;
  pane.props.onReady({
    focus() {
      focus++;
    },
    clearSearch() {},
    search() {
      return true;
    },
  });
  pane.props.onStarted();
  await app.settle();
  pane = nodes(app.tree, "TerminalPane")[0];
  assert.equal(pane.props.blockInput, false);
  assert.equal(focus, 1);
  pane.props.onError("Native process failed after commit");
  await app.settle();
  assert.equal(errors.length, 0);
  assert.equal(
    nodes(app.tree, "TerminalPane")[0].props.transfer,
    app.props.prepared.transfer,
  );
  app.props.blocked = true;
  pane.props.onHistoryAvailable();
  await app.settle();
  pane = nodes(app.tree, "TerminalPane")[0];
  assert.equal(pane.props.active, false);
  assert.equal(pane.props.blockInput, true);
  assert.equal(pane.props.transfer, app.props.prepared.transfer);
  assert.equal(pane.props.canReconnect(), false);
  assert.equal("canDetectSystem" in pane.props, false);
  assert.equal(
    app.calls.some(
      (call) =>
        call.command.startsWith("start_") ||
        call.command === "cancel_session_transfer",
    ),
    false,
  );
  app.cleanup();
});

async function attachedWindow(
  move?: (command: MoveCommand) => Promise<void>,
  claim = payload(),
  themeOptions: {
    mediaDark?: boolean;
    nativeTheme?: "light" | "dark" | null;
  } = {},
) {
  const transfer = {
    id: claim.id,
    serial: claim.serial,
    transferId: claim.transferId,
    snapshot: claim.payload.terminal,
    onEvent: {},
  };
  const nextTransfer = {
    ...transfer,
    transferId: "transfer-outgoing-1",
    snapshot: { ...transfer.snapshot, data: "current terminal output" },
  };
  let attempts = 0;
  const operations: string[] = [];
  const app = mount({
    ...themeOptions,
    subject: "AttachedSessionWindow",
    move,
    props: {
      prepared: { claim, transfer },
      blocked: false,
      closeError: "",
      outgoingTransfer: { current: null },
      canMoveWindow: () => true,
      onDismissCloseError() {},
      onTransferError() {},
      onClose() {
        operations.push("close");
      },
    },
  });
  const pane = () => nodes(app.tree, "TerminalPane")[0];
  const returnButton = () =>
    nodes(app.tree, "button").find(
      (node) => node.props["aria-label"] === "移回主窗口",
    )!;
  pane().props.onReady({
    focus() {},
    clearSearch() {},
    async prepareTransfer() {
      operations.push("prepare");
      return { ...nextTransfer, transferId: `transfer-outgoing-${++attempts}` };
    },
    async cancelTransfer() {
      operations.push("cancel");
    },
    markTransferred() {
      operations.push("commit");
    },
  });
  pane().props.onStarted();
  await app.settle();
  return { app, pane, returnButton, claim, transfer, nextTransfer, operations };
}

async function localWindow(blocked = false) {
  const claim = localPayload();
  const operations: string[] = [];
  const errors: string[] = [];
  const snapshot = payload().payload.terminal!;
  const app = mount({
    subject: "AttachedSessionWindow",
    props: {
      prepared: { claim },
      blocked,
      closeError: "",
      outgoingTransfer: { current: null },
      canMoveWindow: () => true,
      onDismissCloseError() {},
      onTransferError(message: string) { errors.push(message); },
      onClose() { operations.push("close"); },
    },
  });
  let focuses = 0;
  const controller = {
    focus() { focuses++; },
    clearSearch() {},
    async prepareTransfer() {
      operations.push("prepare");
      return { transferId: "local-outgoing", snapshot };
    },
    async cancelTransfer() { operations.push("cancel"); },
    markTransferred() { operations.push("commit"); },
  };
  const pane = () => nodes(app.tree, "TerminalPane")[0];
  await app.settle();
  return { app, pane, claim, controller, operations, errors, snapshot, focuses: () => focuses };
}

test("新建本地独立窗口领取一次启动上下文，加载原语言字体且不伪造移交快照", async () => {
  const claim = localPayload();
  const font = deferred<void>();
  const app = mount({ claim: async () => claim, font: () => font.promise });
  await app.settle();
  assert.equal(app.tree.type, "main");
  assert.equal(app.calls.some(({ command }) => command === "show"), false);
  font.resolve();
  await app.settle();
  const prepared = app.tree.props.prepared;
  assert.equal(prepared.claim, claim);
  assert.equal(prepared.transfer, undefined);
  assert.equal(prepared.claim.payload.session.request.kind, "local");
  assert.equal("profile" in prepared.claim.payload.session.request, false);
  assert.equal(prepared.claim.payload.terminal, undefined);
  assert.equal(app.calls.filter(({ command }) => command === "claim_session_window").length, 1);
  assert.equal(app.calls.find(({ command }) => command === "load-language")!.args, claim.payload.language);
  assert.deepEqual(app.calls.filter(({ command }) => command === "load-font").map(({ args }) => args), [
    claim.payload.appFont, claim.payload.terminalFont,
  ]);
  assert.equal(app.calls.some(({ command }) =>
    command.startsWith("start_") || command === "cancel_session_transfer" || command === "show",
  ), false);
  app.cleanup();
  assert.equal(app.listeners.size, 0);
});

test("本地启动窗口锁定时不挂载终端，解锁仅走无快照启动，后续锁定保留同一窗格", async () => {
  const { app, pane, claim, controller, focuses } = await localWindow(true);
  assert.equal(nodes(app.tree, "TerminalPane").length, 0);
  app.updateProps({ blocked: false });
  assert.equal(pane().props.request, claim.payload.session.request);
  assert.equal(pane().props.transfer, undefined);
  assert.equal(pane().props.expectedDirectory, "/current-store");
  pane().props.onReady(controller);
  pane().props.onStarted("new-local-native-id");
  await app.settle();
  assert.ok(nodes(app.tree, "span").some(({ props }) => props.className === "session-window-status running"));
  assert.equal(app.calls.filter(({ command }) => command === "show").length, 1);
  assert.equal(app.calls.filter(({ command }) => command === "focus-window").length, 1);
  assert.equal(focuses(), 1);
  pane().props.onStarted("new-local-native-id");
  await app.settle();
  assert.equal(app.calls.filter(({ command }) => command === "show").length, 1);
  app.updateProps({ blocked: true });
  assert.equal(pane().props.sessionKey, claim.payload.session.key);
  assert.equal(pane().props.blockInput, true);
  assert.equal(pane().props.canReconnect(), false);
  app.cleanup();
});

test("本地进程启动回执与应用锁定相遇时，解锁后才显示窗口且不重建终端", async () => {
  const { app, pane, controller, claim } = await localWindow();
  pane().props.onReady(controller);
  app.updateProps({ blocked: true });
  pane().props.onStarted("new-local-native-id");
  await app.settle();
  assert.equal(app.calls.some(({ command }) => command === "show" || command === "focus-window"), false);
  assert.equal(pane().props.blockInput, true);
  app.updateProps({ blocked: false });
  await app.settle();
  assert.equal(pane().props.sessionKey, claim.payload.session.key);
  assert.equal(pane().props.transfer, undefined);
  assert.equal(app.calls.filter(({ command }) => command === "show").length, 1);
  assert.equal(app.calls.filter(({ command }) => command === "focus-window").length, 1);
  app.cleanup();
});

test("本地shell先于启动回执退出时仍展示退出画面，晚到onStarted不复活或重复展示", async () => {
  const { app, pane, controller } = await localWindow();
  pane().props.onReady(controller);
  const lateStarted = pane().props.onStarted;
  pane().props.onExit(7);
  await app.settle();
  const status = () => nodes(app.tree, "span").find(({ props }) =>
    typeof props.className === "string" && props.className.startsWith("session-window-status "),
  )!.props.className;
  assert.equal(status(), "session-window-status exited");
  assert.equal(app.state.find(value => value?.key === "pane-original").exitCode, 7);
  assert.equal(nodes(app.tree, "span").find(({ props }) => props.className === status())!.props.title,
    "会话已结束 · 退出码 7");
  assert.equal(app.calls.filter(({ command }) => command === "show").length, 1);
  assert.equal(app.calls.filter(({ command }) => command === "focus-window").length, 1);
  lateStarted("already-exited-native-id");
  await app.settle();
  assert.equal(status(), "session-window-status exited");
  assert.equal(app.state.find(value => value?.key === "pane-original").exitCode, 7);
  assert.equal(nodes(app.tree, "span").find(({ props }) => props.className === status())!.props.title,
    "会话已结束 · 退出码 7");
  assert.equal(app.calls.filter(({ command }) => command === "show").length, 1);
  assert.equal(app.calls.filter(({ command }) => command === "focus-window").length, 1);
  assert.equal(nodes(app.tree, "button").find(({ props }) => props["aria-label"] === "移回主窗口")!.props.disabled, true);
  assert.equal(app.calls.some(({ command }) => command.startsWith("start_") || command === "cancel_session_transfer"), false);
  app.cleanup();
});

test("本地窗口在字体加载期间关闭，不迟到挂载或显示；启动失败不取消不存在的移交", async () => {
  const font = deferred<void>();
  const closed = mount({ claim: async () => localPayload(), font: () => font.promise });
  await closed.settle();
  closed.listeners.get("close-active-tab")!({});
  font.resolve();
  await closed.settle();
  assert.equal(closed.tree.type, "main");
  assert.equal(closed.calls.filter(({ command }) => command === "close").length, 1);
  assert.equal(closed.calls.some(({ command }) =>
    command === "show" || command.startsWith("start_") || command === "cancel_session_transfer",
  ), false);
  closed.cleanup();

  const failed = mount({
    claim: async () => localPayload(),
    font: async () => { throw new Error("Local font could not be loaded"); },
  });
  await failed.settle();
  assert.equal(failed.calls.filter(({ command }) => command === "close").length, 1);
  assert.equal(failed.calls.some(({ command }) => command === "cancel_session_transfer"), false);
  const error = failed.calls.find(({ command }) => command === "emit")!;
  assert.equal(error.args.name, "session-window-error");
  assert.match(error.args.args.message, /Local font could not be loaded/);
  failed.cleanup();
});

test("本地窗格启动失败报告根错误；晚到onStarted不会重新显示已关闭窗口", async () => {
  const { app, pane, controller, errors } = await localWindow();
  pane().props.onReady(controller);
  pane().props.onError("Shell could not start");
  assert.deepEqual(errors, ["Shell could not start"]);
  app.updateProps({ canMoveWindow: () => false });
  pane().props.onStarted("late-native-id");
  await app.settle();
  assert.equal(app.calls.some(({ command }) => command === "show" || command === "focus-window"), false);
  assert.equal(app.calls.some(({ command }) => command === "cancel_session_transfer"), false);
  app.cleanup();
});

test("从零启动的本地窗口运行后 Reload 和移回都走原快照协议，不重新启动进程", async () => {
  for (const destination of ["reload", "main"] as const) {
    const { app, pane, claim, controller, operations, snapshot } = await localWindow();
    pane().props.onReady(controller);
    pane().props.onStarted("new-local-native-id");
    pane().props.onCommand("pwd");
    await app.settle();
    if (destination === "reload") app.listeners.get("session-window-reload-requested")!({});
    else nodes(app.tree, "button").find(({ props }) => props["aria-label"] === "移回主窗口")!.props.onClick();
    await app.settle();
    const request = app.calls.find(({ command }) =>
      command === (destination === "reload" ? "open_session_window" : "return_session_window"),
    )!;
    assert.equal(request.args.transferId, "local-outgoing");
    assert.equal(request.args.payload.terminal, snapshot);
    assert.equal(request.args.payload.session.request, claim.payload.session.request);
    assert.equal(request.args.payload.session.status, "running");
    assert.equal(request.args.payload.session.history.at(-1), "pwd");
    assert.equal(request.args.payload.sourceDirectory, "/current-store");
    assert.deepEqual(operations, ["prepare"]);
    app.listeners.get("session-window-transferred")!({ payload: { transferId: "local-outgoing" } });
    await app.settle();
    assert.deepEqual(operations, ["prepare", "commit", "close"]);
    assert.equal(app.calls.some(({ command }) => command.startsWith("start_") || command === "close_session"), false);
    app.cleanup();
    assert.equal(app.listeners.size, 0);
  }
});

test("独立窗口的系统终端主题可以改变，日间界面和原终端不变", async () => {
  const claim = payload();
  claim.payload.theme = "system";
  const { app, pane, transfer } = await attachedWindow(undefined, claim);
  const shell = () => app.tree.props.children;
  const terminal = () =>
    nodes(app.tree, "div").find(
      ({ props }) => props.className === "session-window-terminal",
    )!;

  assert.equal(shell().props["data-color-scheme"], "light");
  assert.equal(pane().props.colorScheme, "dark");
  assert.equal(
    terminal().props.style["--background"],
    resolveAppTheme("system", true).style["--background"],
  );
  app.setSystemDark(false);
  assert.equal(shell().props["data-color-scheme"], "light");
  assert.equal(pane().props.colorScheme, "light");
  assert.equal(
    terminal().props.style["--background"],
    resolveAppTheme("system", false).style["--background"],
  );
  assert.equal(pane().props.transfer, transfer);
  assert.equal(app.calls.some(({ command }) => command === "theme"), false);
  app.cleanup();
});

test("独立窗口跟随系统外观时，固定的终端配色不变", async () => {
  const claim = payload();
  claim.payload.appearance = "system";
  const { app, pane } = await attachedWindow(undefined, claim);
  const shell = () => app.tree.props.children;
  assert.equal(shell().props["data-color-scheme"], "dark");
  app.setSystemDark(false);
  assert.equal(shell().props["data-color-scheme"], "light");
  assert.equal(pane().props.colorScheme, "dark");
  assert.equal(
    app.calls.filter(({ command }) => command === "background").at(-1)?.args,
    resolveAppAppearance("system", false).style["--background"],
  );
  app.cleanup();
});

test("跳板机会话跟随原生系统暗色，不采用错误的WebView浅色查询，系统切换不重建连接", async () => {
  const claim = payload();
  claim.payload.appearance = "system";
  claim.payload.theme = "system";
  const request = claim.payload.session.request;
  assert.ok(request.kind === "ssh");
  request.host.theme = "system";
  request.host.jumpserver = { asset: "gateway-asset", username: "root" };
  const { app, pane, transfer } = await attachedWindow(undefined, claim, {
    mediaDark: false,
    nativeTheme: "dark",
  });
  const shell = () => app.tree.props.children;
  const terminal = () => nodes(app.tree, "div").find(
    ({ props }) => props.className === "session-window-terminal",
  )!;

  assert.equal(shell().props["data-color-scheme"], "dark");
  assert.equal(pane().props.theme, "system");
  assert.equal(pane().props.colorScheme, "dark");
  assert.equal(
    terminal().props.style["--background"],
    resolveAppTheme("system", true).style["--background"],
  );
  const subscription = app.calls.findIndex(
    ({ command, args }) => command === "listen" && args === "tauri://theme-changed",
  );
  const read = app.calls.findIndex(({ command }) => command === "read-theme");
  assert.ok(subscription >= 0 && read > subscription);
  assert.equal(app.calls.filter(({ command }) => command === "read-theme").length, 1);

  app.setMediaDark(true);
  app.setMediaDark(false);
  assert.equal(pane().props.colorScheme, "dark");
  app.setSystemDark(false);
  assert.equal(shell().props["data-color-scheme"], "light");
  assert.equal(pane().props.colorScheme, "light");
  assert.equal(
    terminal().props.style["--background"],
    resolveAppTheme("system", false).style["--background"],
  );
  app.setMediaDark(true);
  assert.equal(shell().props["data-color-scheme"], "light");
  assert.equal(pane().props.colorScheme, "light");
  assert.equal(pane().props.transfer, transfer);
  assert.equal(
    app.calls.some(({ command }) =>
      command === "theme" || command.startsWith("start_") || command === "close_session",
    ),
    false,
  );
  app.cleanup();
  assert.equal(app.listeners.size, 0);
});

test("移回主窗口使用实时快照，收到本次移交回执后才关闭原窗口", async () => {
  const { app, pane, returnButton, claim, transfer, nextTransfer, operations } =
    await attachedWindow();
  pane().props.onCommand("cd /current");
  await app.settle();

  assert.equal(returnButton().props.disabled, false);
  returnButton().props.onClick();
  await app.settle();
  const request = app.calls.find(
    ({ command }) => command === "return_session_window",
  )!;
  assert.equal(request.args.transferId, nextTransfer.transferId);
  assert.equal(request.args.payload.terminal, nextTransfer.snapshot);
  assert.equal(request.args.payload.appearance, claim.payload.appearance);
  assert.equal(request.args.payload.theme, claim.payload.theme);
  assert.equal(request.args.payload.session.key, claim.payload.session.key);
  assert.equal(request.args.payload.session.history.at(-1), "cd /current");
  assert.equal(pane().props.transfer, transfer);
  assert.deepEqual(operations, ["prepare"]);
  const closeRequested = app.listeners.get("tauri://close-requested")!;
  let prevented = false;
  closeRequested({
    preventDefault() {
      prevented = true;
    },
  });
  assert.equal(prevented, true);

  const transferred = app.listeners.get("session-window-transferred")!;
  transferred({ payload: { transferId: claim.transferId } });
  await app.settle();
  assert.deepEqual(operations, ["prepare"]);
  transferred({ payload: { transferId: nextTransfer.transferId } });
  await app.settle();
  assert.deepEqual(operations, ["prepare", "commit", "close"]);
  app.cleanup();
  assert.equal(app.listeners.size, 0);
});

test("独立窗口 Reload 失败时撤销移交，保留原终端并允许重试", async () => {
  let attempts = 0;
  const { app, pane, returnButton, claim, transfer, nextTransfer, operations } =
    await attachedWindow(async () => {
      if (++attempts === 1) throw new Error("Could not open replacement window");
    });
  const reload = app.listeners.get("session-window-reload-requested")!;
  reload({});
  await app.settle();

  const request = app.calls.find(
    ({ command }) => command === "open_session_window",
  )!;
  assert.equal(request.args.transferId, nextTransfer.transferId);
  assert.equal(request.args.payload.terminal, nextTransfer.snapshot);
  assert.equal(request.args.payload.appearance, claim.payload.appearance);
  assert.equal(request.args.payload.theme, claim.payload.theme);
  assert.deepEqual(operations, ["prepare", "cancel"]);
  assert.equal(pane().props.transfer, transfer);
  assert.equal(returnButton().props.disabled, false);
  const alert = nodes(app.tree, "div").find(
    (node) => node.props.role === "alert",
  )!;
  assert.match(
    alert.props.children[0].props.children,
    /Could not open replacement window/,
  );
  reload({});
  await app.settle();
  const requests = app.calls.filter(
    ({ command }) => command === "open_session_window",
  );
  assert.equal(requests.length, 2);
  const retry = requests[1];
  assert.notEqual(retry.args.transferId, request.args.transferId);
  assert.deepEqual(operations, ["prepare", "cancel", "prepare"]);
  app.listeners.get("session-window-transferred")!({
    payload: { transferId: retry.args.transferId },
  });
  await app.settle();
  assert.deepEqual(operations, [
    "prepare",
    "cancel",
    "prepare",
    "commit",
    "close",
  ]);
  assert.equal(
    app.calls.some(
      ({ command }) => command.startsWith("start_") || command === "close",
    ),
    false,
  );
  app.cleanup();
});

test("独立窗口搜索只在确认后查询，编辑会清除旧结果并暂停匹配导航", async () => {
  const { app, pane } = await attachedWindow();
  const searches: [string, boolean][] = [];
  let clears = 0;
  pane().props.onReady({
    focus() {},
    clearSearch() { clears++; },
    search(query: string, previous = false) {
      searches.push([query, previous]);
      return query === "known";
    },
  });
  pane().props.onSearchRequest();
  await app.settle();
  const input = () => nodes(app.tree, "input").find(
    node => node.props["aria-label"] === "搜索终端内容",
  )!;
  const button = (label: string) => nodes(app.tree, "button").find(
    node => node.props["aria-label"] === label,
  )!;
  input().props.onChange({ target: { value: "known" } });
  await app.settle();
  assert.deepEqual(searches, []);
  assert.equal(button("上一个匹配").props.disabled, true);
  assert.equal(button("下一个匹配").props.disabled, true);
  assert.equal(nodes(app.tree, "p").some(node => node.props.role === "status"), false);
  button("搜索").props.onClick();
  await app.settle();
  assert.deepEqual(searches, [["known", false]]);
  assert.equal(button("下一个匹配").props.disabled, false);
  button("下一个匹配").props.onClick();
  button("上一个匹配").props.onClick();
  assert.deepEqual(searches, [["known", false], ["known", false], ["known", true]]);
  const beforeEdit = clears;
  input().props.onChange({ target: { value: "missing" } });
  await app.settle();
  assert.equal(clears, beforeEdit + 1);
  assert.equal(searches.length, 3);
  assert.equal(button("下一个匹配").props.disabled, true);
  button("搜索").props.onClick();
  await app.settle();
  assert.equal(nodes(app.tree, "p").some(node => node.props.role === "status"), true);
  input().props.onChange({ target: { value: "" } });
  await app.settle();
  assert.equal(searches.length, 4);
  assert.equal(nodes(app.tree, "p").some(node => node.props.role === "status"), false);
  assert.equal(button("搜索").props.disabled, true);
  app.cleanup();
});

test("独立窗口 IME 选字不查询，确认输入后 Enter 和 Shift+Enter 才搜索", async () => {
  const { app, pane } = await attachedWindow();
  const searches: [string, boolean][] = [];
  pane().props.onReady({
    focus() {}, clearSearch() {},
    search(query: string, previous = false) {
      searches.push([query, previous]);
      return true;
    },
  });
  pane().props.onSearchRequest();
  await app.settle();
  const input = () => nodes(app.tree, "input")[0];
  const panel = () => nodes(app.tree, "div").find(
    node => node.props.className === "session-window-search",
  )!;
  let prevented = 0;
  const enter = (keyCode: number, isComposing = false, shiftKey = false) => {
    panel().props.onKeyDown({
      key: "Enter", shiftKey, target: input().props.ref.current,
      nativeEvent: { keyCode, isComposing },
      preventDefault() { prevented++; },
    });
  };
  input().props.onCompositionStart();
  input().props.onChange({ target: { value: "趣" } });
  await app.settle();
  enter(13);
  assert.deepEqual(searches, []);
  assert.equal(prevented, 0);
  input().props.onCompositionEnd();
  enter(229);
  enter(13, true);
  assert.deepEqual(searches, []);
  assert.equal(prevented, 0);
  enter(13);
  await app.settle();
  enter(13, false, true);
  assert.deepEqual(searches, [["趣", false], ["趣", true]]);
  assert.equal(prevented, 2);
  assert.equal(app.calls.some(call => call.command === "write_session"), false);
  app.cleanup();
});

test("独立窗口支持仅用 Touch ID 锁定，关闭搜索并保留原移交", async () => {
  const claim = payload();
  const transfer = {
    id: claim.id,
    serial: claim.serial,
    transferId: claim.transferId,
    snapshot: claim.payload.terminal,
    onEvent: {},
  };
  const app = mount({
    subject: "AttachedSessionWindow",
    sessionUnlockMethods: { pin: false, biometrics: true },
    props: {
      prepared: { claim, transfer },
      blocked: false,
      closeError: "",
      outgoingTransfer: { current: null },
      canMoveWindow: () => true,
      onDismissCloseError() {},
      onTransferError() {},
      onClose() {},
    },
  });
  const pane = () => nodes(app.tree, "TerminalPane")[0];
  const button = (label: string) =>
    nodes(app.tree, "button").find((node) => node.props["aria-label"] === label)!;
  pane().props.onReady({ focus() {}, clearSearch() {} });
  pane().props.onStarted();
  await app.settle();
  button("搜索终端内容").props.onClick();
  await app.settle();
  assert.equal(nodes(app.tree, "input").some(node => node.props["aria-label"] === "搜索终端内容"), true);
  button("锁定会话").props.onClick();
  await app.settle();
  assert.equal(nodes(app.tree, "input").some(node => node.props["aria-label"] === "搜索终端内容"), false);
  assert.equal(button("搜索终端内容").props.disabled, true);
  assert.equal(pane().props.blockInput, false);
  assert.equal(pane().props.transfer, transfer);
  assert.deepEqual(pane().props.unlockSession.methods, {
    pin: false,
    biometrics: true,
  });
  pane().props.unlockSession.onUnlock();
  await app.settle();
  assert.equal(pane().props.unlockSession, undefined);
  assert.equal(button("搜索终端内容").props.disabled, false);
  assert.equal(pane().props.transfer, transfer);
  app.cleanup();
});

test("仅用 Touch ID 的会话无 PIN 输入，取消后可重试解锁", async () => {
  let attempts = 0;
  let unlocked = 0;
  const app = mount({
    subject: "SessionLockOverlay",
    props: {
      active: true,
      methods: { pin: false, biometrics: true },
      onUnlock() {
        unlocked++;
      },
    },
    async authenticateBiometrics() {
      if (++attempts === 1) throw "Touch ID 验证已取消。";
    },
  });
  const button = () => nodes(app.tree, "button")[0];
  assert.equal(nodes(app.tree, "input").length, 0);
  assert.equal(nodes(app.tree, "button").length, 1);
  assert.equal(button().props.type, "button");
  assert.equal(button().props["aria-label"], "使用 Touch ID 解锁");

  button().props.onClick();
  await app.settle();
  assert.equal(unlocked, 0);
  assert.equal(button().props.disabled, false);
  assert.equal(
    nodes(app.tree, "span").find((node) => node.props.role === "alert")?.props
      .children,
    "Touch ID 验证已取消。",
  );

  button().props.onClick();
  await app.settle();
  assert.equal(unlocked, 1);
  assert.equal(attempts, 2);
  app.cleanup();
});

test("PIN 解锁使用原生 PIN 校验，失败后保持锁定并允许重试", async () => {
  let attempts = 0;
  let unlocked = 0;
  const app = mount({
    subject: "SessionLockOverlay",
    props: {
      active: true,
      methods: { pin: true, biometrics: false },
      onUnlock() {
        unlocked++;
      },
    },
    async verifyPin() {
      if (++attempts === 1) throw "PIN 不正确。";
    },
  });
  const input = () => nodes(app.tree, "input")[0];
  const alert = () =>
    nodes(app.tree, "span").find((node) => node.props.role === "alert")?.props
      .children;
  async function submit(pin: string) {
    input().props.onChange({
      currentTarget: { value: pin, selectionStart: pin.length },
    });
    await app.settle();
    nodes(app.tree, "form")[0].props.onSubmit({ preventDefault() {} });
    await app.settle();
  }

  assert.equal(input().props["aria-label"], "输入会话 PIN");
  assert.equal(nodes(app.tree, "button").length, 1);
  await submit("Ab12");
  assert.equal(unlocked, 0);
  assert.equal(alert(), "PIN 不正确。");
  assert.equal(input().props.disabled, false);
  assert.equal(input().props.value, "");
  assert.deepEqual(
    app.calls.map(({ command, args }) => [command, Object.entries(args)]),
    [["verify_session_pin", [["pin", "Ab12"]]]],
  );

  await submit("Xy34");
  assert.equal(unlocked, 1);
  assert.equal(alert(), undefined);
  assert.deepEqual(
    app.calls.map(({ command, args }) => [command, Object.entries(args)]),
    [
      ["verify_session_pin", [["pin", "Ab12"]]],
      ["verify_session_pin", [["pin", "Xy34"]]],
    ],
  );
  app.cleanup();
});

test("输入被窗口归属或访问保护拒绝时明确失败，后续FIFO继续但不伪造进程故障", async () => {
  const source = ts.createSourceFile(
    "TerminalPane.tsx",
    readFileSync(
      new URL("./components/TerminalPane.tsx", import.meta.url),
      "utf8",
    ),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  let input = "", canSendInput = "";
  function visit(node: ts.Node) {
    if (
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === "enqueueInput"
    )
      input = node.initializer!.getText(source);
    if (ts.isVariableDeclaration(node) && node.name.getText(source) === "canSendInput")
      canSendInput = node.initializer!.getText(source);
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.ok(input);
  const errors: string[] = [],
    processErrors: string[] = [],
    sent: string[] = [];
  const rejected = new Error("window access locked");
  const context: any = {
    exports: {},
    id: "same-native-id",
    ended: false,
    disposed: false,
    moving: false,
    attaching: false,
    restoring: false,
    transferPaused: false,
    challengeRef: { current: null },
    serial: false,
    writeCommand: "write_session",
    inputQueue: Promise.resolve(),
    inputLockEpoch: { current: 0 },
    t: (key: string) => key,
    callbacks: {
      current: {
        request: { kind: "ssh" },
        onInputError: (message: string) => errors.push(message),
      },
    },
    reportError: (error: unknown) => processErrors.push(String(error)),
    invoke: async () => {
      throw rejected;
    },
  };
  runInNewContext(
    ts.transpileModule(`const canSendInput = ${canSendInput}; exports.enqueue = ${input};`, {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
    }).outputText,
    context,
  );
  await assert.rejects(
    context.exports.enqueue("first"),
    (error) => error === rejected,
  );
  await context.inputQueue;
  assert.deepEqual(errors, [String(rejected)]);
  assert.equal(processErrors.length, 0);
  context.invoke = async (_command: string, args: { data: string }) => {
    sent.push(args.data);
  };
  await context.exports.enqueue("second");
  assert.deepEqual(sent, ["second"]);

  const delayed = deferred<void>();
  context.inputQueue = delayed.promise;
  const queued = context.exports.enqueue("queued user command");
  const queuedMouse = context.exports.enqueue("\x1b[<0;12;1M", true);
  const blocked = assert.rejects(queued, /会话已锁定/);
  context.callbacks.current.unlockSession = () => {};
  context.inputLockEpoch.current++;
  await assert.rejects(
    context.exports.enqueue("new user command"),
    /会话已锁定/,
  );
  await context.exports.enqueue("\x1b[<0;12;1m", true);
  const deviceReply = context.exports.enqueue("device reply", true);
  context.callbacks.current.unlockSession = undefined;
  delayed.resolve();
  await blocked;
  await queuedMouse;
  await deviceReply;
  assert.deepEqual(sent, ["second", "device reply"]);
  assert.equal(processErrors.length, 0);
});

test("main入口仅session-*窗口加载轻量会话模块，主窗口才加载App", async () => {
  const source = ts.transpileModule(
    readFileSync(new URL("./main.tsx", import.meta.url), "utf8"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        jsx: ts.JsxEmit.ReactJSX,
        target: ts.ScriptTarget.ES2022,
      },
    },
  ).outputText;
  for (const label of ["session-original", "main"]) {
    const imported: string[] = [],
      rendered: Element[] = [];
    runInNewContext(source, {
      exports: {},
      document: { getElementById: () => ({ setAttribute() {} }) },
      navigator: { languages: ["en"] },
      require(name: string) {
        if (name === "react-dom/client")
          return {
            default: {
              createRoot: () => ({
                render: (element: Element) => rendered.push(element),
              }),
            },
          };
        if (name === "react/jsx-runtime")
          return { jsx: (type: any, props: any) => ({ type, props }) };
        if (name === "@tauri-apps/api/core") return { isTauri: () => true };
        if (name === "@tauri-apps/api/webviewWindow")
          return { getCurrentWebviewWindow: () => ({ label }) };
        if (name === "@tauri-apps/api/event") return {};
        if (name === "./i18n")
          return { resolveLanguage: () => "en", loadLanguage: async () => {} };
        if (name === "./SessionWindow") {
          imported.push(name);
          return { SessionWindow: "SessionWindow" };
        }
        if (name === "./App") {
          imported.push(name);
          return { App: "App" };
        }
        if (name.endsWith(".css")) return {};
        throw new Error("Unexpected import " + name);
      },
    });
    await setImmediate();
    assert.deepEqual(imported, [
      label === "main" ? "./App" : "./SessionWindow",
    ]);
    assert.equal(rendered[0].type, label === "main" ? "App" : "SessionWindow");
  }
});
