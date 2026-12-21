import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { buildSync } from "esbuild";
import ts from "typescript";
import type { Terminal } from "@xterm/xterm";
import {
  captureTerminalSnapshot,
  restoreTerminalSnapshot,
} from "./terminalTransfer.ts";

const require = createRequire(import.meta.url);
const { SerializeAddon } = require("@xterm/addon-serialize");
const project = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const xterm = resolve(project, "node_modules/@xterm/xterm");
const runtimes = {
  bundle: readFileSync(resolve(xterm, "lib/xterm.js"), "utf8"),
  source: buildSync({
    entryPoints: [resolve(xterm, "src/browser/public/Terminal.ts")],
    bundle: true,
    platform: "node",
    format: "cjs",
    write: false,
    nodePaths: [resolve(xterm, "src")],
    resolveExtensions: [".ts", ".d.ts", ".js"],
    tsconfigRaw: { compilerOptions: { experimentalDecorators: true } },
    logLevel: "silent",
  }).outputFiles[0].text,
};
const translate = (key: string) => key;
const local = {
  historyNonce: "session-integration-nonce",
  historyAvailable: true,
  reportedDirectory: "/tmp/terminal-transfer",
  shellReady: true,
};

function fixture(runtime: string) {
  const module = { exports: {} };
  vm.runInNewContext(runtime, {
    module,
    exports: module.exports,
    setTimeout,
    clearTimeout,
    process: { title: "node" },
    navigator: { userAgent: "Termfaro transfer test", platform: "MacIntel" },
  });
  const { Terminal: Constructor } =
    module.exports as typeof import("@xterm/xterm");
  const terminal = new Constructor({
    cols: 24,
    rows: 6,
    scrollback: 5000,
    cursorBlink: true,
    cursorStyle: "bar",
    disableStdin: false,
  });
  const addon = new SerializeAddon();
  terminal.loadAddon(addon);
  return { terminal, addon };
}

const write = (terminal: Terminal, data: string | Uint8Array) =>
  new Promise<void>((done) => terminal.write(data, done));

function screen(terminal: Terminal, which: "normal" | "alternate") {
  const buffer = terminal.buffer[which];
  return {
    cursorX: buffer.cursorX,
    cursorY: buffer.cursorY,
    lines: Array.from({ length: buffer.length }, (_, y) => {
      const line = buffer.getLine(y)!;
      return Array.from({ length: terminal.cols }, (_, x) => {
        const cell = line.getCell(x)!;
        return [
          cell.getChars(),
          cell.getWidth(),
          cell.getFgColor(),
          cell.getBgColor(),
          cell.isBold(),
          cell.isUnderline(),
          cell.isInverse(),
        ];
      });
    }),
  };
}

