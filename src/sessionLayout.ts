export type DropEdge = "left" | "right" | "top" | "bottom";
export type SplitDirection = "row" | "column";
export interface LeafNode {
  type: "leaf";
  sessionKey: string;
}
export interface SplitNode {
  type: "split";
  id: string;
  direction: SplitDirection;
  ratio: number;
  first: PaneNode;
  second: PaneNode;
}
export type PaneNode = LeafNode | SplitNode;
export interface SessionGroup {
  id: string;
  root: PaneNode;
  focusedKey: string;
}
export interface SessionLayoutState {
  groups: SessionGroup[];
  activeGroupId: string | null;
}
export const initialSessionLayout: SessionLayoutState = {
  groups: [],
  activeGroupId: null,
};

export type SessionLayoutAction =
  | { type: "addSession"; sessionKey: string; groupId: string; activate?: boolean }
  | { type: "addGroup"; group: SessionGroup }
  | { type: "focusGroup"; groupId: string }
  | {
      type: "reorderGroup";
      groupId: string;
      targetGroupId: string;
      position: "before" | "after";
    }
  | { type: "focusSession"; sessionKey: string }
  | {
      type: "splitSession";
      targetKey: string;
      newKey: string;
      edge: DropEdge;
      splitId: string;
    }
  | {
      type: "dockGroup";
      sourceGroupId: string;
      targetKey: string;
      edge: DropEdge;
      splitId: string;
    }
  | {
      type: "dockSession";
      sourceKey: string;
      targetKey: string;
      edge: DropEdge;
      splitId: string;
    }
  | { type: "detachSession"; sessionKey: string; groupId: string }
  | { type: "closeSessions"; keys: string[] }
  | { type: "setRatio"; splitId: string; ratio: number };

function findLeaf(node: PaneNode, key: string): LeafNode | undefined {
  if (node.type === "leaf") return node.sessionKey === key ? node : undefined;
  return findLeaf(node.first, key) || findLeaf(node.second, key);
}

function findSplit(node: PaneNode, id: string): SplitNode | undefined {
  if (node.type === "leaf") return undefined;
  if (node.id === id) return node;
  return findSplit(node.first, id) || findSplit(node.second, id);
}

export function collectSessionKeys(root: PaneNode): string[] {
  const keys: string[] = [];
  function visit(node: PaneNode) {
    if (node.type === "leaf") keys.push(node.sessionKey);
    else {
      visit(node.first);
      visit(node.second);
    }
  }
  visit(root);
  return keys;
}

export function findSessionGroup(
  state: SessionLayoutState,
  key: string,
): SessionGroup | undefined {
  return state.groups.find((group) => findLeaf(group.root, key) !== undefined);
}

export function getActiveSessionKey(state: SessionLayoutState): string | null {
  if (state.activeGroupId === null) return null;
  const group = state.groups.find((group) => group.id === state.activeGroupId);
  if (group === undefined) throw new Error("活动会话组不存在。");
  return group.focusedKey;
}

function requireSessionGroup(
  state: SessionLayoutState,
  key: string,
): SessionGroup {
  const group = findSessionGroup(state, key);
  if (group === undefined) throw new Error("目标会话不存在。");
  return group;
}

function checkNewSession(state: SessionLayoutState, key: string) {
  if (!key) throw new Error("会话 key 不能为空。");
  if (findSessionGroup(state, key) !== undefined)
    throw new Error("会话 key 已存在。");
}

function checkNewGroup(state: SessionLayoutState, id: string) {
  if (!id) throw new Error("会话组 ID 不能为空。");
  if (state.groups.some((group) => group.id === id))
    throw new Error("会话组 ID 已存在。");
}

function checkNewSplit(state: SessionLayoutState, id: string) {
  if (!id) throw new Error("分隔条 ID 不能为空。");
  if (state.groups.some((group) => findSplit(group.root, id) !== undefined))
    throw new Error("分隔条 ID 已存在。");
}

