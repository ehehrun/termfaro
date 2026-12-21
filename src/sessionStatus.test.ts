import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { sessionStatusText } from "./sessionStatus.ts";
import { translate, type MessageKey, type TranslationValues } from "./i18n.ts";
import type { Session } from "./sessionTypes";
import { newHost, newSerialConnection } from "./types.ts";
import { collectSessionKeys, initialSessionLayout, sessionLayoutReducer } from "./sessionLayout.ts";
import { resolveAppTheme } from "./appTheme.ts";
import { sessionTheme } from "./sessionTheme.ts";

const t = (key: MessageKey, values?: TranslationValues) => translate("zh-CN", key, values);
const host = newHost();
const requests: Session["request"][] = [
  { kind: "local" },
  { kind: "ssh", host },
  { kind: "serial", profile: newSerialConnection() },
  { kind: "telnet", host },
  { kind: "vnc", host },
  { kind: "sftp", host },
  { kind: "scp", host, localPath: "/local", remotePath: "/remote", direction: "upload", recursive: false },
  { kind: "tunnel", host, tunnel: { id: "forward", name: "Forward", hostId: host.id, kind: "local", listenPort: 8000, destinationHost: "localhost", destinationPort: 80 } },
];

test("状态说明区分待启动、连接中、PTY进程运行和已连接，不把SSH进程等同认证成功", () => {
  for (const request of requests) {
    assert.equal(sessionStatusText({ status: "idle", request }, t), request.kind === "local" ? "待启动" : "未连接");
    assert.equal(sessionStatusText({ status: "starting", request }, t), request.kind === "local" ? "正在启动…" : "正在连接…");
    const running = request.kind === "serial" ? "串口已连接"
      : request.kind === "telnet" || request.kind === "vnc" ? "已连接" : "进程运行中";
    assert.equal(sessionStatusText({ status: "running", request }, t), running);
    assert.equal(sessionStatusText({ status: "error", request }, t), "会话出错");
  }
});

test("退出说明保留真实退出码，包括0；没有退出码时仅显示断开，不伪造255", () => {
  for (const request of requests) {
    assert.equal(sessionStatusText({ status: "exited", request }, t), request.kind === "serial" ? "串口已关闭" : "已断开");
    for (const exitCode of [0, 7, 255])
      assert.equal(sessionStatusText({ status: "exited", request, exitCode }, t), request.kind === "serial" ? "串口已关闭" : `会话已结束 · 退出码 ${exitCode}`);
  }
  assert.equal(sessionStatusText({ status: "exited", request: requests[1], exitCode: 255 },
    (key, values) => translate("en", key, values)), "Session ended · Exit code 255");
});

const app = ts.createSourceFile("App.tsx", readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
let exit = "", groupRenderer = "";
function visit(node: ts.Node) {
  if (ts.isJsxAttribute(node) && node.name.getText(app) === "onExit" &&
    ts.isJsxSelfClosingElement(node.parent.parent) && node.parent.parent.tagName.getText(app) === "TerminalWorkspace") {
    assert.ok(node.initializer && ts.isJsxExpression(node.initializer) && node.initializer.expression);
    exit = node.initializer.expression.getText(app);
  }
  if (ts.isCallExpression(node) && node.expression.getText(app) === "sessionLayout.groups.map")
    groupRenderer = node.arguments[0].getText(app);
  ts.forEachChild(node, visit);
}
visit(app);
assert.ok(exit && groupRenderer);
const compiled = ts.transpileModule(`exports.exit = ${exit};\nexports.render = ${groupRenderer};`, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX, target: ts.ScriptTarget.ES2022 },
}).outputText;
type Element = { type: unknown; props: Record<string, any> };
function nodes(tree: Element, predicate: (node: Element) => boolean) {
  const result: Element[] = [];
  const walk = (node: any) => {
    if (Array.isArray(node)) node.forEach(walk);
    else if (node && typeof node === "object" && "props" in node) {
      if (predicate(node)) result.push(node);
      walk(node.props.children);
    }
  };
  walk(tree);
  return result;
}

test("真实退出回调使聚焦主机的tab点与tooltip一起显示exited及255，分屏另一主机保持运行", () => {
  const original: Session = { key: "exiting-host", title: "SSH Host", request: { kind: "ssh", host },
    status: "running", directoryRevision: 1, history: [], historySupported: false };
  const other = { ...original, key: "other-host", title: "Other Host" };
  let layout = sessionLayoutReducer(initialSessionLayout, { type: "addSession", sessionKey: original.key, groupId: "group" });
  layout = sessionLayoutReducer(layout, { type: "splitSession", targetKey: original.key, newKey: other.key, edge: "right", splitId: "split" });
  layout = sessionLayoutReducer(layout, { type: "focusSession", sessionKey: original.key });
  const context: Record<string, any> = {
    exports: {}, sessions: [original, other], sessionLayout: layout,
    collectSessionKeys, resolveAppTheme, sessionTheme, sessionStatusText, t,
    terminalTheme: "system", systemDark: true, tabDrop: null, renameSession: null, page: "sessions",
    Terminal: "Terminal", Monitor: "Monitor", Cable: "Cable", X: "X", SessionTitleEditor: "SessionTitleEditor",
    setSessions(update: (sessions: Session[]) => Session[]) { context.sessions = update(context.sessions); },
    require(name: string) {
      assert.equal(name, "react/jsx-runtime");
      const jsx = (type: unknown, props: Record<string, any>) => ({ type, props });
      return { jsx, jsxs: jsx };
    },
  };
  runInNewContext(compiled, context);
  context.exports.exit(original.key, 255);
  const render = () => context.exports.render(context.sessionLayout.groups[0]) as Element;
  const dot = (tree: Element) => nodes(tree, ({ props }) => typeof props.className === "string" && props.className.startsWith("session-indicator "))[0];
  const tree = render();
  assert.equal(context.sessions[0].status, "exited");
  assert.equal(context.sessions[0].exitCode, 255);
  assert.equal(context.sessions[1], other);
  assert.equal(dot(tree).props.className, "session-indicator exited");
  assert.equal(dot(tree).props.title, "会话已结束 · 退出码 255");
  assert.equal(nodes(tree, ({ props }) => props.role === "tab")[0].props.title, "SSH Host · 会话已结束 · 退出码 255");
  context.renameSession = { key: original.key, title: original.title };
  assert.equal(dot(render()).props.title, "会话已结束 · 退出码 255");
  context.renameSession = null;
  context.sessionLayout = sessionLayoutReducer(layout, { type: "focusSession", sessionKey: other.key });
  assert.equal(dot(render()).props.className, "session-indicator running");
  assert.equal(dot(render()).props.title, "进程运行中");
});
