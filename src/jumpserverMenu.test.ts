import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { isDirectSsh, sameHostConnection } from "./hostIdentity.ts";
import { newHost, type Host, type HostProtocol } from "./types.ts";

test("仅普通 SSH 直连提供自动识别，跳板和非 SSH 连接保留手动图标", () => {
  const host = newHost();
  assert.equal(isDirectSsh(host), true);
  assert.equal(isDirectSsh({ ...host, protocol: "ssh", jumpserverMenu: false }), true);
  assert.equal(isDirectSsh({ ...host, jumpserverMenu: true }), false);
  assert.equal(isDirectSsh({ ...host, jumpserver: { asset: "A", username: "user" } }), false);
  assert.equal(isDirectSsh({ ...host, proxyJump: "via@example.com" }), false);
  assert.equal(isDirectSsh({ ...host, protocol: "telnet" }), false);
  assert.equal(isDirectSsh({ ...host, protocol: "vnc" }), false);
});

const source = ts.createSourceFile(
  "HostEditor.tsx",
  readFileSync(new URL("./components/HostEditor.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
let handler: ts.FunctionDeclaration;
const fields = new Map<string, ts.JsxSelfClosingElement>();
const state = new Map<string, string>();
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "selectConnection")
    handler = node;
  if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) &&
      ["protocol", "gateway"].includes(node.name.text))
    state.set(node.name.text, node.initializer!.getText(source));
  if (ts.isJsxSelfClosingElement(node) && node.tagName.getText(source) === "ChoiceField") {
    const label = node.attributes.properties.find(
      (attribute) => ts.isJsxAttribute(attribute) && attribute.name.getText(source) === "label",
    ) as ts.JsxAttribute;
    const expression = (label.initializer as ts.JsxExpression).expression as ts.CallExpression;
    fields.set((expression.arguments[0] as ts.StringLiteral).text, node);
  }
  ts.forEachChild(node, visit);
}
visit(source);
function fieldExpression(label: string, name: string) {
  const attribute = fields.get(label)!.attributes.properties.find(
    (item) => ts.isJsxAttribute(item) && item.name.getText(source) === name,
  ) as ts.JsxAttribute;
  return (attribute.initializer as ts.JsxExpression).expression!.getText(source);
}
const compiled = ts.transpileModule(
  handler!.getText(source) + ";globalThis.select = selectConnection;globalThis.selectPrimary = " +
    fieldExpression("连接方式", "onChange") + ";",
  { compilerOptions: { target: ts.ScriptTarget.ES2022 } },
).outputText;

function changeMode(host: Host, kind: HostProtocol | "jumpserver" | "jumpserverMenu", editingExisting = false, primary = false) {
  let draft = host;
  let cleared = 0;
  const context = {
    protocol: host.protocol ?? "ssh",
    editingExisting,
    clearAuthentication: () => cleared++,
    setDraft: (update: (previous: Host) => Host) => { draft = update(draft); },
    setIdleTimeoutChoice: () => {},
    select: undefined as unknown as (kind: string) => void,
    selectPrimary: undefined as unknown as (kind: string) => void,
  };
  runInNewContext(compiled, context);
  context[primary ? "selectPrimary" : "select"](kind);
  return { host: draft, cleared };
}

test("合并后的 JumpServer 入口默认进入交互菜单，保留 SSH 身份", () => {
  const original = { ...newHost(), username: "gateway-user", credentialId: "password" };
  const { host, cleared } = changeMode(original, "jumpserver", false, true);
  assert.equal(host.jumpserverMenu, true);
  assert.equal(host.jumpserver, undefined);
  assert.equal(host.port, 2222);
  assert.equal(host.username, original.username);
  assert.equal(host.credentialId, original.credentialId);
  assert.equal(cleared, 0);
});

test("空闲时长只保留在SSH协议，切换Telnet或VNC时移除", () => {
  const host = {...newHost(), idleTimeoutMinutes: 73};
  assert.equal(changeMode(host, "jumpserverMenu").host.idleTimeoutMinutes, 73);
  assert.equal(changeMode(host, "jumpserver").host.idleTimeoutMinutes, 73);
  for (const protocol of ["telnet", "vnc"] as const)
    assert.equal(changeMode(host, protocol).host.idleTimeoutMinutes, undefined);
});

test("已有资产直连显示同一个 JumpServer 入口和原模式，不改写资产字段", () => {
  const draft = {
    ...newHost(), port: 2202,
    jumpserver: { asset: "10.0.0.12", username: "root" },
    credentialId: "shared-password",
  };
  const original = JSON.stringify(draft);
  const values = ts.transpileModule(
    `const protocol = ${state.get("protocol")}; const gateway = ${state.get("gateway")};` +
      `globalThis.primary = ${fieldExpression("连接方式", "value")};` +
      `globalThis.mode = ${fieldExpression("JumpServer 模式", "value")};`,
    { compilerOptions: { target: ts.ScriptTarget.ES2022 } },
  ).outputText;
  const context = { draft, primary: "", mode: "" };
  runInNewContext(values, context);
  assert.equal(context.primary, "jumpserver");
  assert.equal(context.mode, "jumpserver");
  assert.equal(JSON.stringify(draft), original);
});

test("交互菜单显式选择保留同一 SSH 身份和代理，移除资产直连和自动启动命令", () => {
  const original: Host = {
    ...newHost(), username: "登录#user", credentialId: "saved-password",
    proxyJump: "proxy@jump.example:2202", startupCommand: "cd /data",
    note: "保持原始备注",
  };
  const result = changeMode(original, "jumpserverMenu");
  assert.equal(result.host.jumpserverMenu, true);
  assert.equal(result.host.jumpserver, undefined);
  assert.equal(result.host.startupCommand, undefined);
  assert.equal(result.host.port, 2222);
  assert.equal(result.host.username, original.username);
  assert.equal(result.host.credentialId, original.credentialId);
  assert.equal(result.host.proxyJump, original.proxyJump);
  assert.equal(result.host.note, original.note);
  assert.equal(result.cleared, 0);
  assert.equal(original.startupCommand, "cd /data");
  assert.equal(original.jumpserverMenu, undefined);
});

test("菜单与资产直连切换保持独立字段，不改写已有网关端口", () => {
  const menu = { ...newHost(), port: 2202, jumpserverMenu: true };
  const direct = changeMode(menu, "jumpserver", true).host;
  assert.equal(direct.jumpserverMenu, undefined);
  assert.equal(direct.jumpserver!.asset, "");
  assert.equal(direct.jumpserver!.username, "");
  assert.equal(direct.port, 2202);
  const ordinary = changeMode(menu, "ssh", true).host;
  assert.equal(ordinary.jumpserverMenu, undefined);
  assert.equal(ordinary.jumpserver, undefined);
  assert.equal(ordinary.port, 2202);
});

test("旧 SSH 模式与显式 false 兼容，菜单或直连目标变更不能继承原主机发现状态", () => {
  const host = newHost();
  assert.equal(sameHostConnection(host, { ...host, jumpserverMenu: false }), true);
  assert.equal(sameHostConnection(host, { ...host, jumpserverMenu: true }), false);
  const direct = { ...host, jumpserver: { asset: "10.0.0.12", username: "root" } };
  assert.equal(sameHostConnection(direct, { ...direct, jumpserver: { ...direct.jumpserver, asset: "10.0.0.13" } }), false);
  assert.equal(sameHostConnection(direct, { ...host, jumpserverMenu: true }), false);
});
