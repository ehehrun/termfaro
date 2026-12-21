import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";

type Challenge = {
  type: "auth";
  sessionId: string;
  promptId: string;
  prompt: string;
  kind: "secret";
  canUseCredential: boolean;
};
type Lifecycle = {
  answer(answer: string | null, useCredential: boolean): Promise<void>;
  close(): Promise<void>;
  event(event: Challenge | { type: "exit"; code: number } | { type: "output"; data: number[] } | { type: "shellReady" }): void;
  lock(): void;
  unmount(): void;
  reconnect(): void;
  queryReconnect(): void;
  canSendCommand(): boolean;
  state(): {
    challenge: Challenge | null;
    ended: boolean;
    disposed: boolean;
    shellReady: boolean;
    inputEnabled: boolean;
    cursorBlink: boolean;
    ready: number;
    writes: string[];
    errors: string[];
    exits: number[];
  };
};

const source = ts.createSourceFile(
  "TerminalPane.tsx",
  readFileSync(new URL("./components/TerminalPane.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
function find(predicate: (node: ts.Node) => boolean): ts.Node {
  const matches: ts.Node[] = [];
  const visit = (node: ts.Node) => {
    if (predicate(node)) matches.push(node);
    ts.forEachChild(node, visit);
  };
  visit(source);
  assert.equal(matches.length, 1, "Expected one matching lifecycle node");
  return matches[0];
}
function declaration(name: string) {
  return find((node) => ts.isFunctionDeclaration(node) && node.name?.text === name).getText(source);
}
function variable(name: string) {
  return "const " + find((node) => ts.isVariableDeclaration(node) && node.name.getText(source) === name).getText(source) + ";";
}
const channelAssignment = find((node) =>
  ts.isBinaryExpression(node) && node.left.getText(source) === "channel.onmessage",
) as ts.BinaryExpression;

// Execute the actual auth, close and exit handlers together; native IPC is the only async boundary.
const compiled = ts.transpileModule(String.raw`
  function lifecycle({ invoke, started, challenge, onAuthenticationRequested }) {
    let disposed = false, unmounted = false, ended = false, transferred = false, reconnecting = false;
    let closePromise = null, transferBarrier = null, reconnectPromise = null;
    let id = challenge.sessionId, restoring = false, transferPaused = false;
    let moving = false, attaching = false, shellReadyReported = false;
    let activityTimer = null, activityPending = false;
    const clearTimeout = () => {};
    const committed = true, closeCommand = "close_session", serial = false;
    const challengeRef = { current: challenge };
    const shellReadyRef = { current: true };
    let challengeState = challenge, ready = 0;
    const writes = [], errors = [], exits = [];
    const callbacks = { current: {
      onExit: (code) => exits.push(code),
      onError: (error) => errors.push(error),
      onShellReady: () => ready++,
      onAuthenticationRequested,
      request: { kind: "ssh" },
    } };
    const term = { options: { cursorBlink: true, disableStdin: false }, write: (text) => writes.push(text) };
    const t = (text, values = {}) => text.replace(/\{(\w+)\}/g, (_, key) => String(values[key]));
    const setChallenge = (next) => {
      challengeState = typeof next === "function" ? next(challengeState) : next;
    };
    ${variable("updateInputState")}
    ${variable("reportShellReady")}
    ${variable("canSendCommand")}
    ${variable("stopActivity")}
    ${declaration("reportExit")}
    ${declaration("close")}
    ${declaration("answerAuth")}
    const event = ${channelAssignment.right.getText(source)};
    return {
      answer: (answer, useCredential) => answerAuth(challenge, answer, useCredential),
      close, event, canSendCommand,
      lock: () => { callbacks.current.unlockSession = {}; },
      unmount: () => { unmounted = true; challengeRef.current = null; },
      reconnect: () => { reconnecting = true; reconnectPromise = Promise.resolve(); },
      queryReconnect: () => { reconnectPromise = Promise.resolve(); },
      state: () => ({ challenge: challengeState, ended, disposed, shellReady: shellReadyRef.current,
        inputEnabled: !term.options.disableStdin, cursorBlink: term.options.cursorBlink, ready, writes, errors, exits }),
    };
  }
  globalThis.createLifecycle = lifecycle;
`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const context = {
  createLifecycle: undefined as unknown as (scope: Record<string, unknown>) => Lifecycle,
};
runInNewContext(compiled, context);
const original: Challenge = {
  type: "auth", sessionId: "session-original", promptId: "prompt-original",
  prompt: "OTP Code:", kind: "secret", canUseCredential: false,
};
const next: Challenge = { ...original, promptId: "prompt-next" };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}
function mount(
  invoke: (command: string, args: Record<string, unknown>) => Promise<void> = async () => {},
  started = Promise.resolve(original.sessionId),
  onAuthenticationRequested?: () => void,
) {
  const calls: { command: string; args: Record<string, unknown> }[] = [];
  const app = context.createLifecycle({
    challenge: original, started, onAuthenticationRequested,
    invoke: async (command: string, args: Record<string, unknown>) => {
      calls.push({ command, args });
      await invoke(command, args);
    },
  });
  return { ...app, calls };
}
async function settle() {
  for (let i = 0; i < 8; i++) await Promise.resolve();
}

test("只有实际认证事件唤起所属标签，输出、ShellReady 及已退出连接的迟到问题不抢焦点", () => {
  let focused = 0;
  const app = mount(undefined, undefined, () => focused++);
  app.event({ type: "output", data: [65] });
  app.event({ type: "shellReady" });
  assert.equal(focused, 0, "复用已认证网关没有 Auth 事件时不切换标签");
  app.event(next);
  assert.equal(focused, 1);
  assert.equal(app.state().challenge, next);
  app.event({ type: "output", data: [66] });
  app.event({ type: "shellReady" });
  assert.equal(focused, 1);
  app.event({ type: "exit", code: 255 });
  app.event(original);
  assert.equal(focused, 1);
  assert.equal(app.state().challenge, null);
});

test("取消立即解除认证遮罩并禁止输入，关闭完成后按退出处理而非认证成功", async () => {
  const pending = deferred<void>();
  const app = mount(() => pending.promise);
  const cancelling = app.answer(null, false);
  const immediate = app.state();
  assert.equal(immediate.challenge, null);
  assert.equal(immediate.ended, true);
  assert.equal(immediate.disposed, true);
  assert.equal(immediate.shellReady, false);
  assert.equal(immediate.inputEnabled, false);
  assert.equal(app.canSendCommand(), false);
  assert.equal(immediate.cursorBlink, false);
  assert.equal(immediate.ready, 0);
  await settle();
  assert.equal(app.calls.length, 1);
  assert.equal(app.calls[0].command, "close_session");
  assert.equal(app.calls[0].args.id, original.sessionId);
  assert.deepEqual(Object.keys(app.calls[0].args), ["id"]);
  assert.equal(app.state().exits.length, 0);
  pending.resolve(); await cancelling;
  assert.deepEqual(Array.from(app.state().exits), [255]);
  assert.match(app.state().writes[0], /255/);
  assert.equal(app.state().ready, 0);
  assert.equal(app.canSendCommand(), false);
});

test("认证请求早于启动回复时，取消仍解除遮罩并等待实际session ID清理", async () => {
  const started = deferred<string>();
  const app = mount(undefined, started.promise);
  const cancelling = app.answer(null, false);
  assert.equal(app.state().challenge, null);
  assert.equal(app.state().inputEnabled, false);
  await settle();
  assert.equal(app.calls.length, 0);
  started.resolve(original.sessionId); await cancelling;
  assert.equal(app.calls.length, 1);
  assert.equal(app.calls[0].args.id, original.sessionId);
  assert.deepEqual(Array.from(app.state().exits), [255]);
});

test("重复取消和后续清理复用同一关闭操作，不重复关闭原生连接", async () => {
  const pending = deferred<void>();
  const app = mount(() => pending.promise);
  const first = app.answer(null, false);
  const second = app.answer(null, false);
  const cleanup = app.close();
  await settle();
  assert.equal(app.calls.length, 1);
  pending.resolve(); await first; await second; await cleanup;
  assert.equal(app.calls.length, 1);
  assert.deepEqual(Array.from(app.state().exits), [255]);
});

test("原生关闭失败解除弹窗并显示真实错误，不伪造已退出，也不以重试掩盖清理失败", async () => {
  const app = mount(async () => { throw new Error("Could not terminate SSH process"); });
  await app.answer(null, false);
  assert.equal(app.state().challenge, null);
  assert.equal(app.state().inputEnabled, false);
  assert.equal(app.state().exits.length, 0);
  assert.equal(app.state().ready, 0);
  assert.match(app.state().errors[0], /Could not terminate SSH process/);
  await assert.rejects(app.close(), /Could not terminate SSH process/);
  assert.equal(app.calls.length, 1);
});

test("正常答复保留原文与prompt目标，失败不清状态也不报告就绪", async () => {
  const app = mount();
  await app.answer("Ab1  ", false);
  assert.equal(app.calls.length, 1);
  assert.equal(app.calls[0].command, "answer_session_auth");
  assert.equal(app.calls[0].args.id, original.sessionId);
  assert.equal(app.calls[0].args.promptId, original.promptId);
  assert.equal(app.calls[0].args.answer, "Ab1  ");
  assert.equal(app.calls[0].args.useCredential, false);
  assert.equal(app.state().challenge, null);
  assert.equal(app.state().ready, 1);
  const rejected = mount(async () => { throw new Error("SSH 认证问题已结束或不匹配。"); });
  await assert.rejects(rejected.answer("raw-otp", false), /SSH 认证问题已结束或不匹配/);
  assert.equal(rejected.state().challenge, original);
  assert.equal(rejected.state().ready, 0);
});

test("新认证问题和真正退出事件使旧弹窗的提交及取消失效", async () => {
  for (const event of [next, { type: "exit" as const, code: 1 }]) {
    for (const answer of ["old-answer", null]) {
      const app = mount();
      app.event(event);
      await app.answer(answer, false);
      assert.equal(app.calls.length, 0);
      assert.equal(app.state().challenge, event.type === "auth" ? next : null);
      assert.equal(app.state().ready, 0);
      assert.equal(app.state().ended, event.type === "exit");
    }
  }
});

test("在途答复的迟到成功不清除新prompt或复活已退出、已卸载状态", async () => {
  for (const boundary of ["new-prompt", "exit", "unmount"] as const) {
    const pending = deferred<void>();
    const app = mount(() => pending.promise);
    const answering = app.answer("old-answer", false);
    if (boundary === "new-prompt") app.event(next);
    if (boundary === "exit") app.event({ type: "exit", code: 7 });
    if (boundary === "unmount") app.unmount();
    pending.resolve(); await answering;
    assert.equal(app.state().challenge, boundary === "new-prompt" ? next : boundary === "exit" ? null : original);
    assert.equal(app.state().ready, 0);
    assert.deepEqual(Array.from(app.state().exits), boundary === "exit" ? [7] : []);
  }
});

test("关闭完成时原pane已卸载或已开始重连，不用旧取消结果覆盖新状态", async () => {
  for (const boundary of ["unmount", "reconnect"] as const) {
    const pending = deferred<void>();
    const app = mount(() => pending.promise);
    const cancelling = app.answer(null, false);
    await settle();
    app[boundary]();
    pending.resolve(); await cancelling;
    assert.equal(app.state().challenge, null);
    assert.equal(app.state().exits.length, 0);
    assert.equal(app.state().errors.length, 0);
    assert.equal(app.state().ready, 0);
  }
});

test("重连仅在查询目录期间，取消关闭结果仍更新退出或错误状态", async () => {
  for (const failed of [false, true]) {
    const pending = deferred<void>();
    const app = mount(() => pending.promise);
    const cancelling = app.answer(null, false);
    await settle();
    app.queryReconnect();
    if (failed) pending.reject(new Error("Could not terminate SSH process")); else pending.resolve();
    await cancelling;
    assert.equal(app.state().challenge, null);
    assert.equal(app.canSendCommand(), false);
    assert.equal(app.state().ready, 0);
    if (failed) {
      assert.match(app.state().errors[0], /Could not terminate SSH process/);
      assert.equal(app.state().exits.length, 0);
    } else {
      assert.deepEqual(Array.from(app.state().exits), [255]);
      assert.equal(app.state().errors.length, 0);
    }
  }
});

test("已经锁定的会话不能从旧认证窗口发送答复或取消", async () => {
  for (const answer of ["raw-answer", null]) {
    const app = mount();
    app.lock();
    await assert.rejects(app.answer(answer, false), /会话已锁定/);
    assert.equal(app.calls.length, 0);
    assert.equal(app.state().challenge, original);
    assert.equal(app.state().ready, 0);
  }
});