function joinAtEdge(
  target: PaneNode,
  source: PaneNode,
  edge: DropEdge,
  id: string,
): SplitNode {
  const before = edge === "left" || edge === "top";
  return {
    type: "split",
    id,
    direction: edge === "left" || edge === "right" ? "row" : "column",
    ratio: 0.5,
    first: before ? source : target,
    second: before ? target : source,
  };
}

function replaceLeaf(
  node: PaneNode,
  key: string,
  replacement: PaneNode,
): PaneNode {
  if (node.type === "leaf") return node.sessionKey === key ? replacement : node;
  const first = replaceLeaf(node.first, key, replacement);
  if (first !== node.first) return { ...node, first };
  const second = replaceLeaf(node.second, key, replacement);
  return second === node.second ? node : { ...node, second };
}

function pruneNode(node: PaneNode, keys: Set<string>): PaneNode | null {
  if (node.type === "leaf") return keys.has(node.sessionKey) ? null : node;
  const first = pruneNode(node.first, keys);
  const second = pruneNode(node.second, keys);
  if (first === null) return second;
  if (second === null) return first;
  return first === node.first && second === node.second
    ? node
    : { ...node, first, second };
}

function pruneGroup(
  group: SessionGroup,
  keys: Set<string>,
): SessionGroup | null {
  const root = pruneNode(group.root, keys);
  if (root === null) return null;
  if (root === group.root) return group;
  let focusedKey = group.focusedKey;
  if (keys.has(focusedKey)) {
    const previousKeys = collectSessionKeys(group.root);
    const next = previousKeys
      .slice(previousKeys.indexOf(focusedKey) + 1)
      .find((key) => !keys.has(key));
    const remaining = collectSessionKeys(root);
    focusedKey = next === undefined ? remaining[remaining.length - 1] : next;
  }
  return { ...group, root, focusedKey };
}

function changeRatio(node: PaneNode, id: string, ratio: number): PaneNode {
  if (node.type === "leaf") return node;
  if (node.id === id) return node.ratio === ratio ? node : { ...node, ratio };
  const first = changeRatio(node.first, id, ratio);
  if (first !== node.first) return { ...node, first };
  const second = changeRatio(node.second, id, ratio);
  return second === node.second ? node : { ...node, second };
}

