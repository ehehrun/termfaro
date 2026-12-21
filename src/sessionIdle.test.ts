import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { newHost, type Host } from "./types.ts";
import { sameHostConnection } from "./hostIdentity.ts";

const pane = ts.createSourceFile("TerminalPane.tsx",
  readFileSync(new URL("./components/TerminalPane.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const editor = ts.createSourceFile("HostEditor.tsx",
  readFileSync(new URL("./components/HostEditor.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
function find(source: ts.SourceFile, predicate: (node: ts.Node) => boolean) {
  const nodes: ts.Node[] = [];
  function visit(node: ts.Node) { if (predicate(node)) nodes.push(node); ts.forEachChild(node, visit); }
  visit(source);
  assert.equal(nodes.length, 1, "Expected one actual component handler");
  return nodes[0];
}
const variable = (name: string) => "const " + find(pane, node =>
  ts.isVariableDeclaration(node) && node.name.getText(pane) === name).getText(pane) + ";";
const func = (name: string) => find(pane, node => ts.isFunctionDeclaration(node) && node.name?.text === name).getText(pane);
const controller = (name: string) => (find(pane, node => ts.isPropertyAssignment(node) &&
  node.name.getText(pane) === name) as ts.PropertyAssignment).initializer.getText(pane);
const channel = find(pane, node => ts.isBinaryExpression(node) && node.left.getText(pane) === "channel.onmessage") as ts.BinaryExpression;
const registration = find(pane, node => ts.isForOfStatement(node) &&
  node.expression.getText(pane) === "activityEvents" &&
  node.statement.getText(pane).includes("addEventListener")).getText(pane);
const compiled = ts.transpileModule(`
  exports.mount = function(invoke, clock, request) {
    let id = 'native-a', ended = false, disposed = false, restoring = false;
    let moving = false, attaching = false, transferPaused = false;
    let activityTimer = null, activityPending = false, inputQueue = Promise.resolve();
    let pendingAcknowledgement = 0, transferBarrier = null;
    let unmounted = false, transferred = false, closePromise = null;
    let transferId = null, reconnectPromise = null;
    const started = Promise.resolve(id), committed = true, closeCommand = 'close_session';
    const writeCommand = 'write_session', ackCommand = 'ack_session', serial = false, telnet = false;
    const challengeRef = { current: null }, shellReadyRef = { current: true }, inputLockEpoch = { current: 0 };
    const inputErrors = [], errors = [], exits = [], writes = [], listeners = new Map();
    let terminalInput;
    const term = {
      termfaroTransferState: {composing: false},
      options: {}, write(value, done) { writes.push(String(value)); done?.(); },
      onData(callback) { terminalInput = callback; return {dispose(){}}; },
    };
    const callbacks = {current: {
      request, blockInput: false, unlockSession: undefined,
      onInputError(error) {inputErrors.push(error)}, onError(error) {errors.push(error)},
      onExit(code) {exits.push(code)},
    }};
    const element = {addEventListener(type, callback) { listeners.set(type, callback); }};
    const setTimeout = clock.setTimeout, clearTimeout = clock.clearTimeout;
    const t = (key, values = {}) => key.replace(/\\{(\\w+)\\}/g, (_, name) => String(values[name]));
    const broadcastCommandError = () => null, setChallenge = () => {};
    const serializeAddon = {}, historyNonce = null, historyAvailable = false, reportedDirectory = null;
    const captureTerminalSnapshot = () => ({data: 'retained screen'}), cancelTransfer = async () => {}, resize = () => {};
    const reportError = error => errors.push(String(error));
    ${["recordsActivity", "canRecordActivity", "touchActivity", "stopActivity", "recordActivity", "activityEvents", "handleActivity"].map(variable).join("\n")}
    ${registration}
    ${["updateInputState", "canSendInput", "enqueueInput", "send", "canSendCommand", "sendCommand", "input"].map(variable).join("\n")}
    ${func("reportExit")}
    ${func("close")}
    const event = ${channel.right.getText(pane)};
    const prepareTransfer = ${controller("prepareTransfer")};
    const markTransferred = ${controller("markTransferred")};
    return {
      dom(type, trusted = true) { listeners.get(type)?.({type, isTrusted: trusted}); },
      autoInput(data) {terminalInput(data)}, setRequest(value) {callbacks.current.request = value}, send, sendCommand, event, close, prepareTransfer, markTransferred,
      inputErrors, errors, exits, writes,
      flags(value) {
        if ('restoring' in value) restoring = value.restoring;
        if ('moving' in value) moving = value.moving;
        if ('attaching' in value) attaching = value.attaching;
        if ('id' in value) id = value.id;
        if ('blockInput' in value) callbacks.current.blockInput = value.blockInput;
        if ('locked' in value) callbacks.current.unlockSession = value.locked ? {} : undefined;
        if ('challenge' in value) challengeRef.current = value.challenge ? {} : null;
      },
    };
  };
`, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
function mount(options: {kind?: string; idle?: number; rejectTouch?: boolean} = {}) {
  const calls: {command: string; args: any}[] = [];
  let now = 0, sequence = 0;
  const timers = new Map<number, {at: number; callback(): void}>();
  const clock = {
    setTimeout(callback: () => void, delay: number) { const id = ++sequence; timers.set(id, {at: now + delay, callback}); return id; },
    clearTimeout(id: number) {timers.delete(id)},
  };
  const context: any = {exports: {}, Uint8Array};
  runInNewContext(compiled, context);
  const app = context.exports.mount(async (command: string, args: unknown) => {
    calls.push({command, args});
    if (command === "touch_session_activity" && options.rejectTouch) throw new Error("Wrong session owner");
    if (command === "prepare_session_transfer") return "transfer-ticket";
  }, clock, {kind: options.kind ?? "ssh", host: {idleTimeoutMinutes: options.idle}});
  return {
    ...app, calls,
    touches: () => calls.filter(call => call.command === "touch_session_activity"),
    advance(ms: number) {
      const target = now + ms;
      while (true) {
        const next = [...timers].filter(([, timer]) => timer.at <= target).sort((a,b) => a[1].at - b[1].at)[0];
        if (!next) break;
        timers.delete(next[0]); now = next[1].at; next[1].callback();
      }
      now = target;
    },
    pending: () => timers.size,
  };
}
const settle = async () => {for (let i = 0; i < 6; i++) await Promise.resolve();};

test("default and disabled SSH sessions never schedule activity reports while running commands or receiving output", async () => {
  for (const idle of [undefined, 0]) {
    const app = mount({idle});
    app.dom("keydown"); app.dom("paste");
    await app.send("tail -f application.log");
    app.event({type: "output", data: [65]});
    app.advance(31 * 60 * 1000);
    await settle();
    assert.equal(app.touches().length, 0);
    assert.equal(app.pending(), 0);
    assert.ok(app.calls.some((call: {command: string}) => call.command === "write_session"));
  }
});

test("activity eligibility belongs to the launched connection rather than later host edits", () => {
  const enabled = mount({idle: 30});
  enabled.setRequest({kind: "ssh", host: {idleTimeoutMinutes: 0}});
  enabled.dom("keydown");
  assert.equal(enabled.touches().length, 1);
  const disabled = mount();
  disabled.setRequest({kind: "ssh", host: {idleTimeoutMinutes: 30}});
  disabled.dom("keydown"); disabled.advance(2000);
  assert.equal(disabled.touches().length, 0);
  assert.equal(disabled.pending(), 0);
});

test("actual terminal callbacks count trusted operations; passive output, protocol replies and focus never extend idle", async () => {
  const app = mount({idle: 30});
  app.dom("keydown", false); app.dom("mousemove"); app.dom("focus");
  app.event({type: "output", data: [65]});
  app.autoInput("\x1b[1;1R");
  await settle();
  assert.equal(app.touches().length, 0);
  assert.ok(app.calls.some((call: {command: string}) => call.command === "write_session"));
  app.dom("pointerdown");
  assert.equal(app.touches().length, 1);
  for (const type of ["keydown", "wheel", "paste", "compositionstart", "compositionupdate", "compositionend"])
    app.dom(type);
  assert.equal(app.touches().length, 1);
  app.advance(999); assert.equal(app.touches().length, 1);
  app.advance(1); assert.equal(app.touches().length, 2);
  app.advance(10000); assert.equal(app.touches().length, 2);
  assert.equal(app.pending(), 0);
  assert.deepEqual(app.touches().map((call: {args: {id: string}}) => call.args.id), ["native-a", "native-a"]);
});

test("explicit snippet/controller input counts; aborted dispatch and automatic device replies do not", async () => {
  const app = mount({idle: 30});
  await app.send("df -h");
  assert.equal(app.touches().length, 1);
  await app.sendCommand("pwd", () => true, true);
  app.advance(1000);
  assert.equal(app.touches().length, 2);
  await assert.rejects(app.sendCommand("pwd", () => false, true), /无法接收命令/);
  app.autoInput("\x1b[?1;2c");
  await settle(); app.advance(2000);
  assert.equal(app.touches().length, 2);
});

test("locks, restore, move, authentication and absent native IDs suppress activity until usable", () => {
  for (const flag of ["locked", "restoring", "moving", "attaching", "blockInput", "challenge"]) {
    const app = mount({idle: 30}); app.flags({[flag]: true}); app.dom("keydown"); app.advance(2000);
    assert.equal(app.touches().length, 0, flag);
    app.flags({[flag]: false}); app.dom("paste"); assert.equal(app.touches().length, 1, flag);
  }
  const waiting = mount({idle: 30}); waiting.flags({id: null}); waiting.dom("keydown");
  assert.equal(waiting.touches().length, 0);
  waiting.flags({id: "new-native-id"}); waiting.dom("keydown");
  assert.equal(waiting.touches()[0].args.id, "new-native-id");
  for (const app of [mount(), mount({idle: 0}), mount({kind: "local"}), mount({kind: "telnet"})]) {
    app.dom("keydown"); app.advance(2000); assert.equal(app.touches().length, 0);
  }
});

test("close and actual Exit cancel trailing callbacks; idle notice preserves subsequent real exit code", async () => {
  const closed = mount({idle: 30}); closed.dom("keydown"); closed.dom("keydown");
  await closed.close(); closed.advance(5000); closed.dom("paste");
  assert.equal(closed.touches().length, 1);
  assert.equal(closed.pending(), 0);
  const app = mount({idle: 30}); app.dom("keydown"); app.dom("keydown");
  app.event({type: "idleTimeout", minutes: 30});
  assert.match(app.writes[0], /空闲 30 分钟/);
  assert.equal(app.exits.length, 0); assert.equal(app.errors.length, 0);
  app.event({type: "exit", code: 0}); app.advance(2000); app.dom("keydown");
  assert.deepEqual(Array.from(app.exits), [0]);
  assert.match(app.writes[1], /退出码 0/);
  assert.equal(app.touches().length, 1);
  assert.equal(app.pending(), 0);
});

test("failed activity IPC is visible and never changes session status", async () => {
  const app = mount({idle: 30, rejectTouch: true}); app.dom("keydown"); await settle();
  assert.match(app.inputErrors[0], /Wrong session owner/);
  assert.equal(app.errors.length, 0); assert.equal(app.exits.length, 0);
});

test("moving flushes the last actual operation before ownership transfer, then the old pane stops touching", async () => {
  const app = mount({idle: 30}); app.dom("keydown"); app.dom("keydown");
  const pending = app.prepareTransfer();
  app.dom("keydown");
  await settle();
  assert.deepEqual(app.calls.map((call: {command: string}) => call.command),
    ["touch_session_activity", "touch_session_activity", "prepare_session_transfer"]);
  assert.equal(app.touches()[1].args.id, "native-a");
  app.event({type: "transferPaused", transferId: "transfer-ticket"});
  const snapshot = await pending;
  assert.equal(snapshot.id, "native-a");
  app.markTransferred();
  app.advance(5000); app.dom("paste");
  assert.equal(app.pending(), 0); assert.equal(app.touches().length, 2);
});

// Run the editor's real choice and save callbacks, preserving optional fields exactly.
const choice = find(editor, node => ts.isJsxSelfClosingElement(node) && node.tagName.getText(editor) === "ChoiceField" &&
  node.attributes.properties.some(attr => ts.isJsxAttribute(attr) && attr.name.getText(editor) === "label" && attr.getText(editor).includes("空闲自动断开"))) as ts.JsxSelfClosingElement;
function attribute(name: string) {
  const attr = choice.attributes.properties.find(attr => ts.isJsxAttribute(attr) && attr.name.getText(editor) === name) as ts.JsxAttribute;
  return (attr.initializer as ts.JsxExpression).expression!.getText(editor);
}
const initialChoice = find(editor, node => ts.isVariableDeclaration(node) && ts.isArrayBindingPattern(node.name) &&
  node.name.getText(editor) === "[idleTimeoutChoice, setIdleTimeoutChoice]") as ts.VariableDeclaration;
const editorCompiled = ts.transpileModule(`
  exports.mount = function(host) {
    let draft = host, idleTimeoutChoice = (${(initialChoice.initializer as ts.CallExpression).arguments[0].getText(editor)})(), error = '';
    const protocol = host.protocol ?? 'ssh', selectedCredential = undefined;
    const tagsText = host.tags.join(', '), password = '', keySource = null, actionInFlight = {current: false};
    const saved = [], t = (key, values = {}) => key.replace(/\\{(\\w+)\\}/g, (_, name) => String(values[name]));
    const field = (key, value) => {draft = {...draft, [key]: value}};
    const setIdleTimeoutChoice = value => {idleTimeoutChoice = value};
    const setBusy = () => {}, setPicker = () => {}, setError = value => {error = value};
    const onSave = async value => {saved.push(value)}, onClose = () => {};
    ${find(editor, node => ts.isFunctionDeclaration(node) && node.name?.text === "save").getText(editor)}
    const select = ${attribute("onChange")};
    return {select, save: () => save({preventDefault(){}}), custom: value => field('idleTimeoutMinutes',value),
      choice: () => idleTimeoutChoice, draft: () => draft, error: () => error, saved,
      options: ${attribute("options")},
    };
  };
`, {compilerOptions: {module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022}}).outputText;
function mountEditor(host: Host = newHost()) {
  const context: any = {exports: {}, sameHostConnection}; runInNewContext(editorCompiled, context);
  return context.exports.mount(host);
}

test("host default stays absent; presets/custom/off round trip without changing connection or detected icon", async () => {
  const host = {...newHost(), detectedIcon: "linux" as const};
  const app = mountEditor(host);
  assert.equal(app.choice(), "default");
  assert.equal(app.options.find((option: {value: string}) => option.value === "default").label,
    "使用默认（不自动断开）");
  await app.save();
  assert.equal(app.saved[0].idleTimeoutMinutes, undefined);
  assert.equal(Object.hasOwn(app.saved[0], "idleTimeoutMinutes"), false);
  const explicitThirty = mountEditor({...host, idleTimeoutMinutes: 30});
  assert.equal(explicitThirty.choice(), "30"); await explicitThirty.save();
  assert.equal(explicitThirty.saved[0].idleTimeoutMinutes, 30);
  for (const [choice, value] of [["5", 5], ["15", 15], ["30", 30], ["60", 60], ["off", 0]] as const) {
    app.select(choice); await app.save();
    assert.equal(app.saved.at(-1).idleTimeoutMinutes, value);
    assert.equal(app.saved.at(-1).detectedIcon, "linux");
    assert.equal(sameHostConnection(host, app.saved.at(-1)), true);
  }
  app.select("custom"); app.custom(73); await app.save();
  assert.equal(app.saved.at(-1).idleTimeoutMinutes, 73);
  const reload = mountEditor(app.saved.at(-1)); assert.equal(reload.choice(), "custom");
  app.select("default"); await app.save(); assert.equal(app.saved.at(-1).idleTimeoutMinutes, undefined);
  for (const invalid of [0, -1, 1441, 1.5, NaN]) {
    const invalidApp = mountEditor(host); invalidApp.select("custom"); invalidApp.custom(invalid); await invalidApp.save();
    assert.equal(invalidApp.saved.length, 0); assert.match(invalidApp.error(), /1–1440/);
  }
});
