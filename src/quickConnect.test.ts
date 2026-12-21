import assert from "node:assert/strict";
import test from "node:test";
import { parseQuickConnect } from "./quickConnect.ts";
import { newHost } from "./types.ts";
import { translate } from "./i18n.ts";

test("保存的别名或地址返回原对象，保留身份、跳板与非默认端口", () => {
  const stored = newHost();
  Object.assign(stored, {
    name: "erp",
    hostname: "erp.internal",
    username: "deploy",
    port: 2222,
    identityFile: "/home/user/.ssh/erp",
    proxyJump: "operator@bastion.example.com",
    tags: ["production"],
    favorite: true,
  });
  assert.strictEqual(parseQuickConnect("erp", [stored]), stored);
  assert.strictEqual(parseQuickConnect("erp.internal", [stored]), stored);
  assert.strictEqual(parseQuickConnect("  erp  ", [stored]), stored);
});

test("重名和地址冲突必须明确选择，不能任意使用第一项", () => {
  const first = { ...newHost(), name: "erp", hostname: "one.example.com" };
  const second = { ...newHost(), name: "erp", hostname: "two.example.com" };
  assert.throws(() => parseQuickConnect("erp", [first, second]), /多个/);
  second.name = "one.example.com";
  assert.throws(
    () => parseQuickConnect("one.example.com", [first, second]),
    /多个/,
  );
});

test("解析显式用户和端口，但不修改或保存主机列表", () => {
  const stored = { ...newHost(), name: "erp", hostname: "erp.internal" };
  const hosts = [stored];
  const snapshot = JSON.stringify(hosts);
  const host = parseQuickConnect("deploy@erp.internal:2222", hosts);
  assert.equal(host.username, "deploy");
  assert.equal(host.hostname, "erp.internal");
  assert.equal(host.port, 2222);
  assert.equal(host.name, "deploy@erp.internal:2222");
  assert.equal(host.identityFile, "");
  assert.equal(host.proxyJump, "");
  assert.equal(host.group, "");
  assert.deepEqual(host.tags, []);
  assert.notEqual(host.id, stored.id);
  assert.equal(JSON.stringify(hosts), snapshot);
  assert.equal(parseQuickConnect("root@127.0.0.1", []).port, 22);
});

test("未保存的地址不猜测用户名，也不从相似主机拼接身份", () => {
  const stored = {
    ...newHost(),
    name: "erp",
    hostname: "erp.internal",
    username: "admin",
  };
  for (const input of ["unknown", "erp.internal:2222", "ssh://erp.internal"]) {
    assert.throws(() => parseQuickConnect(input, [stored]), /用户名/);
  }
});

test("SSH URI 和方括号 IPv6，包括显式接口作用域", () => {
  const uri = parseQuickConnect("ssh://deploy%2Dops@HOST.example:2200/", []);
  assert.equal(uri.username, "deploy-ops");
  assert.equal(uri.hostname, "HOST.example");
  assert.equal(uri.port, 2200);
  const ipv6 = parseQuickConnect("root@[2001:db8::1]:2222", []);
  assert.equal(ipv6.hostname, "2001:db8::1");
  assert.equal(ipv6.port, 2222);
  assert.equal(parseQuickConnect("ssh://root@[::1]", []).hostname, "::1");
  assert.equal(
    parseQuickConnect("root@[fe80::1%en0]", []).hostname,
    "fe80::1%en0",
  );
  assert.equal(
    parseQuickConnect("ssh://root@[fe80::1%25en0]:22", []).hostname,
    "fe80::1%en0",
  );
});

test("普通地址保留特殊用户名，最后一个 @ 分隔目标主机", () => {
  for (const username of [
    "dev#ops-01",
    String.raw`DOMAIN\alice`,
    "alice@example.com",
    "管理员",
    "name+service",
    "O'Connor",
    "-leading",
    "root@",
  ]) {
    const host = parseQuickConnect(`${username}@HOST.example:2200`, []);
    assert.equal(host.username, username);
    assert.equal(host.hostname, "HOST.example");
    assert.equal(host.port, 2200);
  }
});

