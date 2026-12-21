import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { emptyWorkspace, type Workspace } from "./types.ts";

type PendingImport = {
  workspace: Workspace;
  source: string;
  warnings: string[];
  onAccepted?: () => void;
  cloud?: boolean;
};
type Handlers = {
  enabled(enabled: boolean): void;
  receive(workspace: Workspace, source: string, onAccepted?: () => void): void;
  confirm(expected: Workspace, next: Workspace): Promise<void>;
};

const source = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);

function findNode(predicate: (node: ts.Node) => boolean): ts.Node {
  const matches: ts.Node[] = [];
  const visit = (node: ts.Node) => {
    if (predicate(node)) matches.push(node);
    ts.forEachChild(node, visit);
  };
  visit(source);
  assert.equal(matches.length, 1, "Expected one matching App node");
  return matches[0];
}

function handler(component: string, prop: string): string {
  const node = findNode((node) =>
    ts.isJsxSelfClosingElement(node) && node.tagName.getText(source) === component,
  ) as ts.JsxSelfClosingElement;
  const attribute = node.attributes.properties.find((attribute) =>
    ts.isJsxAttribute(attribute) && attribute.name.getText(source) === prop,
  );
  assert.ok(attribute && ts.isJsxAttribute(attribute));
  assert.ok(attribute.initializer && ts.isJsxExpression(attribute.initializer));
  assert.ok(attribute.initializer.expression);
  return attribute.initializer.expression.getText(source);
}

const enabledRef = findNode((node) =>
  ts.isVariableDeclaration(node) && node.name.getText(source) === "cloudSyncEnabledRef",
) as ts.VariableDeclaration;
assert.ok(enabledRef.initializer);

