import assert from "node:assert/strict";
import test from "node:test";
import { sortedConnections } from "./connectionSort.ts";
import {
  newHost,
  newLocalTerminal,
  newSerialConnection,
  type LocalTerminal,
} from "./types.ts";

const host = {
  ...newHost(),
  id: "ssh",
  name: "Alpha",
  favorite: true,
  createdAt: 100,
  lastUsedAt: 500,
};
const local = {
  ...newLocalTerminal(),
  id: "local",
  name: "Zulu",
  createdAt: 300,
  lastUsedAt: 200,
};
const serial = {
  ...newSerialConnection(),
  id: "serial",
  name: "Beta",
  createdAt: 200,
  lastUsedAt: 400,
};

test("连接默认最近使用的在前，未使用的排在最后，保留原记录和输入顺序", () => {
  const unused = { ...newHost(), id: "unused", createdAt: 600 };
  const connections = Object.freeze([unused, local, host, serial]);
  const before = JSON.stringify(connections);
  const sorted = sortedConnections(connections);
  assert.deepEqual(
    sorted.map((connection) => connection.id),
    ["ssh", "serial", "local", "unused"],
  );
  assert.strictEqual(sorted[0], host);
  assert.strictEqual(sorted[1], serial);
  assert.strictEqual(sorted[2], local);
  assert.strictEqual(sorted[3], unused);
  assert.notStrictEqual(sorted, connections);
  assert.equal(JSON.stringify(connections), before);
});

test("创建与最后使用时间分别支持升序和降序，使用统一真实时间轴", () => {
  const connections = [host, local, serial];
  assert.deepEqual(
    sortedConnections(connections, "createdAt", "desc").map(
      (connection) => connection.id,
    ),
    ["local", "serial", "ssh"],
  );
  assert.deepEqual(
    sortedConnections(connections, "createdAt", "asc").map(
      (connection) => connection.id,
    ),
    ["ssh", "serial", "local"],
  );
  assert.deepEqual(
    sortedConnections(connections, "lastUsedAt", "desc").map(
      (connection) => connection.id,
    ),
    ["ssh", "serial", "local"],
  );
  assert.deepEqual(
    sortedConnections(connections, "lastUsedAt", "asc").map(
      (connection) => connection.id,
    ),
    ["local", "serial", "ssh"],
  );
});

test("缺少真实时间的旧记录始终排在已知记录后，不补造时间或改写字段", () => {
  const legacy = newHost();
  delete legacy.createdAt;
  delete legacy.lastUsedAt;
  const neverUsed: LocalTerminal = { ...local };
  delete neverUsed.lastUsedAt;
  const connections = [legacy, neverUsed, host, serial];
  for (const direction of ["asc", "desc"] as const) {
    const created = sortedConnections(connections, "createdAt", direction);
    assert.strictEqual(created.at(-1), legacy);
    const used = sortedConnections(connections, "lastUsedAt", direction);
    assert.strictEqual(used.at(-2), legacy);
    assert.strictEqual(used.at(-1), neverUsed);
  }
  assert.equal("createdAt" in legacy, false);
  assert.equal("lastUsedAt" in legacy, false);
  assert.equal("lastUsedAt" in neverUsed, false);
});

test("相同时间与全部未知时间保持输入顺序，不按 UUID 或类型重排", () => {
  const connections = [
    { ...serial, createdAt: 100, lastUsedAt: undefined },
    { ...local, createdAt: 100, lastUsedAt: undefined },
    { ...host, createdAt: 100, lastUsedAt: undefined },
  ];
  for (const direction of ["asc", "desc"] as const) {
    assert.deepEqual(
      sortedConnections(connections, "createdAt", direction),
      connections,
    );
    assert.deepEqual(
      sortedConnections(connections, "lastUsedAt", direction),
      connections,
    );
  }
  assert.deepEqual(sortedConnections([]), []);
});