export function sessionLayoutReducer(
  state: SessionLayoutState,
  action: SessionLayoutAction,
): SessionLayoutState {
  switch (action.type) {
    case "addGroup": {
      const group = action.group;
      checkNewGroup(state, group.id);
      const keys = new Set<string>();
      const splits = new Set<string>();
      function visit(node: PaneNode, depth: number) {
        if (depth > 16) throw new Error("分屏层级不能超过 16 层。");
        if (node.type === "leaf") {
          checkNewSession(state, node.sessionKey);
          if (keys.has(node.sessionKey)) throw new Error("会话 key 已存在。");
          keys.add(node.sessionKey);
          if (keys.size > 32) throw new Error("工作区最多包含 32 个面板。");
          return;
        }
        checkNewSplit(state, node.id);
        if (splits.has(node.id)) throw new Error("分隔条 ID 已存在。");
        splits.add(node.id);
        if (
          (node.direction !== "row" && node.direction !== "column") ||
          !Number.isFinite(node.ratio) ||
          node.ratio < 0.15 ||
          node.ratio > 0.85
        )
          throw new Error("分屏方向或比例无效。");
        visit(node.first, depth + 1);
        visit(node.second, depth + 1);
      }
      visit(group.root, 0);
      if (!keys.has(group.focusedKey))
        throw new Error("焦点会话不在会话组中。");
      return { groups: [...state.groups, group], activeGroupId: group.id };
    }
    case "addSession": {
      checkNewSession(state, action.sessionKey);
      checkNewGroup(state, action.groupId);
      const group: SessionGroup = {
        id: action.groupId,
        root: { type: "leaf", sessionKey: action.sessionKey },
        focusedKey: action.sessionKey,
      };
      return {
        groups: [...state.groups, group],
        activeGroupId: action.activate === false ? state.activeGroupId : group.id,
      };
    }
    case "focusGroup": {
      if (!state.groups.some((group) => group.id === action.groupId))
        throw new Error("会话组不存在。");
      return state.activeGroupId === action.groupId
        ? state
        : { ...state, activeGroupId: action.groupId };
    }
    case "reorderGroup": {
      const sourceIndex = state.groups.findIndex(
        (group) => group.id === action.groupId,
      );
      if (sourceIndex === -1) throw new Error("来源会话组不存在。");
      const targetIndex = state.groups.findIndex(
        (group) => group.id === action.targetGroupId,
      );
      if (targetIndex === -1) throw new Error("目标会话组不存在。");
      if (sourceIndex === targetIndex) return state;
      const insertionIndex =
        targetIndex +
        (action.position === "after" ? 1 : 0) -
        (sourceIndex < targetIndex ? 1 : 0);
      if (sourceIndex === insertionIndex) return state;
      const groups = state.groups.slice();
      const [group] = groups.splice(sourceIndex, 1);
      groups.splice(insertionIndex, 0, group);
      return { ...state, groups };
    }
    case "focusSession": {
      const group = requireSessionGroup(state, action.sessionKey);
      if (group.focusedKey === action.sessionKey)
        return state.activeGroupId === group.id
          ? state
          : { ...state, activeGroupId: group.id };
      return {
        groups: state.groups.map((item) =>
          item.id === group.id
            ? { ...item, focusedKey: action.sessionKey }
            : item,
        ),
        activeGroupId: group.id,
      };
    }
    case "splitSession": {
      const group = requireSessionGroup(state, action.targetKey);
      checkNewSession(state, action.newKey);
      checkNewSplit(state, action.splitId);
      const target = findLeaf(group.root, action.targetKey)!;
      const root = replaceLeaf(
        group.root,
        action.targetKey,
        joinAtEdge(
          target,
          { type: "leaf", sessionKey: action.newKey },
          action.edge,
          action.splitId,
        ),
      );
      return {
        groups: state.groups.map((item) =>
          item.id === group.id
            ? { ...item, root, focusedKey: action.newKey }
            : item,
        ),
        activeGroupId: group.id,
      };
    }
    case "dockGroup": {
      const source = state.groups.find(
        (group) => group.id === action.sourceGroupId,
      );
      if (source === undefined) throw new Error("来源会话组不存在。");
      const target = requireSessionGroup(state, action.targetKey);
      if (source.id === target.id) throw new Error("不能将会话组拖入自身。");
      checkNewSplit(state, action.splitId);
      const leaf = findLeaf(target.root, action.targetKey)!;
      const root = replaceLeaf(
        target.root,
        action.targetKey,
        joinAtEdge(leaf, source.root, action.edge, action.splitId),
      );
      return {
        groups: state.groups
          .filter((group) => group.id !== source.id)
          .map((group) =>
            group.id === target.id
              ? { ...group, root, focusedKey: source.focusedKey }
              : group,
          ),
        activeGroupId: target.id,
      };
    }
    case "dockSession": {
      if (action.sourceKey === action.targetKey)
        throw new Error("不能将会话拖入自身。");
      const source = requireSessionGroup(state, action.sourceKey);
      const target = requireSessionGroup(state, action.targetKey);
      checkNewSplit(state, action.splitId);
      const moving = findLeaf(source.root, action.sourceKey)!;
      const pruned = pruneGroup(source, new Set([action.sourceKey]));
      const destination = source.id === target.id ? pruned! : target;
      const targetLeaf = findLeaf(destination.root, action.targetKey)!;
      const root = replaceLeaf(
        destination.root,
        action.targetKey,
        joinAtEdge(targetLeaf, moving, action.edge, action.splitId),
      );
      const groups: SessionGroup[] = [];
      for (const group of state.groups) {
        if (group.id === target.id)
          groups.push({ ...destination, root, focusedKey: action.sourceKey });
        else if (group.id !== source.id) groups.push(group);
        else if (pruned !== null) groups.push(pruned);
      }
      return { groups, activeGroupId: target.id };
    }
    case "detachSession": {
      const source = requireSessionGroup(state, action.sessionKey);
      if (source.root.type === "leaf")
        return state.activeGroupId === source.id
          ? state
          : { ...state, activeGroupId: source.id };
      checkNewGroup(state, action.groupId);
      const moving = findLeaf(source.root, action.sessionKey)!;
      const pruned = pruneGroup(source, new Set([action.sessionKey]))!;
      const groups: SessionGroup[] = [];
      for (const group of state.groups) {
        if (group.id !== source.id) groups.push(group);
        else
          groups.push(pruned, {
            id: action.groupId,
            root: moving,
            focusedKey: action.sessionKey,
          });
      }
      return { groups, activeGroupId: action.groupId };
    }
    case "closeSessions": {
      if (action.keys.length === 0) return state;
      const keys = new Set(action.keys);
      if (keys.size !== action.keys.length)
        throw new Error("关闭列表包含重复的会话 key。");
      for (const key of keys) requireSessionGroup(state, key);
      const groups: SessionGroup[] = [];
      for (const group of state.groups) {
        const pruned = pruneGroup(group, keys);
        if (pruned !== null) groups.push(pruned);
      }
      if (groups.length === 0) return { groups, activeGroupId: null };
      if (groups.some((group) => group.id === state.activeGroupId))
        return { groups, activeGroupId: state.activeGroupId };
      const survivingIds = new Set(groups.map((group) => group.id));
      const previousIndex = state.groups.findIndex(
        (group) => group.id === state.activeGroupId,
      );
      const next = state.groups
        .slice(previousIndex + 1)
        .find((group) => survivingIds.has(group.id));
      return {
        groups,
        activeGroupId:
          next === undefined ? groups[groups.length - 1].id : next.id,
      };
    }
    case "setRatio": {
      if (!Number.isFinite(action.ratio))
        throw new Error("分割比例必须是有限数值。");
      const group = state.groups.find(
        (group) => findSplit(group.root, action.splitId) !== undefined,
      );
      if (group === undefined) throw new Error("分隔条不存在。");
      const root = changeRatio(
        group.root,
        action.splitId,
        Math.min(0.85, Math.max(0.15, action.ratio)),
      );
      if (root === group.root) return state;
      return {
        ...state,
        groups: state.groups.map((item) =>
          item.id === group.id ? { ...item, root } : item,
        ),
      };
    }
  }
}