const compiled = ts.transpileModule(`
  function initialEnabledRef() {
    return ${enabledRef.initializer.getText(source)};
  }
  function callbacks({
    dataDirectoryRevision, dataDirectoryRevisionRef, cloudSyncEnabledRef,
    workspaceLocked, pendingImport, workspaceRef, saveWorkspace,
    setPendingImport, notify, t,
  }) {
    return {
      enabled: ${handler("CloudSyncView", "onEnabledChange")},
      receive: ${handler("CloudSyncView", "onImport")},
      confirm: ${handler("WorkspaceImportDialog", "onImport")},
    };
  }
  globalThis.appCallbacks = { initialEnabledRef, callbacks };
`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const context = {
  useRef: (current: boolean) => ({ current }),
  appCallbacks: undefined as unknown as {
    initialEnabledRef(): { current: boolean };
    callbacks(scope: Record<string, unknown>): Handlers;
  },
};
runInNewContext(compiled, context);

function mount(initial: PendingImport | null = null) {
  let pending = initial;
  const enabled = context.appCallbacks.initialEnabledRef();
  const directory = { current: 0 };
  const workspace = { current: emptyWorkspace };
  const saved: Workspace[] = [];
  const notices: { text: string; error: boolean }[] = [];
  const actions: string[] = [];
  function render(locked = false) {
    return context.appCallbacks.callbacks({
      dataDirectoryRevision: directory.current,
      dataDirectoryRevisionRef: directory,
      cloudSyncEnabledRef: enabled,
      workspaceLocked: locked,
      pendingImport: pending,
      workspaceRef: workspace,
      saveWorkspace: async (next: Workspace) => {
        actions.push("save");
        saved.push(next);
      },
      setPendingImport(next: PendingImport | null | ((current: PendingImport | null) => PendingImport | null)) {
        pending = typeof next === "function" ? next(pending) : next;
        actions.push(pending === null ? "clear" : "preview");
      },
      notify(text: string, error = false) {
        notices.push({ text, error });
        actions.push("notify");
      },
      t: (text: string) => text,
    });
  }
  return {
    enabled, directory, workspace, saved, notices, actions, render,
    pending: () => pending,
  };
}

const incoming: Workspace = {
  ...emptyWorkspace,
  snippets: [{ id: "cloud-command", name: "Cloud command", command: "pwd", group: "" }],
};
const merged: Workspace = {
  ...incoming,
  snippets: [...incoming.snippets, { id: "local-command", name: "Local command", command: "uptime", group: "" }],
};

test("App starts with cloud imports disabled and accepts previews only after enabling", () => {
  const app = mount();
  const handlers = app.render();
  assert.equal(app.enabled.current, false);
  handlers.receive(incoming, "iCloud Drive");
  assert.equal(app.pending(), null);
  assert.equal(app.saved.length, 0);

  handlers.enabled(true);
  const accepted = () => {};
  handlers.receive(incoming, "iCloud Drive", accepted);
  assert.equal(app.pending()!.cloud, true);
  assert.equal(app.pending()!.workspace, incoming);
  assert.equal(app.pending()!.source, "iCloud Drive");
  assert.equal(app.pending()!.warnings.length, 0);
  assert.equal(app.pending()!.onAccepted, accepted);
});

test("disabling clears a cloud preview and an old confirmation cannot save it", async () => {
  const app = mount();
  const handlers = app.render();
  handlers.enabled(true);
  let accepted = 0;
  handlers.receive(incoming, "OpenBao", () => accepted++);
  const oldConfirmation = app.render().confirm;
  handlers.enabled(false);
  assert.equal(app.pending(), null);
  await assert.rejects(oldConfirmation(emptyWorkspace, merged), /请先开启云端同步/);
  assert.equal(app.saved.length, 0);
  assert.equal(accepted, 0);
});

test("disabling preserves a local backup preview and its ordinary import flow", async () => {
  const local: PendingImport = { workspace: incoming, source: "本地加密备份", warnings: [] };
  const app = mount(local);
  const handlers = app.render();
  handlers.enabled(false);
  assert.equal(app.pending(), local);
  await handlers.confirm(emptyWorkspace, merged);
  assert.equal(app.saved[0], merged);
  assert.equal(app.pending(), null);
  assert.equal(app.notices.at(-1)!.text, "工作空间已导入");
});

test("callbacks from a previous directory cannot enable, clear, or import into the current space", async () => {
  const currentPreview: PendingImport = { workspace: incoming, source: "New space", warnings: [], cloud: true };
  const app = mount(currentPreview);
  const old = app.render();
  app.directory.current++;

  old.enabled(true);
  assert.equal(app.enabled.current, false);
  app.enabled.current = true;
  old.enabled(false);
  assert.equal(app.enabled.current, true);
  assert.equal(app.pending(), currentPreview);

  old.receive(merged, "Old directory");
  assert.equal(app.pending(), currentPreview);
  assert.equal(app.notices.at(-1)!.error, true);
  await assert.rejects(old.confirm(emptyWorkspace, merged), /工作区已变化/);
  assert.equal(app.saved.length, 0);
});

test("a locked workspace rejects incoming cloud previews even when sync is enabled", () => {
  const app = mount();
  app.render().enabled(true);
  app.render(true).receive(incoming, "Google Drive");
  assert.equal(app.pending(), null);
  assert.equal(app.notices.at(-1)!.text, "请先解锁本地工作区，再应用远程快照。");
});

test("an enabled cloud confirmation saves the merged workspace before accepting and clearing", async () => {
  const app = mount();
  const handlers = app.render();
  handlers.enabled(true);
  handlers.receive(incoming, "OneDrive", () => app.actions.push("accepted"));
  app.actions.length = 0;
  await app.render().confirm(emptyWorkspace, merged);
  assert.equal(app.saved[0], merged);
  assert.equal(app.pending(), null);
  assert.deepEqual(app.actions, ["save", "accepted", "clear", "notify"]);
});

test("an enabled cloud preview still checks the exact current workspace before saving", async () => {
  const app = mount();
  const handlers = app.render();
  handlers.enabled(true);
  handlers.receive(incoming, "iCloud Drive");
  const confirmation = app.render().confirm;
  app.workspace.current = merged;
  await assert.rejects(confirmation(emptyWorkspace, merged), /工作区已变化/);
  assert.equal(app.saved.length, 0);
  assert.equal(app.pending()!.workspace, incoming);
});
