import assert from "node:assert/strict";
import test from "node:test";
import {
  initialNavigation,
  isHomePage,
  navigationReducer,
} from "./navigation.ts";

test("启动只显示主机 Home，不预开工具或挂载文件传输", () => {
  assert.deepEqual(initialNavigation, {
    page: "hosts",
    homePage: "hosts",
    toolTabs: [],
    openedHomePages: ["hosts"],
  });
  assert.equal(isHomePage("transfer"), false);
});

test("打开文件传输标签后，切换终端和 Home 保留标签及已访问分区", () => {
  const keys = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "keys",
  });
  const transfer = navigationReducer(keys, {
    type: "navigate",
    page: "transfer",
  });
  assert.equal(transfer.page, "transfer");
  assert.equal(transfer.homePage, "keys");
  assert.strictEqual(transfer.openedHomePages, keys.openedHomePages);
  assert.deepEqual(transfer.toolTabs, ["transfer"]);
  const sessions = navigationReducer(transfer, {
    type: "navigate",
    page: "sessions",
  });
  const home = navigationReducer(sessions, { type: "navigate", page: "home" });
  assert.equal(home.page, "keys");
  assert.equal(home.homePage, "keys");
  assert.strictEqual(home.openedHomePages, keys.openedHomePages);
  assert.strictEqual(home.toolTabs, transfer.toolTabs);
});

test("Home 内切换片段和隧道，不创建全局工具标签", () => {
  const snippets = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "snippets",
  });
  const tunnels = navigationReducer(snippets, {
    type: "navigate",
    page: "tunnels",
  });
  assert.equal(tunnels.page, "tunnels");
  assert.equal(tunnels.homePage, "tunnels");
  assert.deepEqual(tunnels.openedHomePages, ["hosts", "snippets", "tunnels"]);
  assert.deepEqual(tunnels.toolTabs, []);
  assert.strictEqual(tunnels.toolTabs, initialNavigation.toolTabs);
  assert.deepEqual(initialNavigation.openedHomePages, ["hosts"]);
});

test("已知主机仅按需挂载，终端返回 Home 恢复记录页面而非新开标签", () => {
  assert.equal(isHomePage("knownHosts"), true);
  assert.deepEqual(initialNavigation.openedHomePages, ["hosts"]);
  const knownHosts = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "knownHosts",
  });
  assert.deepEqual(knownHosts.openedHomePages, ["hosts", "knownHosts"]);
  assert.strictEqual(knownHosts.toolTabs, initialNavigation.toolTabs);
  const sessions = navigationReducer(knownHosts, {
    type: "navigate",
    page: "sessions",
  });
  const home = navigationReducer(sessions, { type: "navigate", page: "home" });
  assert.equal(home.page, "knownHosts");
  assert.equal(home.homePage, "knownHosts");
  assert.strictEqual(home.openedHomePages, knownHosts.openedHomePages);
  const hosts = navigationReducer(home, { type: "navigate", page: "hosts" });
  const revisited = navigationReducer(hosts, {
    type: "navigate",
    page: "knownHosts",
  });
  assert.strictEqual(revisited.openedHomePages, knownHosts.openedHomePages);
  assert.strictEqual(revisited.toolTabs, initialNavigation.toolTabs);
  assert.strictEqual(
    navigationReducer(revisited, { type: "navigate", page: "knownHosts" }),
    revisited,
  );
});

test("Cmd K 显式进入主机；之后 Home 记住主机而不是旧分区", () => {
  const keys = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "keys",
  });
  const hosts = navigationReducer(keys, { type: "navigate", page: "hosts" });
  assert.equal(hosts.page, "hosts");
  assert.equal(hosts.homePage, "hosts");
  const vault = navigationReducer(hosts, { type: "navigate", page: "vault" });
  const home = navigationReducer(vault, { type: "navigate", page: "home" });
  assert.equal(home.page, "hosts");
  assert.deepEqual(home.openedHomePages, ["hosts", "keys"]);
  assert.deepEqual(home.toolTabs, ["vault"]);
});

test("日志按需挂载并保留 Home 返回位置，不创建工具标签或影响会话", () => {
  assert.equal(isHomePage("logs"), true);
  assert.equal(initialNavigation.openedHomePages.includes("logs"), false);
  const logs = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "logs",
  });
  assert.deepEqual(logs.openedHomePages, ["hosts", "logs"]);
  assert.strictEqual(logs.toolTabs, initialNavigation.toolTabs);
  const sessions = navigationReducer(logs, {
    type: "navigate",
    page: "sessions",
  });
  const returned = navigationReducer(sessions, {
    type: "navigate",
    page: "home",
  });
  assert.equal(returned.page, "logs");
  assert.strictEqual(returned.openedHomePages, logs.openedHomePages);
  assert.strictEqual(returned.toolTabs, logs.toolTabs);
  assert.strictEqual(
    navigationReducer(returned, { type: "navigate", page: "logs" }),
    returned,
  );
});

