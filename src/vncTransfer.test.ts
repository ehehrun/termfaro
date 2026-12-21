import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const file = ts.createSourceFile("VncPane.tsx",
  readFileSync(new URL("./components/VncPane.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const names = ["createConnection", "frameRows", "send", "releaseInput", "prepareTransfer", "cancelTransfer"];
const functions = new Map<string, string>();
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name && names.includes(node.name.text))
    functions.set(node.name.text, node.getText(file));
  ts.forEachChild(node, visit);
}
visit(file);
assert.equal(functions.size, names.length);
const compiled = ts.transpileModule([...functions.values()].join("\n") +
  "\nexports.api = {createConnection,prepareTransfer,cancelTransfer};", {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;

function fixture() {
  const pixels = Uint8ClampedArray.from({ length: 16 }, (_, index) => index * 13);
  const calls: { command: string; args: any; options: any }[] = [];
  const screen = { width: 2, height: 2, getContext: () => ({ getImageData: () => ({ data: pixels }) }) };
  const context: Record<string, any> = {
    exports: {}, Uint8Array,
    connection: { current: null }, canvas: { current: screen },
    callbacks: { current: { active: false, locked: undefined, blockInput: false } },
    keys: { current: new Map() }, pointer: { current: { x: 0, y: 0, buttons: 0 } },
    t: (key: string) => key,
    fail: (_connection: unknown, error: unknown) => { throw error; },
    async invoke(command: string, args: any, options: any) {
      calls.push({ command, args, options });
      if (command === "prepare_session_transfer") return "existing-ticket";
      if (["write_vnc_session", "write_vnc_transfer_frame", "cancel_session_transfer"].includes(command)) return;
      assert.fail("Unexpected VNC command: " + command);
    },
  };
  runInNewContext(compiled, context);
  const api = context.exports.api;
  const current = api.createConnection("existing-native-id", true);
  context.connection.current = current;
  return { api, context, current, calls, pixels, screen };
}

test("非激活VNC释放按键后移交同一连接和已有像素，不重新连接；取消恢复原连接", async () => {
  const f = fixture();
  f.current.heldKeys.add(0xffe3);
  const prepared = await f.api.prepareTransfer();
  assert.equal(prepared.transferId, "existing-ticket");
  assert.equal(f.context.connection.current, f.current);
  assert.equal(f.current.id, "existing-native-id");
  assert.equal(f.current.moving, true);
  assert.deepEqual(f.calls.map(({ command }) => command), [
    "write_vnc_session", "prepare_session_transfer", "write_vnc_transfer_frame",
  ]);
  assert.equal(f.calls[0].args.input.down, false);
  assert.equal(f.current.heldKeys.size, 0);
  const upload = f.calls[2];
  assert.equal(upload.options.headers["session-id"], "existing-native-id");
  assert.equal(upload.options.headers["transfer-id"], "existing-ticket");
  assert.deepEqual(Array.from(upload.args), Array.from(f.pixels));
  await f.api.cancelTransfer();
  assert.equal(f.current.moving, false);
  assert.equal(f.current.ticket, null);
  assert.equal(f.context.connection.current, f.current);
  assert.equal(f.context.canvas.current, f.screen);
});

test("允许非激活迁移仍保留锁定、输入、所有权和正在迁移检查", async () => {
  for (const block of [
    (f: ReturnType<typeof fixture>) => { f.context.callbacks.current.locked = { pin: true, biometrics: false }; },
    (f: ReturnType<typeof fixture>) => { f.context.callbacks.current.blockInput = true; },
    (f: ReturnType<typeof fixture>) => { f.current.owned = false; },
    (f: ReturnType<typeof fixture>) => { f.current.moving = true; },
    (f: ReturnType<typeof fixture>) => { f.context.connection.current = null; },
  ]) {
    const f = fixture();
    block(f);
    await assert.rejects(f.api.prepareTransfer(), /此会话当前无法移至独立窗口/);
    assert.deepEqual(f.calls, []);
  }
});

test("VNC画面上传失败取消现有移交，恢复同一源连接且保留真实错误", async () => {
  const f = fixture();
  const original = f.context.invoke;
  const failure = new Error("Frame upload failed");
  f.context.invoke = async (command: string, args: any, options: any) => {
    if (command === "write_vnc_transfer_frame") throw failure;
    return original(command, args, options);
  };
  await assert.rejects(f.api.prepareTransfer(), error => error === failure);
  assert.equal(f.current.moving, false);
  assert.equal(f.current.ticket, null);
  assert.equal(f.context.connection.current, f.current);
  assert.equal(f.context.canvas.current, f.screen);
  assert.deepEqual(f.calls.map(({ command }) => command), ["prepare_session_transfer", "cancel_session_transfer"]);
});
