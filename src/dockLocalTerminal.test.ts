import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { resolveAppAppearance } from "./appTheme.ts";

const app = ts.createSourceFile(
  "App.tsx", readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX,
);
let source = "";
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "openDockLocalTerminals")
    source = node.getText(app);
  ts.forEachChild(node, visit);
}
visit(app);
assert.ok(source);
const compiled = ts.transpileModule(source + "\nexports.open = openDockLocalTerminals;", {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;

function fixture(queue = ["request-one", "request-two"]) {
  const state = {
    calls: [] as { command: string; args: any }[],
    windows: [] as any[],
    saving: [] as boolean[],
    errors: [] as string[],
  };
  const preferences = Object.freeze({
    theme: "nord", appearance: "night",
    appFont: Object.freeze({ kind: "system", family: "Original App Font" }),
    terminalFont: Object.freeze({ kind: "system", family: "Menlo" }),
  });
  const context: Record<string, any> = {
    exports: {}, desktop: true, isMac: true, sessionWindowReady: true,
    mainPresented: {current: true},
    broadcastContext: { current: { ready: true, workspaceLocked: false } },
    saveInFlight: { current: false }, unlockInFlight: { current: false },
    mainWindowClosing: { current: false }, dockRequestInFlight: { current: false },
    dataDirectoryRevisionRef: { current: 7 }, sessionWindowContext: "source-context",
    sessionWindowAppearance: { current: { preferences, systemDark: true, resolvedLanguage: "ja" } },
    resolveAppAppearance,
    t: (key: string) => key,
    setSaving: (value: boolean) => state.saving.push(value),
    notify: (message: string) => state.errors.push(message),
    async invoke(command: string, args: any) {
      state.calls.push({ command, args });
      if (command === "claim_dock_local_terminal_request") return queue.length === 0 ? null : queue[0];
      if (command === "open_local_terminal_window") {
        assert.equal(queue[0], args.requestId);
        queue.shift();
        state.windows.push(args.payload);
        return "session-" + args.requestId;
      }
      assert.fail("Unexpected command: " + command);
    },
  };
  runInNewContext(compiled, context);
  return { open: context.exports.open as () => Promise<void>, context, state, queue, preferences };
}

test("Dock每次点击直接创建一个独立默认本地终端，沿用外观且不创建主窗口会话", async () => {
  const f = fixture();
  await f.open();
  assert.equal(f.state.windows.length, 2);
  for (const [index, payload] of f.state.windows.entries()) {
    assert.equal(payload.session.key, ["request-one", "request-two"][index]);
    assert.equal(payload.session.title, "本地终端");
    assert.deepEqual(JSON.parse(JSON.stringify(payload.session.request)), { kind: "local" });
    assert.equal(payload.session.directoryRevision, 7);
    assert.equal(payload.session.status, "starting");
    assert.equal(payload.session.history.length, 0);
    assert.equal(payload.terminal, undefined);
    assert.equal(payload.sourceContext, "source-context");
    assert.equal(payload.appFont, f.preferences.appFont);
    assert.equal(payload.terminalFont, f.preferences.terminalFont);
    assert.equal(payload.language, "ja");
    assert.equal(payload.theme, "nord");
    assert.equal(payload.colorScheme, "dark");
  }
  assert.equal(f.queue.length, 0);
  assert.deepEqual(f.state.saving, [true, false]);
  assert.deepEqual(f.state.errors, []);
  assert.equal(f.context.saveInFlight.current, false);
  assert.equal(f.context.dockRequestInFlight.current, false);
});

test("未就绪、未解锁、其它存储操作或窗口关闭时不领取Dock请求", async () => {
  for (const update of [
    (c: any) => { c.desktop = false; }, (c: any) => { c.isMac = false; },
    (c: any) => { c.sessionWindowReady = false; },
    (c: any) => { c.mainPresented.current = false; },
    (c: any) => { c.broadcastContext.current.ready = false; },
    (c: any) => { c.broadcastContext.current.workspaceLocked = true; },
    (c: any) => { c.saveInFlight.current = true; },
    (c: any) => { c.unlockInFlight.current = true; },
    (c: any) => { c.mainWindowClosing.current = true; },
    (c: any) => { c.dockRequestInFlight.current = true; },
  ]) {
    const f = fixture();
    update(f.context);
    await f.open();
    assert.equal(f.state.calls.length, 0);
    assert.equal(f.queue.length, 2);
    assert.deepEqual(f.state.saving, []);
  }
});

test("空队列不切换saving状态，避免空领取触发重复effect", async () => {
  const f = fixture([]);
  await f.open();
  assert.equal(f.state.calls.length, 1);
  assert.deepEqual(f.state.saving, []);
  assert.equal(f.context.saveInFlight.current, false);
});

test("等待原生领取期间重复通知不创建第二个consumer", async () => {
  const f = fixture(["request-one"]);
  const original = f.context.invoke;
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  f.context.invoke = async (command: string, args: any) => {
    if (command === "claim_dock_local_terminal_request" && f.state.calls.length === 0)
      await pending;
    return original(command, args);
  };
  const opening = f.open();
  await f.open();
  assert.equal(f.state.calls.length, 0);
  release();
  await opening;
  assert.equal(f.state.windows.length, 1);
});

test("读取队首期间其它保存开始时保留请求，也不清除其它操作的保存标记", async () => {
  const f = fixture(["request-one"]);
  const original = f.context.invoke;
  f.context.invoke = async (command: string, args: any) => {
    const result = await original(command, args);
    if (command === "claim_dock_local_terminal_request")
      f.context.saveInFlight.current = true;
    return result;
  };
  await f.open();
  assert.equal(f.state.windows.length, 0);
  assert.deepEqual(f.queue, ["request-one"]);
  assert.equal(f.context.saveInFlight.current, true);
  assert.deepEqual(f.state.saving, []);
});

test("创建失败显示真实错误并释放状态，不自动重试已消费的动作", async () => {
  const f = fixture(["failed", "next"]);
  const original = f.context.invoke;
  f.context.invoke = async (command: string, args: any) => {
    if (command === "open_local_terminal_window" && args.requestId === "failed") {
      f.queue.shift();
      throw new Error("WebView creation failed");
    }
    return original(command, args);
  };
  await f.open();
  assert.deepEqual(f.state.errors, ["Error: WebView creation failed"]);
  assert.equal(f.context.saveInFlight.current, false);
  assert.equal(f.context.dockRequestInFlight.current, false);
  await f.open();
  assert.equal(f.state.windows.length, 1);
  assert.equal(f.state.windows[0].session.key, "next");
});
