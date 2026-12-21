import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { newHost } from "./types.ts";
import { sameHostConnection } from "./hostIdentity.ts";
import { snippetAppliesToHost, snippetTerminalCommandError } from "./snippets.ts";
import { broadcastCommandError } from "./broadcastCommand.ts";

const source = (file: string) => ts.createSourceFile(file,
  readFileSync(new URL(file, import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const pane = source("./components/TerminalPane.tsx"), app = source("./App.tsx");
function find(file: ts.SourceFile, matches: (node: ts.Node) => boolean) {
  const found: ts.Node[] = [];
  function visit(node: ts.Node) { if (matches(node)) found.push(node); ts.forEachChild(node, visit); }
  visit(file);
  assert.equal(found.length, 1, "Expected one production input handler");
  return found[0];
}
const variable = (name: string) => "const " + find(pane, node => ts.isVariableDeclaration(node) &&
  node.name.getText(pane) === name).getText(pane) + ";";
const dispatch = find(app, node => ts.isFunctionDeclaration(node) && node.name?.text === "sendSnippet").getText(app);
const compiled = ts.transpileModule(`
  exports.mount = function(host, snippet, invoke, helpers, page) {
    let id = 'native-original', ended = false, disposed = false, moving = false;
    let attaching = false, restoring = false, transferPaused = false;
    let inputQueue = Promise.resolve(), focused = 0;
    const inputLockEpoch = {current: 0}, challengeRef = {current: null}, shellReadyRef = {current: false};
    const request = {kind: 'ssh', host}, callbacks = {current: {request,
      blockInput: false, unlockSession: undefined, onInputError(error) {inputErrors.push(error)}}};
    const inputErrors = [], notices = [], term = {write() {throw Error('Must not locally echo SSH input')}};
    const writeCommand = 'write_session', recordActivity = () => {};
    const t = key => key, serial = false;
    const {sameHostConnection, snippetAppliesToHost, snippetTerminalCommandError, broadcastCommandError} = helpers;
    ${["canSendInput", "enqueueInput", "send", "canSendCommand", "sendCommand"].map(variable).join("\n")}
    const controller = {send, canSendInput, sendCommand, canSendCommand, focus() {focused++}};
    const session = {key: 'target', request, status: 'running', directoryRevision: 4, locked: undefined};
    const workspaceRef = {current: {hosts: [host], snippets: [snippet]}};
    const layoutRef = {current: {key: session.key}}, getActiveSessionKey = layout => layout.key;
    const controllers = {current: new Map([[session.key, controller]])};
    const broadcastContext = {current: {page, ready: true, workspaceLocked: false, sessions: [session]}};
    const dataDirectoryRevisionRef = {current: 4}, snippetRunRevision = {current: 0};
    const snippetRunInFlight = {current: false}, pendingSnippetRun = {current: null};
    const dispatchNavigation = () => {}, notify = message => notices.push(message);
    ${dispatch}
    return {
      sendSnippet, send, sendCommand, canSendInput, canSendCommand, inputErrors, notices,
      workspaceRef, layoutRef, controllers, broadcastContext, dataDirectoryRevisionRef,
      snippetRunRevision, pendingSnippetRun, session, controller, focused: () => focused,
      flags(values) {
        if ('id' in values) id = values.id;
        if ('ended' in values) ended = values.ended;
        if ('disposed' in values) disposed = values.disposed;
        if ('moving' in values) moving = values.moving;
        if ('attaching' in values) attaching = values.attaching;
        if ('restoring' in values) restoring = values.restoring;
        if ('transferPaused' in values) transferPaused = values.transferPaused;
        if ('blockInput' in values) callbacks.current.blockInput = values.blockInput;
        if ('locked' in values) callbacks.current.unlockSession = values.locked ? {} : undefined;
        if ('challenge' in values) challengeRef.current = values.challenge ? {} : null;
        if ('shellReady' in values) shellReadyRef.current = values.shellReady;
        if ('lockEpoch' in values) inputLockEpoch.current = values.lockEpoch;
      },
      protocolInput(text) {return enqueueInput(text, true)},
    };
  };
`, {compilerOptions: {module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022}}).outputText;

function mount(options: {page?: string; invoke?: (command: string, args: {id: string; data: string}) => Promise<void>} = {}) {
  const host = newHost(), snippet = {id: "snippet", name: "Input", command: "  A#b$'c! ", group: "", hostIds: [host.id]};
  const calls: {id: string; data: string}[] = [];
  const context: any = {exports: {}};
  runInNewContext(compiled, context);
  const instance = context.exports.mount(host, snippet, async (command: string, args: {id: string; data: string}) => {
    assert.equal(command, "write_session");
    calls.push(args);
    await options.invoke?.(command, args);
  }, {sameHostConnection, snippetAppliesToHost, snippetTerminalCommandError, broadcastCommandError}, options.page ?? "sessions");
  return {...instance, calls, host, snippet};
}
function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>(done => {resolve = done});
  return {promise, resolve};
}
const settle = async () => {for (let index = 0; index < 6; index++) await Promise.resolve();};

test("explicit sidebar paste sends exact input plus one CR even without shell command readiness", async () => {
  for (const shellReady of [false, true]) {
    const state = mount(); state.flags({shellReady});
    await state.sendSnippet(state.snippet.id, true);
    assert.equal(state.calls.length, 1);
    assert.equal(state.calls[0].id, "native-original");
    assert.equal(state.calls[0].data, state.snippet.command + "\r");
    assert.equal(state.focused(), 1);
    assert.equal(state.canSendCommand(), shellReady);
  }
  const state = mount();
  await state.sendSnippet(state.snippet.id, false);
  assert.equal(state.calls[0].data, state.snippet.command);
});

test("library Run, pending automatic Run and broadcast retain the authenticated-shell gate", async () => {
  const library = mount({page: "snippets"});
  await assert.rejects(library.sendSnippet(library.snippet.id), /无法接收命令/);
  assert.equal(library.calls.length, 0);
  const pending = mount(), run = {host: pending.host};
  pending.pendingSnippetRun.current = run;
  await assert.rejects(pending.sendSnippet(pending.snippet.id, true, run), /无法接收命令/);
  await assert.rejects(pending.sendCommand("echo broadcast", () => true), /无法接收命令/);
  assert.equal(pending.calls.length, 0);
  pending.flags({shellReady: true, blockInput: true});
  await pending.sendSnippet(pending.snippet.id, true, run);
  assert.equal(pending.calls[0].data, pending.snippet.command + "\r");
  assert.equal(pending.canSendInput(), false);
});

test("manual paste rejects auth modal, blocked input, lock and transfer states before queuing", async () => {
  for (const flag of ["challenge", "blockInput", "locked", "moving", "attaching", "restoring", "transferPaused", "ended", "disposed"]) {
    const state = mount(); state.flags({[flag]: true});
    await assert.rejects(state.sendSnippet(state.snippet.id), /无法接收命令/);
    assert.equal(state.calls.length, 0, flag);
  }
});

test("queued sidebar input rechecks original target, data scope, contents and lifecycle", async () => {
  const changes: [string, (state: ReturnType<typeof mount>) => void][] = [
    ["native id", state => state.flags({id: "replacement"})],
    ["auth modal", state => state.flags({challenge: true})],
    ["block input", state => state.flags({blockInput: true})],
    ["lock epoch", state => state.flags({lockEpoch: 1})],
    ["locked session", state => {state.session.locked = {pin: true}}],
    ["move", state => state.flags({moving: true})],
    ["restore", state => state.flags({restoring: true})],
    ["transfer pause", state => state.flags({transferPaused: true})],
    ["ended", state => state.flags({ended: true})],
    ["directory", state => {state.dataDirectoryRevisionRef.current++}],
    ["target", state => {state.layoutRef.current.key = "other"}],
    ["controller", state => {state.controllers.current.delete("target")}],
    ["page", state => {state.broadcastContext.current.page = "hosts"}],
    ["workspace lock", state => {state.broadcastContext.current.workspaceLocked = true}],
    ["snippet text", state => {state.workspaceRef.current.snippets = [{...state.snippet, command: "changed"}]}],
    ["snippet binding", state => {state.workspaceRef.current.snippets = [{...state.snippet, hostIds: ["other"]}]}],
    ["host config", state => {state.workspaceRef.current.hosts = [{...state.host, port: 2223}]}],
  ];
  for (const [name, change] of changes) {
    const gate = deferred();
    const state = mount({invoke: async () => gate.promise});
    const first = state.send("in-flight"); await settle();
    const rejected = assert.rejects(state.sendSnippet(state.snippet.id), /无法接收命令|会话已锁定/, name);
    change(state); gate.resolve(); await first; await rejected;
    assert.equal(state.calls.length, 1, name);
    assert.equal(state.calls[0].data, "in-flight");
  }
});

test("locked panes retain automatic terminal replies while manual input is rejected", async () => {
  const state = mount(); state.flags({locked: true, blockInput: true, challenge: true});
  await assert.rejects(state.send("manual"), /会话已锁定/);
  await state.protocolInput("\x1b[1;1R");
  assert.equal(state.calls[0].data, "\x1b[1;1R");
  await state.protocolInput("\x1b[<0;12;1M");
  assert.equal(state.calls.length, 1);
});
