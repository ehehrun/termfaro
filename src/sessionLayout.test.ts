import assert from "node:assert/strict";
import test from "node:test";
import {
  collectSessionKeys,
  findSessionGroup,
  getActiveSessionKey,
  initialSessionLayout,
  layoutRects,
  sessionLayoutReducer,
  type DropEdge,
  type SessionLayoutState,
} from "./sessionLayout.ts";

function nested(): SessionLayoutState {
  let state = sessionLayoutReducer(initialSessionLayout, {
    type: "addSession",
    sessionKey: "a",
    groupId: "ga",
  });
  state = sessionLayoutReducer(state, {
    type: "splitSession",
    targetKey: "a",
    newKey: "b",
    edge: "right",
    splitId: "ab",
  });
  return sessionLayoutReducer(state, {
    type: "splitSession",
    targetKey: "b",
    newKey: "c",
    edge: "bottom",
    splitId: "bc",
  });
}

test("新会话独立成组；切换标签恢复各组记住的焦点", () => {
  let state = nested();
  state = sessionLayoutReducer(state, {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  const groups = state.groups;
  state = sessionLayoutReducer(state, {
    type: "focusSession",
    sessionKey: "a",
  });
  assert.equal(state.activeGroupId, "ga");
  assert.equal(getActiveSessionKey(state), "a");
  state = sessionLayoutReducer(state, { type: "focusGroup", groupId: "gd" });
  assert.equal(getActiveSessionKey(state), "d");
  state = sessionLayoutReducer(state, { type: "focusGroup", groupId: "ga" });
  assert.equal(getActiveSessionKey(state), "a");
  assert.strictEqual(state.groups[1], groups[1]);
  assert.strictEqual(
    sessionLayoutReducer(state, { type: "focusSession", sessionKey: "a" }),
    state,
  );
  assert.strictEqual(
    sessionLayoutReducer(state, { type: "focusGroup", groupId: "ga" }),
    state,
  );
});

test("四个边缘产生正确空间方向，新面板获得焦点且不会增加标签组", () => {
  for (const [edge, direction, order] of [
    ["left", "row", ["b", "a"]],
    ["right", "row", ["a", "b"]],
    ["top", "column", ["b", "a"]],
    ["bottom", "column", ["a", "b"]],
  ] as const) {
    const first = sessionLayoutReducer(initialSessionLayout, {
      type: "addSession",
      sessionKey: "a",
      groupId: "ga",
    });
    const split = sessionLayoutReducer(first, {
      type: "splitSession",
      targetKey: "a",
      newKey: "b",
      edge: edge as DropEdge,
      splitId: "ab",
    });
    assert.equal(split.groups.length, 1);
    assert.equal(split.groups[0].root.type, "split");
    if (split.groups[0].root.type !== "split")
      throw new Error("Expected split");
    assert.equal(split.groups[0].root.direction, direction);
    assert.equal(split.groups[0].root.ratio, 0.5);
    assert.deepEqual(collectSessionKeys(split.groups[0].root), order);
    assert.equal(getActiveSessionKey(split), "b");
    assert.deepEqual(collectSessionKeys(first.groups[0].root), ["a"]);
  }
});

test("标签可以跨首尾和相邻位置排序，来源与目标只按原组 ID 识别", () => {
  let state = initialSessionLayout;
  for (const key of ["a", "b", "c"])
    state = sessionLayoutReducer(state, {
      type: "addSession",
      sessionKey: key,
      groupId: `g${key}`,
    });
  for (const [groupId, targetGroupId, position, expected] of [
    ["ga", "gc", "after", ["gb", "gc", "ga"]],
    ["gc", "ga", "before", ["gc", "ga", "gb"]],
    ["ga", "gc", "before", ["gb", "ga", "gc"]],
    ["gc", "ga", "after", ["ga", "gc", "gb"]],
  ] as const) {
    const moved = sessionLayoutReducer(state, {
      type: "reorderGroup",
      groupId,
      targetGroupId,
      position,
    });
    assert.deepEqual(
      moved.groups.map((group) => group.id),
      expected,
    );
    assert.deepEqual(
      state.groups.map((group) => group.id),
      ["ga", "gb", "gc"],
    );
    assert.equal(moved.activeGroupId, "gc");
    assert.equal(getActiveSessionKey(moved), "c");
    for (const group of moved.groups)
      assert.strictEqual(
        group,
        state.groups.find((item) => item.id === group.id),
      );
  }
});

test("排序整组保留嵌套树、分屏比例和各组焦点，不聚焦被移动标签", () => {
  const split = sessionLayoutReducer(nested(), {
    type: "setRatio",
    splitId: "ab",
    ratio: 0.3,
  });
  const state = sessionLayoutReducer(split, {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  const moved = sessionLayoutReducer(state, {
    type: "reorderGroup",
    groupId: "ga",
    targetGroupId: "gd",
    position: "after",
  });
  assert.strictEqual(moved.groups[1], split.groups[0]);
  assert.strictEqual(moved.groups[1].root, split.groups[0].root);
  assert.deepEqual(collectSessionKeys(moved.groups[1].root), ["a", "b", "c"]);
  assert.deepEqual(
    layoutRects(moved.groups[1].root, 1000, 600),
    layoutRects(split.groups[0].root, 1000, 600),
  );
  assert.equal(moved.groups[1].focusedKey, "c");
  assert.equal(moved.activeGroupId, "gd");
  assert.equal(getActiveSessionKey(moved), "d");
});

test("拖回原位置或相邻空隙不产生新状态，失效组不会被静默当作排序成功", () => {
  const state = sessionLayoutReducer(nested(), {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  for (const [groupId, targetGroupId, position] of [
    ["ga", "ga", "before"],
    ["ga", "ga", "after"],
    ["ga", "gd", "before"],
    ["gd", "ga", "after"],
  ] as const)
    assert.strictEqual(
      sessionLayoutReducer(state, {
        type: "reorderGroup",
        groupId,
        targetGroupId,
        position,
      }),
      state,
    );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "reorderGroup",
        groupId: "removed",
        targetGroupId: "ga",
        position: "before",
      }),
    /来源会话组不存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "reorderGroup",
        groupId: "ga",
        targetGroupId: "removed",
        position: "after",
      }),
    /目标会话组不存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(initialSessionLayout, {
        type: "reorderGroup",
        groupId: "missing",
        targetGroupId: "missing",
        position: "before",
      }),
    /来源会话组不存在/,
  );
});

test("拖动整组保留完整嵌套树和全部会话，目标标签 ID 不变", () => {
  const source = nested();
  const sourceRoot = source.groups[0].root;
  const withTarget = sessionLayoutReducer(source, {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  const docked = sessionLayoutReducer(withTarget, {
    type: "dockGroup",
    sourceGroupId: "ga",
    targetKey: "d",
    edge: "top",
    splitId: "all",
  });
  assert.equal(docked.groups.length, 1);
  assert.equal(docked.activeGroupId, "gd");
  const root = docked.groups[0].root;
  if (root.type !== "split") throw new Error("Expected split");
  assert.equal(root.direction, "column");
  assert.strictEqual(root.first, sourceRoot);
  assert.deepEqual(collectSessionKeys(root), ["a", "b", "c", "d"]);
  assert.equal(getActiveSessionKey(docked), "c");
  assert.equal(withTarget.groups.length, 2);
});

test("同组内挪动一个面板，折叠旧分支并保持会话唯一", () => {
  const before = nested();
  const moved = sessionLayoutReducer(before, {
    type: "dockSession",
    sourceKey: "a",
    targetKey: "c",
    edge: "bottom",
    splitId: "ca",
  });
  const keys = collectSessionKeys(moved.groups[0].root);
  assert.deepEqual(keys, ["b", "c", "a"]);
  assert.equal(new Set(keys).size, 3);
  assert.equal(moved.groups[0].root.type, "split");
  if (moved.groups[0].root.type !== "split") throw new Error("Expected split");
  assert.equal(moved.groups[0].root.id, "bc");
  assert.equal(getActiveSessionKey(moved), "a");
  assert.deepEqual(collectSessionKeys(before.groups[0].root), ["a", "b", "c"]);
});

test("跨组移动最后一个面板移除来源标签，不丢失或复制进程 key", () => {
  const before = sessionLayoutReducer(nested(), {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  const moved = sessionLayoutReducer(before, {
    type: "dockSession",
    sourceKey: "d",
    targetKey: "b",
    edge: "left",
    splitId: "db",
  });
  assert.deepEqual(
    moved.groups.map((group) => group.id),
    ["ga"],
  );
  const keys = collectSessionKeys(moved.groups[0].root);
  assert.deepEqual(keys, ["a", "d", "b", "c"]);
  assert.equal(new Set(keys).size, 4);
  assert.equal(findSessionGroup(moved, "d")?.id, "ga");
  assert.equal(getActiveSessionKey(moved), "d");
});

test("拆出面板在原组后创建新标签，单面板拆出只聚焦", () => {
  const detached = sessionLayoutReducer(nested(), {
    type: "detachSession",
    sessionKey: "c",
    groupId: "gc",
  });
  assert.deepEqual(
    detached.groups.map((group) => group.id),
    ["ga", "gc"],
  );
  assert.deepEqual(collectSessionKeys(detached.groups[0].root), ["a", "b"]);
  assert.deepEqual(collectSessionKeys(detached.groups[1].root), ["c"]);
  assert.equal(detached.groups[0].focusedKey, "b");
  assert.equal(getActiveSessionKey(detached), "c");
  assert.strictEqual(
    sessionLayoutReducer(detached, {
      type: "detachSession",
      sessionKey: "c",
      groupId: "unused",
    }),
    detached,
  );
});

test("批量关闭嵌套叶子会折叠空分支，关闭焦点面板选择相邻存活面板", () => {
  const focused = sessionLayoutReducer(nested(), {
    type: "focusSession",
    sessionKey: "b",
  });
  const remaining = sessionLayoutReducer(focused, {
    type: "closeSessions",
    keys: ["a", "b"],
  });
  assert.deepEqual(remaining.groups, [
    { id: "ga", root: { type: "leaf", sessionKey: "c" }, focusedKey: "c" },
  ]);
  const leftOnly = sessionLayoutReducer(nested(), {
    type: "closeSessions",
    keys: ["b", "c"],
  });
  assert.equal(getActiveSessionKey(leftOnly), "a");
  assert.deepEqual(leftOnly.groups[0].root, { type: "leaf", sessionKey: "a" });
});

test("关闭非当前标签保持焦点；当前标签消失时先选右邻再选左邻", () => {
  let state = initialSessionLayout;
  for (const key of ["a", "b", "c"])
    state = sessionLayoutReducer(state, {
      type: "addSession",
      sessionKey: key,
      groupId: `g${key}`,
    });
  state = sessionLayoutReducer(state, { type: "focusGroup", groupId: "gb" });
  const inactiveClosed = sessionLayoutReducer(state, {
    type: "closeSessions",
    keys: ["a"],
  });
  assert.equal(inactiveClosed.activeGroupId, "gb");
  assert.equal(getActiveSessionKey(inactiveClosed), "b");
  const middleClosed = sessionLayoutReducer(state, {
    type: "closeSessions",
    keys: ["b"],
  });
  assert.equal(middleClosed.activeGroupId, "gc");
  const lastClosed = sessionLayoutReducer(middleClosed, {
    type: "closeSessions",
    keys: ["c"],
  });
  assert.equal(lastClosed.activeGroupId, "ga");
  const empty = sessionLayoutReducer(lastClosed, {
    type: "closeSessions",
    keys: ["a"],
  });
  assert.deepEqual(empty, initialSessionLayout);
  assert.equal(getActiveSessionKey(empty), null);
});

test("分隔比例受限且不改变焦点，重复设置不创建新状态", () => {
  let state = sessionLayoutReducer(nested(), {
    type: "addSession",
    sessionKey: "d",
    groupId: "gd",
  });
  const unchanged = sessionLayoutReducer(state, {
    type: "setRatio",
    splitId: "ab",
    ratio: 0.5,
  });
  assert.strictEqual(unchanged, state);
  state = sessionLayoutReducer(state, {
    type: "setRatio",
    splitId: "ab",
    ratio: 2,
  });
  if (state.groups[0].root.type !== "split") throw new Error("Expected split");
  assert.equal(state.groups[0].root.ratio, 0.85);
  assert.equal(getActiveSessionKey(state), "d");
  state = sessionLayoutReducer(state, {
    type: "setRatio",
    splitId: "ab",
    ratio: -1,
  });
  if (state.groups[0].root.type !== "split") throw new Error("Expected split");
  assert.equal(state.groups[0].root.ratio, 0.15);
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "setRatio",
        splitId: "ab",
        ratio: NaN,
      }),
    /有限/,
  );
});

test("布局尺寸包含真实间隔，嵌套矩形与分隔条均在容器边界内", () => {
  const root = nested().groups[0].root;
  const layout = layoutRects(root, 1000, 600);
  assert.deepEqual(layout.panes, [
    { sessionKey: "a", x: 0, y: 0, width: 497, height: 600 },
    { sessionKey: "b", x: 503, y: 0, width: 497, height: 297 },
    { sessionKey: "c", x: 503, y: 303, width: 497, height: 297 },
  ]);
  assert.deepEqual(layout.dividers[0], {
    id: "ab",
    direction: "row",
    ratio: 0.5,
    x: 497,
    y: 0,
    width: 6,
    height: 600,
    splitX: 0,
    splitY: 0,
    splitWidth: 1000,
    splitHeight: 600,
    usableSize: 994,
  });
  assert.equal(layout.dividers[1].usableSize, 594);
  for (const [width, height] of [
    [0, 0],
    [4, 3],
    [801, 507],
  ]) {
    const { panes, dividers } = layoutRects(root, width, height);
    for (const rectangle of [...panes, ...dividers]) {
      assert.ok(rectangle.width >= 0 && rectangle.height >= 0);
      assert.ok(rectangle.x >= 0 && rectangle.y >= 0);
      assert.ok(rectangle.x + rectangle.width <= width + 1e-9);
      assert.ok(rectangle.y + rectangle.height <= height + 1e-9);
    }
  }
  assert.throws(() => layoutRects(root, -1, 10), /非负/);
});

test("拒绝重复 ID、缺失目标与自拖动，不悄悄复制或丢弃会话", () => {
  const state = nested();
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addSession",
        sessionKey: "a",
        groupId: "new",
      }),
    /已存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "addSession",
        sessionKey: "new",
        groupId: "ga",
      }),
    /已存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "splitSession",
        targetKey: "missing",
        newKey: "d",
        edge: "right",
        splitId: "new",
      }),
    /不存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "splitSession",
        targetKey: "a",
        newKey: "d",
        edge: "right",
        splitId: "ab",
      }),
    /已存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "dockSession",
        sourceKey: "a",
        targetKey: "a",
        edge: "left",
        splitId: "new",
      }),
    /自身/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "dockGroup",
        sourceGroupId: "ga",
        targetKey: "b",
        edge: "top",
        splitId: "new",
      }),
    /自身/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "dockSession",
        sourceKey: "a",
        targetKey: "missing",
        edge: "left",
        splitId: "new",
      }),
    /不存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, { type: "closeSessions", keys: ["a", "a"] }),
    /重复/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, { type: "closeSessions", keys: ["missing"] }),
    /不存在/,
  );
  assert.throws(
    () =>
      sessionLayoutReducer(state, {
        type: "setRatio",
        splitId: "missing",
        ratio: 0.5,
      }),
    /不存在/,
  );
  assert.deepEqual(state, nested());
});