test("SSH URI 解码用户名而不修剪，保留 @、#、域账号和空格", () => {
  for (const username of [
    "dev#ops-01",
    String.raw`DOMAIN\alice`,
    "alice@example.com",
    "Alice Smith",
    " Alice ",
    "管理员",
    "user/name",
    "user?name",
  ]) {
    const host = parseQuickConnect(
      `ssh://${encodeURIComponent(username)}@[::1]:2222/`,
      [],
    );
    assert.equal(host.username, username);
    assert.equal(host.hostname, "::1");
    assert.equal(host.port, 2222);
  }
  assert.throws(
    () => parseQuickConnect("ssh://alice@example.com@host", []),
    /%40/,
  );
  assert.throws(
    () => parseQuickConnect("ssh://dev#ops@host", []),
    /百分号编码/,
  );
  assert.throws(() => parseQuickConnect("Alice Smith@host", []), /编码/);
});

test("用户名按 UTF-8 字节限制并拒绝 URI 解码后的控制字符", () => {
  assert.equal(
    parseQuickConnect(`${"账".repeat(85)}@host`, []).username.length,
    85,
  );
  assert.equal(
    parseQuickConnect(`${"a".repeat(256)}@host`, []).username.length,
    256,
  );
  assert.throws(() => parseQuickConnect(`${"账".repeat(86)}@host`, []), /256/);
  assert.throws(() => parseQuickConnect(`${"a".repeat(257)}@host`, []), /256/);
  for (const value of ["%00", "%09", "%0A", "%0D", "%7F", "%C2%85"]) {
    assert.throws(
      () => parseQuickConnect(`ssh://user${value}@host`, []),
      /控制字符/,
    );
  }
  assert.throws(() => parseQuickConnect("user\u0085@host", []), /控制字符/);
  assert.throws(() => parseQuickConnect("ssh://user%ZZ@host", []), /编码无效/);
});

test("拒绝越界、空、非十进制和浮点端口，不能降级到默认端口", () => {
  for (const value of [
    "0",
    "65536",
    "",
    "-1",
    "+22",
    "22.0",
    "1e3",
    "0x16",
    "NaN",
  ]) {
    assert.throws(() => parseQuickConnect(`root@host:${value}`, []), /端口/);
    assert.throws(
      () => parseQuickConnect(`ssh://root@[::1]:${value}`, []),
      /端口/,
    );
  }
  assert.equal(parseQuickConnect("root@host:65535", []).port, 65535);
});

test("拒绝命令、参数、密码、URI 路径、查询、片段和控制字符", () => {
  for (const input of [
    "ssh root@host",
    "-oProxyCommand=evil",
    "root@host -p 22",
    "root@host;whoami",
    "root@$(whoami)",
    "root:secret@host",
    "ssh://root:secret@host",
    "ssh://root:@host",
    "ssh://root%3Asecret@host",
    "ssh://root@host/command",
    "ssh://root@host?token=secret",
    "ssh://root@host#fragment",
    "https://root@host",
    "root@host\n",
    "root@host\x1b[31m",
    "ssh://root@@host",
  ]) {
    assert.throws(() => parseQuickConnect(input, []), input);
  }
});

test("拒绝不完整或无效 IPv6，不把最后一段误认为端口", () => {
  for (const input of [
    "root@2001:db8::1",
    "root@[::1",
    "root@[::1]garbage",
    "root@[not-an-ip]",
    "root@[2001:::1]",
    "root@[fe80::1%]",
    "root@[fe80::1%en0%extra]",
    "ssh://root@[::1%5D%2Fcommand]",
  ]) {
    assert.throws(() => parseQuickConnect(input, []), /IPv6/, input);
  }
});

test("英文界面翻译解析失败，默认中文及合法连接数据保持原样", () => {
  const english = (message: Parameters<typeof translate>[1]) =>
    translate("en", message);
  assert.throws(() => parseQuickConnect("root@host:0", [], english), {
    message: "The port must be an integer from 1 to 65535.",
  });
  assert.throws(() => parseQuickConnect("root@host:0", []), {
    message: "端口必须是 1–65535 之间的整数。",
  });
  assert.throws(() => parseQuickConnect("ssh://user%ZZ@host", [], english), {
    message: "The username encoding in the SSH address is invalid.",
  });
  const host = parseQuickConnect(
    "DOMAIN\\dev#01@HOST.example:2222",
    [],
    english,
  );
  assert.equal(host.username, "DOMAIN\\dev#01");
  assert.equal(host.hostname, "HOST.example");
  assert.equal(host.port, 2222);
});