export interface PaneRect {
  sessionKey: string;
  x: number;
  y: number;
  width: number;
  height: number;
}
export interface DividerRect {
  id: string;
  direction: SplitDirection;
  ratio: number;
  x: number;
  y: number;
  width: number;
  height: number;
  splitX: number;
  splitY: number;
  splitWidth: number;
  splitHeight: number;
  usableSize: number;
}
export interface LayoutRects {
  panes: PaneRect[];
  dividers: DividerRect[];
}

export function layoutRects(
  root: PaneNode,
  width: number,
  height: number,
  gap = 6,
): LayoutRects {
  if (
    ![width, height, gap].every((value) => Number.isFinite(value) && value >= 0)
  )
    throw new Error("布局尺寸和间隔必须是非负有限数值。");
  const panes: PaneRect[] = [];
  const dividers: DividerRect[] = [];
  function visit(node: PaneNode, x: number, y: number, w: number, h: number) {
    if (node.type === "leaf") {
      panes.push({ sessionKey: node.sessionKey, x, y, width: w, height: h });
      return;
    }
    const row = node.direction === "row";
    const spacing = Math.min(gap, row ? w : h);
    const usableSize = (row ? w : h) - spacing;
    const firstSize = usableSize * node.ratio;
    const secondSize = usableSize - firstSize;
    dividers.push({
      id: node.id,
      direction: node.direction,
      ratio: node.ratio,
      x: row ? x + firstSize : x,
      y: row ? y : y + firstSize,
      width: row ? spacing : w,
      height: row ? h : spacing,
      splitX: x,
      splitY: y,
      splitWidth: w,
      splitHeight: h,
      usableSize,
    });
    visit(node.first, x, y, row ? firstSize : w, row ? h : firstSize);
    visit(
      node.second,
      row ? x + firstSize + spacing : x,
      row ? y : y + firstSize + spacing,
      row ? secondSize : w,
      row ? h : secondSize,
    );
  }
  visit(root, 0, 0, width, height);
  return { panes, dividers };
}