for (const [variant, runtime] of Object.entries(runtimes)) {
  test(`${variant}: partial CSI/OSC/DCS and UTF-8/UTF-16 cannot become a checkpoint`, async (t) => {
    for (const [first, second] of [
      ["\x1b[", "31mred"],
      ["\x1b]0;pending", "\x07complete"],
      ["\x1bP$q", "m\x1b\\complete"],
      ["\ud83d", "\ude00"],
      [new Uint8Array([0xe6, 0x97]), new Uint8Array([0xa5])],
    ] as const) {
      const { terminal, addon } = fixture(runtime);
      t.after(() => terminal.dispose());
      await write(terminal, first);
      assert.throws(
        () => captureTerminalSnapshot(terminal, addon, local, translate),
        /未完成/,
      );
      await write(terminal, second);
      assert.equal(terminal.termfaroTransferState.ready, true);
      assert.equal(
        captureTerminalSnapshot(terminal, addon, local, translate).shellReady,
        true,
      );
    }
  });

  test(`${variant}: framebuffer, alternate screen, scrolling region, mouse and hidden cursor survive`, async (t) => {
    const source = fixture(runtime);
    const target = fixture(runtime);
    t.after(() => {
      source.terminal.dispose();
      target.terminal.dispose();
    });
    source.terminal.options.fontSize = 21;
    await write(
      source.terminal,
      "normal\r\n\x1b[38;2;40;180;90m彩色 English\x1b[0m\r\n" +
        "\x1b[?1049h\x1b[2;5r\x1b[3;4H\x1b[1;31mTUI" +
        "\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[?2004h",
    );
    const snapshot = captureTerminalSnapshot(
      source.terminal,
      source.addon,
      local,
      translate,
    );
    assert.equal(snapshot.fontSize, 21);
    const replies: string[] = [];
    target.terminal.onData((data) => replies.push(data));
    await restoreTerminalSnapshot(target.terminal, snapshot);
    assert.deepEqual(
      screen(target.terminal, "normal"),
      screen(source.terminal, "normal"),
    );
    assert.deepEqual(
      screen(target.terminal, "alternate"),
      screen(source.terminal, "alternate"),
    );
    assert.deepEqual(
      { ...target.terminal.modes },
      { ...source.terminal.modes },
    );
    assert.deepEqual(
      JSON.parse(JSON.stringify(target.terminal.termfaroTransferState)),
      JSON.parse(JSON.stringify(source.terminal.termfaroTransferState)),
    );
    assert.deepEqual(replies, []);
    assert.equal(target.terminal.options.disableStdin, true);
    assert.equal(snapshot.historyNonce, local.historyNonce);
    assert.equal(snapshot.reportedDirectory, local.reportedDirectory);
    await write(source.terminal, "\x1b[?1049l\x1b[0m resumed");
    await write(target.terminal, "\x1b[?1049l\x1b[0m resumed");
    assert.deepEqual(
      screen(target.terminal, "normal"),
      screen(source.terminal, "normal"),
    );
  });

  test(`${variant}: focus during replay keeps the receiving cursor initialized`, async (t) => {
    const source = fixture(runtime);
    const target = fixture(runtime);
    t.after(() => {
      source.terminal.dispose();
      target.terminal.dispose();
    });
    await write(source.terminal, "# he");
    const snapshot = captureTerminalSnapshot(
      source.terminal,
      source.addon,
      local,
      translate,
    );
    assert.equal(snapshot.checkpoint.cursorInitialized, false);

    const restored = restoreTerminalSnapshot(target.terminal, snapshot);
    // This is the real cursor initialization called by xterm's textarea focus handler.
    const { _core: core } = target.terminal as unknown as {
      _core: { _showCursor(): void };
    };
    core._showCursor();
    assert.equal(
      target.terminal.termfaroTransferState.checkpoint.cursorInitialized,
      true,
    );
    await restored;
    assert.equal(
      target.terminal.termfaroTransferState.checkpoint.cursorInitialized,
      true,
    );
    assert.equal(target.terminal.termfaroTransferState.cursorHidden, false);
  });

  test(`${variant}: origin coordinates and scrollback survive at the original size`, async (t) => {
    const source = fixture(runtime);
    const target = fixture(runtime);
    t.after(() => {
      source.terminal.dispose();
      target.terminal.dispose();
    });
    await write(
      source.terminal,
      Array.from({ length: 30 }, (_, n) => `line ${n}\r\n`).join(""),
    );
    source.terminal.scrollToLine(3);
    const normal = captureTerminalSnapshot(
      source.terminal,
      source.addon,
      local,
      translate,
    );
    await restoreTerminalSnapshot(target.terminal, normal);
    assert.equal(
      target.terminal.buffer.active.viewportY,
      source.terminal.buffer.active.viewportY,
    );
    assert.deepEqual(
      screen(target.terminal, "normal"),
      screen(source.terminal, "normal"),
    );
    await write(source.terminal, "\x1b[2;5r\x1b[?6h\x1b[2;3Horigin");
    const origin = captureTerminalSnapshot(
      source.terminal,
      source.addon,
      local,
      translate,
    );
    const second = fixture(runtime);
    t.after(() => second.terminal.dispose());
    await restoreTerminalSnapshot(second.terminal, origin);
    assert.deepEqual(
      screen(second.terminal, "normal"),
      screen(source.terminal, "normal"),
    );
  });

  test(`${variant}: active IME, special charset and unrepresentable pending wrap leave source intact`, async (t) => {
    const { terminal, addon } = fixture(runtime);
    t.after(() => terminal.dispose());
    const core = (
      terminal as unknown as { _core: { _compositionHelper: unknown } }
    )._core;
    core._compositionHelper = {
      isComposing: true,
      isSendingComposition: false,
    };
    assert.throws(
      () => captureTerminalSnapshot(terminal, addon, local, translate),
      /未完成/,
    );
    core._compositionHelper = {
      isComposing: false,
      isSendingComposition: true,
    };
    assert.throws(
      () => captureTerminalSnapshot(terminal, addon, local, translate),
      /未完成/,
    );
    core._compositionHelper = undefined;
    await write(terminal, "\x1b(0q");
    const before = screen(terminal, "normal");
    assert.throws(
      () => captureTerminalSnapshot(terminal, addon, local, translate),
      /特殊字符集/,
    );
    assert.deepEqual(screen(terminal, "normal"), before);
    await write(terminal, "\x1b(B\x1b[2;5r\x1b[3;1H" + "x".repeat(24));
    assert.throws(
      () => captureTerminalSnapshot(terminal, addon, local, translate),
      /一行输出/,
    );
    await write(terminal, "\r");
    assert.doesNotThrow(() =>
      captureTerminalSnapshot(terminal, addon, local, translate),
    );
  });

  test(`${variant}: saved cursor attributes, custom tabs and combining continuations remain exact`, async (t) => {
    for (const [initial, continuation] of [
      ["\x1b[31;4m\x1b[4;8H\x1b7\x1b[0m\x1b[1;1Hhello", "\x1b8X"],
      ["\x1b[3g\x1b[1;5H\x1bH\x1b[1;1H", "a\tX"],
      ["a", "\u0301"],
      ["\x1b[35mnormal\x1b[?1049h\x1b[32mTUI", "\x1b[?1049lX"],
    ]) {
      const source = fixture(runtime);
      const target = fixture(runtime);
      t.after(() => {
        source.terminal.dispose();
        target.terminal.dispose();
      });
      await write(source.terminal, initial);
      const snapshot = captureTerminalSnapshot(
        source.terminal,
        source.addon,
        local,
        translate,
      );
      await restoreTerminalSnapshot(
        target.terminal,
        JSON.parse(JSON.stringify(snapshot)),
      );
      await write(source.terminal, continuation);
      await write(target.terminal, continuation);
      assert.deepEqual(
        screen(target.terminal, "normal"),
        screen(source.terminal, "normal"),
      );
      assert.deepEqual(
        screen(target.terminal, "alternate"),
        screen(source.terminal, "alternate"),
      );
    }
  });

  test(`${variant}: latent charset mappings and OSC 8 links are rejected without discarding state`, async (t) => {
    for (const input of [
      "\x1b)0",
      "\x1b]8;;https://example.com\x07link\x1b]8;;\x07",
    ]) {
      const { terminal, addon } = fixture(runtime);
      t.after(() => terminal.dispose());
      await write(terminal, input);
      const before = screen(terminal, "normal");
      assert.throws(
        () => captureTerminalSnapshot(terminal, addon, local, translate),
        /特殊字符集|OSC 8/,
      );
      assert.deepEqual(screen(terminal, "normal"), before);
      await write(terminal, " continuation");
      assert.match(
        terminal.buffer.normal.getLine(0)!.translateToString(),
        /continuation/,
      );
    }
  });

  test(`${variant}: restore never answers embedded terminal queries`, async (t) => {
    const { terminal, addon } = fixture(runtime);
    t.after(() => terminal.dispose());
    const snapshot = captureTerminalSnapshot(terminal, addon, local, translate);
    const replies: string[] = [];
    terminal.onData((data) => replies.push(data));
    await restoreTerminalSnapshot(terminal, {
      ...snapshot,
      data: snapshot.data + "\x1b[6n\x1b[c",
    });
    assert.deepEqual(replies, []);
  });
}

