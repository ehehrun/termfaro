import assert from "node:assert/strict";
import test from "node:test";
import { hostGroupNames, putHostGroup, removeHostGroup } from "./hostGroups.ts";
import {
  emptyWorkspace,
  newHost,
  newLocalTerminal,
  newSerialConnection,
} from "./types.ts";

test("独立空分组与旧主机分组共存，名称原样保存", () => {
  const host = { ...newHost(), group: "旧分组" };
  const original = { ...emptyWorkspace, hosts: [host] };
  const updated = putHostGroup(
    original,
    { name: "  空分组  ", icon: "bookmark", color: "#Aa00FF" },
    null,
  );
  assert.deepEqual(hostGroupNames(updated), ["  空分组  ", "旧分组"]);
  assert.equal(updated.groups![0].color, "#Aa00FF");
  assert.equal(updated.hosts, original.hosts);
  assert.equal("groups" in original, false);
  assert.equal("serialConnections" in updated, false);
});

test("重命名旧分组只修改关联名称，保留远程和本地连接的其他配置", () => {
  const host = {
    ...newHost(),
    group: "旧分组",
    username: "user#domain",
    identityFile: "/keys/a key",
    theme: "nord" as const,
  };
  const local = {
    ...newLocalTerminal(),
    group: "旧分组",
    workingDirectory: "/a path",
    startupCommand: "printf '原命令'\n",
    theme: "dracula" as const,
  };
  const untouched = { ...newHost(), group: "其他" };
  const serial = {
    ...newSerialConnection(),
    group: "旧分组",
    port: "COM12",
    baudRate: 230400,
    charset: "shiftJis" as const,
    theme: "vscode-red" as const,
  };
  const original = {
    ...emptyWorkspace,
    hosts: [host, untouched],
    localTerminals: [local],
    serialConnections: [serial],
  };
  const updated = putHostGroup(
    original,
    { name: "新分组", icon: "folder" },
    "旧分组",
  );
  assert.deepEqual(updated.hosts[0], { ...host, group: "新分组" });
  assert.equal(updated.hosts[1], untouched);
  assert.deepEqual(updated.localTerminals![0], { ...local, group: "新分组" });
  assert.deepEqual(updated.serialConnections![0], {
    ...serial,
    group: "新分组",
  });
  assert.equal(updated.snippets, original.snippets);
  assert.equal(updated.tunnels, original.tunnels);
  assert.equal(original.hosts[0].group, "旧分组");
});

test("删除分组保留所有连接，只解除对应分组关系", () => {
  const host = { ...newHost(), group: "部署" };
  const local = { ...newLocalTerminal(), group: "部署" };
  const serial = {
    ...newSerialConnection(),
    group: "部署",
    port: "/dev/cu.test",
  };
  const original = {
    ...emptyWorkspace,
    hosts: [host],
    localTerminals: [local],
    serialConnections: [serial],
    groups: [
      { name: "部署", icon: "server" as const },
      { name: "空", icon: "folder" as const },
    ],
  };
  const updated = removeHostGroup(original, "部署");
  assert.deepEqual(hostGroupNames(updated), ["空"]);
  assert.deepEqual(updated.hosts, [{ ...host, group: "" }]);
  assert.deepEqual(updated.localTerminals, [{ ...local, group: "" }]);
  assert.deepEqual(updated.serialConnections, [{ ...serial, group: "" }]);
  assert.equal(original.groups.length, 2);
});

test("串口的旧分组名称可独立显示，未存串口的旧工作区不增加空字段", () => {
  const serial = { ...newSerialConnection(), group: "串口调试" };
  assert.deepEqual(
    hostGroupNames({ ...emptyWorkspace, serialConnections: [serial] }),
    ["串口调试"],
  );
  assert.equal(
    "serialConnections" in removeHostGroup(emptyWorkspace, "不存在"),
    false,
  );
  const original = newSerialConnection();
  assert.equal(original.baudRate, 9600);
  assert.equal(original.charset, "utf8");
  assert.equal(original.dataBits, 8);
  assert.equal(original.stopBits, 1);
  assert.equal(original.parity, "none");
  assert.equal(original.flowControl, "none");
  assert.equal(original.lineEnding, "cr");
  assert.equal(original.localEcho, false);
  assert.equal("hostname" in original, false);
  assert.equal("credentialId" in original, false);
});