test("健康扫描按需挂载，切换终端后 Home 恢复扫描页面", () => {
  assert.equal(isHomePage("health"), true);
  assert.equal(initialNavigation.openedHomePages.includes("health"), false);
  const scan = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "health",
  });
  const sessions = navigationReducer(scan, {
    type: "navigate",
    page: "sessions",
  });
  const home = navigationReducer(sessions, { type: "navigate", page: "home" });
  assert.equal(home.page, "health");
  assert.strictEqual(home.openedHomePages, scan.openedHomePages);
  assert.deepEqual(home.openedHomePages, ["hosts", "health"]);
  assert.strictEqual(home.toolTabs, initialNavigation.toolTabs);
});

test("关闭非当前工具标签，保持片段页焦点及已访问表单", () => {
  const vault = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "vault",
  });
  const snippets = navigationReducer(vault, {
    type: "navigate",
    page: "snippets",
  });
  const closed = navigationReducer(snippets, {
    type: "closeTool",
    tab: "vault",
  });
  assert.equal(closed.page, "snippets");
  assert.equal(closed.homePage, "snippets");
  assert.deepEqual(closed.toolTabs, []);
  assert.strictEqual(closed.openedHomePages, snippets.openedHomePages);
  assert.strictEqual(
    navigationReducer(closed, { type: "closeTool", tab: "vault" }),
    closed,
  );
});

test("关闭当前工具及最后一个会话，都回到记住的 Home 分区", () => {
  const tunnels = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "tunnels",
  });
  const about = navigationReducer(tunnels, { type: "navigate", page: "about" });
  const closedAbout = navigationReducer(about, {
    type: "closeTool",
    tab: "about",
  });
  assert.equal(closedAbout.page, "tunnels");
  const transfer = navigationReducer(closedAbout, {
    type: "navigate",
    page: "transfer",
  });
  assert.equal(transfer.page, "transfer");
  const closedTransfer = navigationReducer(transfer, {
    type: "closeTool",
    tab: "transfer",
  });
  assert.equal(closedTransfer.page, "tunnels");
  assert.deepEqual(closedTransfer.toolTabs, []);
  assert.strictEqual(closedTransfer.openedHomePages, tunnels.openedHomePages);
  const session = navigationReducer(transfer, {
    type: "navigate",
    page: "sessions",
  });
  assert.equal(session.page, "sessions");
  assert.strictEqual(session.toolTabs, transfer.toolTabs);
  const lastSessionClosed = navigationReducer(session, {
    type: "navigate",
    page: "home",
  });
  assert.equal(lastSessionClosed.page, "tunnels");
  assert.strictEqual(
    lastSessionClosed.openedHomePages,
    transfer.openedHomePages,
  );
});

test("独立工具只打开一次，重复聚焦不重建状态或数组", () => {
  const transfer = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "transfer",
  });
  assert.deepEqual(transfer.toolTabs, ["transfer"]);
  assert.strictEqual(
    navigationReducer(transfer, { type: "navigate", page: "transfer" }),
    transfer,
  );
  const vault = navigationReducer(transfer, {
    type: "navigate",
    page: "vault",
  });
  const session = navigationReducer(vault, {
    type: "navigate",
    page: "sessions",
  });
  const focusedVault = navigationReducer(session, {
    type: "navigate",
    page: "vault",
  });
  assert.strictEqual(focusedVault.toolTabs, vault.toolTabs);
  assert.deepEqual(focusedVault.toolTabs, ["transfer", "vault"]);
  assert.strictEqual(focusedVault.openedHomePages, transfer.openedHomePages);
});

test("关闭后台文件传输标签保留当前 Home 分区，重开时只创建一个标签", () => {
  const first = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "transfer",
  });
  const hosts = navigationReducer(first, { type: "navigate", page: "hosts" });
  assert.strictEqual(hosts.toolTabs, first.toolTabs);
  const closed = navigationReducer(hosts, {
    type: "closeTool",
    tab: "transfer",
  });
  assert.equal(closed.page, "hosts");
  assert.deepEqual(closed.toolTabs, []);
  const transfer = navigationReducer(closed, {
    type: "navigate",
    page: "transfer",
  });
  assert.equal(transfer.page, "transfer");
  assert.strictEqual(transfer.openedHomePages, first.openedHomePages);
  assert.deepEqual(transfer.toolTabs, ["transfer"]);
});

test("仅首次访问才挂载 Home 分区，重访保留同一缓存数组", () => {
  const keys = navigationReducer(initialNavigation, {
    type: "navigate",
    page: "keys",
  });
  const snippets = navigationReducer(keys, {
    type: "navigate",
    page: "snippets",
  });
  const keysAgain = navigationReducer(snippets, {
    type: "navigate",
    page: "keys",
  });
  assert.strictEqual(keysAgain.openedHomePages, snippets.openedHomePages);
  assert.deepEqual(keysAgain.openedHomePages, ["hosts", "keys", "snippets"]);
  assert.strictEqual(
    navigationReducer(keysAgain, { type: "navigate", page: "home" }),
    keysAgain,
  );
  assert.deepEqual(initialNavigation, {
    page: "hosts",
    homePage: "hosts",
    toolTabs: [],
    openedHomePages: ["hosts"],
  });
});
