import assert from "node:assert/strict";
import test from "node:test";
import type { ConnectionLog } from "./types.ts";
import {
  connectionLogAddress,
  connectionLogDurationMs,
  formatConnectionDuration,
  matchesConnectionLog,
  sortedConnectionLogs,
} from "./connectionLogs.ts";

const record: ConnectionLog = {
  id: "connection-1",
  hostId: "legacy #原ID",
  name: "生产网关",
  hostname: "Gateway.EXAMPLE.test",
  port: 2202,
  username: "org#deploy-用户",
  credentialName: "部署凭据 #Original",
  startedAt: 3000,
  connectedAt: 5000,
  endedAt: null,
  activeDurationMs: 12000,
  status: "connected",
  info: "Welcome to the server\n原始信息",
  exitCode: null,
};

test("连接历史按原开始时间最近优先，相同时间稳定且不改写记录", () => {
  const earlier = { ...record, id: "earlier", startedAt: 1000 };
  const tie = { ...record, id: "tie", credentialName: "已改名的凭据快照" };
  const source = Object.freeze([earlier, record, tie]);
  const before = JSON.stringify(source);
  const result = sortedConnectionLogs(source);
  assert.strictEqual(result[0], record);
  assert.strictEqual(result[1], tie);
  assert.strictEqual(result[2], earlier);
  assert.notStrictEqual(result, source);
  assert.equal(JSON.stringify(source), before);
});

test("搜索原Host和当时凭据名称，未绑定不会伪造认证来源或扫描登录输出", () => {
  for (const query of [
    "生产",
    "gateway.example",
    "ORG#DEPLOY",
    "#original",
    ":2202",
    "org#deploy-用户@gateway.example.test:2202",
  ])
    assert.equal(matchesConnectionLog(record, query), true);
  assert.equal(matchesConnectionLog(record, "Welcome"), false);
  assert.equal(
    matchesConnectionLog({ ...record, credentialName: null }, "Original"),
    false,
  );
  assert.equal(record.credentialName, "部署凭据 #Original");
  assert.equal(record.username, "org#deploy-用户");
});

test("仅已登录且仍活跃的记录增长时长，中断和未知结束绝不推算到现在", () => {
  assert.equal(connectionLogDurationMs(record, 3000), 15000);
  assert.equal(
    connectionLogDurationMs({ ...record, connectedAt: 1 }, 3000),
    15000,
  );
  for (const status of [
    "connecting",
    "closed",
    "failed",
    "interrupted",
  ] as const)
    assert.equal(connectionLogDurationMs({ ...record, status }, 999999), 12000);
  assert.equal(
    connectionLogDurationMs({ ...record, connectedAt: null }, 999999),
    12000,
  );
  assert.equal(
    connectionLogDurationMs({ ...record, endedAt: 6000 }, 999999),
    12000,
  );
  assert.equal(formatConnectionDuration(0), "00:00:00");
  assert.equal(formatConnectionDuration(3599999), "00:59:59");
  assert.equal(formatConnectionDuration(359999000), "99:59:59");
});

test("IPv6和特殊用户名显示无歧义，原快照地址保持不变", () => {
  const ipv6 = { ...record, hostname: "2001:db8::12" };
  assert.equal(
    connectionLogAddress(ipv6),
    "org#deploy-用户@[2001:db8::12]:2202",
  );
  assert.equal(ipv6.hostname, "2001:db8::12");
  assert.equal(
    matchesConnectionLog(ipv6, "ORG#deploy-用户@[2001:DB8::12]:2202"),
    true,
  );
  assert.equal(
    connectionLogAddress({ ...ipv6, hostname: "[2001:db8::12]" }),
    "org#deploy-用户@[2001:db8::12]:2202",
  );
});