const paneSource = ts.createSourceFile(
  "TerminalPane.tsx",
  readFileSync(resolve(project, "src/components/TerminalPane.tsx"), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
function paneFunction(name: string) {
  const matches: ts.Node[] = [];
  function visit(node: ts.Node) {
    if (
      (ts.isVariableDeclaration(node) || ts.isPropertyAssignment(node)) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name &&
      node.initializer !== undefined
    )
      matches.push(node.initializer);
    if (ts.isFunctionDeclaration(node) && node.name?.text === name)
      matches.push(node);
    ts.forEachChild(node, visit);
  }
  visit(paneSource);
  assert.equal(matches.length, 1, name);
  return ts.transpileModule(`(${matches[0].getText(paneSource)})`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
}
const prepareCode = paneFunction("prepareTransfer");
const cancelCode = paneFunction("cancelTransfer");
const transferredCode = paneFunction("markTransferred");
const closeCode = paneFunction("close");
const startCode = paneFunction("started");

test("重连只清理一次旧进程，清理失败时保留错误并阻止新进程启动", async () => {
  for (const failed of [false, true]) {
    const closed: string[] = [];
    const messages: string[] = [];
    let restarts = 0;
    const context = vm.createContext({
      callbacks: { current: {
        request: { kind: "ssh" }, canReconnect: () => true, onReconnecting() {},
      } },
      telnet: false, moving: false, attaching: false, unmounted: false,
      transferred: false, disposed: false, committed: true, reconnecting: false,
      reconnectPromise: null, closePromise: null, transferBarrier: null,
      challengeRef: { current: null }, shellReadyRef: { current: true },
      expectedDirectory: { current: null }, term: { options: {} },
      started: Promise.resolve("old-id"), closeCommand: "close_session",
      setChallenge() {}, stopActivity() {}, updateInputState() {},
      setCleanupError(message: string) { messages.push(message); },
      setConnectionRevision() { restarts++; },
      t: (key: string, values: {error: string}) => key.replace("{error}", values.error),
      async invoke(command: string, args: {id: string}) {
        if (command === "get_data_directory") return { directory: "/current" };
        assert.equal(command, "close_session");
        closed.push(args.id);
        if (failed) throw "Operation not permitted (os error 1)";
      },
    });
    context.close = vm.runInContext(closeCode, context);
    const reconnect = vm.runInContext(paneFunction("reconnect"), context) as () => Promise<void>;
    const pending = reconnect();
    assert.equal(reconnect(), pending);
    if (failed) {
      await assert.rejects(pending, /旧连接清理失败.*Operation not permitted/);
      assert.match(messages[0], /关闭此标签.*os error 1/);
      await assert.rejects(reconnect(), /旧连接清理失败/);
      assert.equal(restarts, 0);
    } else {
      await pending;
      assert.equal(restarts, 1);
      assert.equal(messages.length, 0);
    }
    assert.deepEqual(closed, ["old-id"]);
  }
});

test("production controller waits for the Channel barrier and input FIFO; rollback resumes the same terminal", async (t) => {
  const { terminal, addon } = fixture(runtimes.bundle);
  t.after(() => terminal.dispose());
  await write(terminal, "existing output");
  let releaseInput!: () => void;
  let releasePrepare!: (id: string) => void;
  const calls: { command: string; args: Record<string, unknown> }[] = [];
  const context = vm.createContext({
    id: "original-native-id",
    serial: false,
    telnet: true,
    ended: false,
    disposed: false,
    moving: false,
    attaching: false,
    transferPaused: false,
    activityPending: false,
    stopActivity() {},
    transferId: null,
    transferBarrier: null,
    transferred: false,
    unmounted: false,
    reconnectPromise: null,
    callbacks: { current: { blockInput: false } },
    challengeRef: { current: null },
    term: terminal,
    serializeAddon: addon,
    captureTerminalSnapshot,
    historyNonce: null,
    historyAvailable: false,
    reportedDirectory: null,
    shellReadyRef: { current: true },
    t: translate,
    inputQueue: new Promise<void>((resolve) => {
      releaseInput = resolve;
    }),
    invoke(command: string, args: Record<string, unknown>) {
      calls.push({ command, args });
      if (command === "prepare_session_transfer")
        return new Promise<string>((resolve) => {
          releasePrepare = resolve;
        });
      return Promise.resolve();
    },
    resize() {},
  });
  context.updateInputState = () => {
    terminal.options.disableStdin = context.transferPaused;
  };
  context.cancelTransfer = vm.runInContext(cancelCode, context);
  const prepare = vm.runInContext(prepareCode, context) as () => Promise<
    import("./terminalTransfer.ts").PreparedTerminalTransfer
  >;
  const pending = prepare();
  assert.equal(context.moving, true);
  assert.equal(calls.length, 0);
  releaseInput();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(calls[0].command, "prepare_session_transfer");
  assert.equal(calls[0].args.protocol, "telnet");
  releasePrepare("handoff-token");
  let finished = false;
  void pending.then(() => {
    finished = true;
  });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(
    finished,
    false,
    "IPC reply is not the Channel metadata barrier",
  );
  context.historyNonce = "nonce-delivered-before-barrier";
  context.historyAvailable = true;
  context.transferBarrier.resolve("handoff-token");
  const prepared = await pending;
  assert.equal(prepared.id, "original-native-id");
  assert.equal(
    prepared.snapshot.historyNonce,
    "nonce-delivered-before-barrier",
  );
  assert.equal(terminal.options.disableStdin, true);
  await context.cancelTransfer();
  assert.equal(context.moving, false);
  assert.equal(terminal.options.disableStdin, false);
  assert.deepEqual(
    calls.map((call) => call.command),
    ["prepare_session_transfer", "cancel_session_transfer"],
  );
});

test("production transfer cleanup never closes the native ID that the new window owns", async () => {
  const calls: string[] = [];
  const context = vm.createContext({
    transferred: false,
    stopActivity() {},
    disposed: false,
    transferBarrier: null,
    shellReadyRef: { current: true },
    updateInputState() {},
    term: { options: { cursorBlink: true } },
    started: Promise.resolve("original-native-id"),
    committed: true,
    closePromise: null,
    closeCommand: "close_session",
    t: translate,
    invoke(command: string) {
      calls.push(command);
      return Promise.resolve();
    },
  });
  const markTransferred = vm.runInContext(
    transferredCode,
    context,
  ) as () => void;
  const close = vm.runInContext(closeCode, context) as () => Promise<void>;
  markTransferred();
  await close();
  assert.equal(context.disposed, true);
  assert.deepEqual(calls, []);
});

test("production attachment restores first, commits once and returns its existing native ID without starting a process", async (t) => {
  const original = fixture(runtimes.bundle);
  const target = fixture(runtimes.bundle);
  t.after(() => {
    original.terminal.dispose();
    target.terminal.dispose();
  });
  await write(original.terminal, "retained output");
  const snapshot = captureTerminalSnapshot(
    original.terminal,
    original.addon,
    local,
    translate,
  );
  let finishCommit!: () => void;
  const calls: string[] = [];
  const context = vm.createContext({
    transfer: {
      id: "original-native-id",
      transferId: "handoff-token",
      snapshot,
    },
    term: target.terminal,
    restoreTerminalSnapshot,
    callbacks: { current: {} },
    unmounted: false,
    restoring: true,
    attaching: true,
    committed: false,
    t: translate,
    updateInputState() {},
    invoke(command: string) {
      calls.push(command);
      assert.deepEqual(
        screen(target.terminal, "normal"),
        screen(original.terminal, "normal"),
      );
      return new Promise<void>((resolve) => {
        finishCommit = resolve;
      });
    },
  });
  const started = vm.runInContext(startCode, context) as Promise<string>;
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual(calls, ["commit_session_window"]);
  assert.equal(context.attaching, true);
  finishCommit();
  assert.equal(await started, "original-native-id");
  assert.equal(context.committed, true);
  assert.equal(context.attaching, false);
});

test("production standalone local startup uses one profile-free start_session call and the current store", async () => {
  const request = { kind: "local" };
  const channel = {};
  const calls: { command: string; args: Record<string, unknown> }[] = [];
  const context = vm.createContext({
    transfer: undefined,
    connectionRevision: 0,
    callbacks: { current: { request } },
    expectedDirectory: { current: "/current-store" },
    channel,
    async invoke(command: string, args: Record<string, unknown>) {
      calls.push({ command, args });
      return "new-local-native-id";
    },
  });
  const started = vm.runInContext(startCode, context) as Promise<string>;
  assert.equal(await started, "new-local-native-id");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].command, "start_session");
  assert.equal(calls[0].args.request, request);
  assert.equal("profile" in request, false);
  assert.equal(calls[0].args.expectedDirectory, "/current-store");
  assert.equal(calls[0].args.onEvent, channel);
  assert.equal(calls[0].args.trackShell, false);
  assert.equal(calls[0].args.managedAuth, false);
});
