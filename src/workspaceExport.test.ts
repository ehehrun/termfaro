import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { isImeKeyEvent } from "./terminalKeyboard.ts";
import { emptyWorkspace, newHost } from "./types.ts";

const source = ts.createSourceFile(
  "App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TSX,
);
let dialogSource = "";
let closeSource = "";
let submitSource = "";
let openHostsSource = "";
let nativeImportListener = "";
let nativeImportClaim = "";
const importFunctions = new Map<string, string>();
function visit(node: ts.Node) {
  if (ts.isFunctionDeclaration(node)) {
    if (node.name?.text === "BackupDialog") dialogSource = node.getText(source);
    if (node.name?.text === "closeTransferDialog")
      closeSource = node.getText(source);
    if (
      node.name?.text === "selectBackupImport" ||
      node.name?.text === "releaseImportPicking"
    )
      importFunctions.set(node.name.text, node.getText(source));
  }
  if (
    ts.isCallExpression(node) &&
    node.expression.getText(source) === "useEffect"
  ) {
    const effect = node.arguments[0].getText(source);
    if (effect.includes('listen("workspace-import-requested"'))
      nativeImportListener = effect;
    if (node.arguments[1]?.getText(source).includes("nativeImportSignal"))
      nativeImportClaim = effect;
  }
  if (
    ts.isJsxSelfClosingElement(node) &&
    node.tagName.getText(source) === "BackupDialog"
  ) {
    const attribute = node.attributes.properties.find(
      (attribute) =>
        ts.isJsxAttribute(attribute) &&
        attribute.name.getText(source) === "onSubmit",
    ) as ts.JsxAttribute;
    submitSource = (
      attribute.initializer as ts.JsxExpression
    ).expression!.getText(source);
  }
  if (
    ts.isJsxElement(node) &&
    node.openingElement.tagName.getText(source) === "button" &&
    node.children.some(
      (child) =>
        ts.isJsxExpression(child) &&
        child.expression !== undefined &&
        ts.isCallExpression(child.expression) &&
        child.expression.arguments[0]?.getText(source) ===
          '"仅导出主机（不含凭据）"',
    )
  ) {
    const attribute = node.openingElement.attributes.properties.find(
      (attribute) =>
        ts.isJsxAttribute(attribute) &&
        attribute.name.getText(source) === "onClick",
    ) as ts.JsxAttribute;
    openHostsSource = (
      attribute.initializer as ts.JsxExpression
    ).expression!.getText(source);
  }
  ts.forEachChild(node, visit);
}
visit(source);
assert.ok(dialogSource && closeSource && submitSource && openHostsSource);
assert.ok(nativeImportListener && nativeImportClaim && importFunctions.size === 2);
const compiled = ts.transpileModule(
  `${dialogSource}\n${closeSource}\n${[...importFunctions.values()].join("\n")}\nexports.api={BackupDialog,closeTransferDialog,submit:${submitSource},openHosts:${openHostsSource},releaseImportPicking,nativeImportListener:${nativeImportListener},nativeImportClaim:${nativeImportClaim}};`,
  {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      jsx: ts.JsxEmit.ReactJSX,
    },
  },
).outputText;
const workspace = Object.freeze({
  ...emptyWorkspace,
  hosts: Object.freeze([
    Object.freeze({
      ...newHost(),
      id: "original#host",
      username: " 原名#account ",
      credentialId: "saved-credential",
      identityFile: "/not-read/private-key",
    }),
  ]),
});
const originalWorkspace = JSON.stringify(workspace);
type Kind = "export" | "export-hosts" | { id: string; name: string };
type Element = { type: any; props: Record<string, any> };
function fixture(
  kind: Kind | null,
  native: (command: string, args: any) => Promise<unknown> = async (command) =>
    command === "import_workspace" ? workspace : null,
) {
  const calls: { command: string; args: any }[] = [];
  const notes: { text: string; error: boolean }[] = [];
  const state = {
    dialog: kind as Kind | null,
    pending: null as any,
    menu: true,
    importWakes: 0,
  };
  const context: any = {
    exports: {},
    TextEncoder,
    workspace,
    workspaceLocked: false,
    desktop: true,
    transferDialog: kind,
    dataDirectoryRevision: 7,
    dataDirectoryRevisionRef: { current: 7 },
    broadcastContext: { current: { workspaceLocked: false } },
    saveInFlight: { current: false },
    unlockInFlight: { current: false },
    importPicking: { current: false },
    nativeImportRequested: { current: false },
    canClaimNativeImport: true,
    canClaimNativeImportRef: { current: true },
    wakeNativeImport: () => state.importWakes++,
    requestNativeImport: () => {
      context.nativeImportRequested.current = true;
      context.wakeNativeImport();
    },
    t: (key: string, values: Record<string, string> = {}) =>
      key.replace(/\{(\w+)\}/g, (_, key: string) => values[key]),
    notify: (text: string, error = false) => notes.push({ text, error }),
    invoke: async (command: string, args: any) => {
      calls.push({ command, args });
      return native(command, args);
    },
    setTransferDialog: (value: Kind | null) => {
      state.dialog = value;
    },
    setPendingImport: (value: any) => {
      state.pending = value;
    },
    setMenuOpen: (value: boolean) => {
      state.menu = value;
    },
    isImeKeyEvent,
    Modal: "Modal",
    LockKeyhole: "LockKeyhole",
    X: "X",
    FileKey2: "FileKey2",
    require: (name: string) => {
      assert.equal(name, "react/jsx-runtime");
      const jsx = (type: any, props: Record<string, any>) => ({ type, props });
      return { jsx, jsxs: jsx };
    },
  };
  context.useI18n = () => ({ t: context.t });
  runInNewContext(compiled, context);

  function mountDialog() {
    const cells: any[] = [];
    let index = 0;
    let tree: Element;
    let closed = 0;
    context.useState = (initial: any) => {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = initial;
      return [
        cells[slot],
        (value: any) => {
          cells[slot] = value;
        },
      ];
    };
    context.useRef = (initial: any) => {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: initial };
      return cells[slot];
    };
    function render() {
      index = 0;
      tree = context.exports.api.BackupDialog({
        kind,
        onClose: () => {
          closed++;
        },
        onSubmit: context.exports.api.submit,
      });
    }
    function all(type?: any): Element[] {
      const elements: Element[] = [];
      function visit(node: any) {
        if (Array.isArray(node)) node.forEach(visit);
        else if (node && typeof node === "object" && "props" in node) {
          if (type === undefined || node.type === type) elements.push(node);
          visit(node.props.children);
        }
      }
      visit(tree);
      return elements;
    }
    function text(node: any): string {
      if (Array.isArray(node)) return node.map(text).join("");
      if (node && typeof node === "object") return text(node.props.children);
      return node === undefined || node === null || typeof node === "boolean"
        ? ""
        : String(node);
    }
    render();
    return {
      all,
      text: () => text(tree),
      inputs: () => all("input"),
      form: () => all("form")[0],
      password(value: string, confirmation = value) {
        all("input")[0].props.onChange({ target: { value } });
        render();
        if (all("input").length === 2) {
          all("input")[1].props.onChange({ target: { value: confirmation } });
          render();
        }
      },
      async submit() {
        const pending = all("form")[0].props.onSubmit({ preventDefault() {} });
        render();
        await pending;
        render();
      },
      get closed() {
        return closed;
      },
    };
  }
  return {
    api: context.exports.api,
    context,
    calls,
    notes,
    state,
    mountDialog,
  };
}

test("主机导出菜单只打开独立模式，关闭两种导出不取消导入文件", async () => {
  const host = fixture("export-hosts");
  host.api.openHosts();
  assert.equal(host.state.dialog, "export-hosts");
  assert.equal(host.state.menu, false);
  assert.equal(host.calls.length, 0);
  for (const kind of ["export", "export-hosts"] as const) {
    const view = fixture(kind);
    view.api.closeTransferDialog();
    assert.equal(view.state.dialog, null);
    assert.equal(view.calls.length, 0);
  }
  const imported = fixture({ id: "opaque-selected-id", name: "archive.tto" });
  imported.api.closeTransferDialog();
  assert.equal(imported.calls[0].command, "cancel_workspace_import");
  assert.equal(imported.calls[0].args.id, "opaque-selected-id");
});

test("两种导出传递原工作区和原口令，仅 hostsOnly 模式参数不同", async () => {
  const password = "  原始 password #  ";
  for (const kind of ["export", "export-hosts"] as const) {
    const app = fixture(kind, async () => "/chosen/archive.tto");
    const dialog = app.mountDialog();
    dialog.password(password);
    await dialog.submit();
    assert.equal(app.calls.length, 1);
    assert.equal(app.calls[0].command, "export_workspace");
    assert.equal(app.calls[0].args.workspace, workspace);
    assert.equal(app.calls[0].args.password, password);
    assert.equal(app.calls[0].args.hostsOnly, kind === "export-hosts");
    assert.equal(app.state.dialog, null);
    assert.equal(app.notes.length, 1);
    assert.equal(app.notes[0].error, false);
    assert.equal(JSON.stringify(workspace), originalWorkspace);
  }
});

test("两种导出均在选保存位置前检查 UTF-8 字节和确认口令", async () => {
  for (const kind of ["export", "export-hosts"] as const) {
    for (const [password, confirmation, expected] of [
      ["short", "short", "12–1024"],
      ["密".repeat(342), "密".repeat(342), "12–1024"],
      ["long password", "different password", "不一致"],
    ]) {
      const app = fixture(kind);
      const dialog = app.mountDialog();
      assert.equal(dialog.inputs().length, 2);
      dialog.password(password, confirmation);
      await dialog.submit();
      assert.equal(app.calls.length, 0);
      assert.ok(dialog.text().includes(expected));
      assert.equal(app.state.dialog, kind);
    }
    for (const password of ["四字口令", "密".repeat(341) + "a"]) {
      const app = fixture(kind);
      const dialog = app.mountDialog();
      dialog.password(password);
      await dialog.submit();
      assert.equal(app.calls.length, 1);
      assert.equal(app.calls[0].args.password, password);
    }
  }
});

test("导出重复提交只发一次，IME 与按住 Enter 保留原阻止规则", async () => {
  let finish!: () => void;
  const waiting = new Promise<null>((resolve) => {
    finish = () => resolve(null);
  });
  const app = fixture("export-hosts", async () => waiting);
  const dialog = app.mountDialog();
  for (const [repeat, isComposing, keyCode] of [
    [true, false, 13],
    [false, true, 13],
    [false, false, 229],
  ]) {
    let prevented = false;
    dialog.form().props.onKeyDown({
      key: "Enter",
      repeat,
      nativeEvent: { isComposing, keyCode },
      preventDefault() {
        prevented = true;
      },
    });
    assert.equal(prevented, true);
  }
  dialog.password("valid password");
  const first = dialog.submit();
  await dialog.submit();
  assert.equal(app.calls.length, 1);
  assert.equal(dialog.all("Modal")[0].props.preventClose, true);
  assert.ok(dialog.inputs().every((input) => input.props.disabled));
  finish();
  await first;
  assert.equal(dialog.all("Modal")[0].props.preventClose, false);
  assert.equal(app.notes.length, 0);
});

test("保存选择取消不报告成功，目录切换晚回执不关闭新对话框", async () => {
  for (const kind of ["export", "export-hosts"] as const) {
    const app = fixture(kind);
    await app.api.submit("valid password");
    assert.equal(app.notes.length, 0);
    assert.equal(app.state.pending, null);
    assert.equal(app.state.dialog, null);
  }
  let finish!: () => void;
  const app = fixture(
    "export-hosts",
    () =>
      new Promise<null>((resolve) => {
        finish = () => resolve(null);
      }),
  );
  const pending = app.api.submit("valid password");
  app.context.dataDirectoryRevisionRef.current++;
  app.state.dialog = "export";
  finish();
  await pending;
  assert.equal(app.state.dialog, "export");
  assert.equal(app.notes.length, 0);
});

test("导入仍使用所选文件 ID，单口令只预览，目录变化拒绝晚到结果", async () => {
  const selected = { id: "opaque#import-id", name: "原始 archive.tto" };
  const app = fixture(selected);
  const dialog = app.mountDialog();
  assert.equal(dialog.inputs().length, 1);
  assert.ok(dialog.text().includes(selected.name));
  dialog.password("  原始 password  ");
  await dialog.submit();
  assert.equal(app.calls.length, 1);
  assert.equal(app.calls[0].command, "import_workspace");
  assert.equal(app.calls[0].args.id, selected.id);
  assert.equal(app.calls[0].args.password, "  原始 password  ");
  assert.equal(app.calls[0].args.hostsOnly, undefined);
  assert.equal(app.state.pending.workspace, workspace);
  assert.ok(app.state.pending.source.includes(selected.name));
  const stale = fixture(selected, async () => {
    stale.context.dataDirectoryRevisionRef.current++;
    return workspace;
  });
  await stale.api.submit("valid password");
  assert.equal(stale.state.pending, null);
  assert.equal(stale.state.dialog, selected);
  assert.equal(stale.notes[0].error, true);
});

test("系统备份打开先监听再领取，忙碌时保留请求，目录变化时取消原 ID", async () => {
  let reply!: (selected: Kind) => void;
  const app = fixture(null, (command) =>
    command === "claim_workspace_import"
      ? new Promise<Kind>((resolve) => {
          reply = resolve;
        })
      : Promise.resolve(null),
  );
  let wake!: () => void;
  let unlistened = false;
  app.context.listen = async (event: string, callback: () => void) => {
    assert.equal(event, "workspace-import-requested");
    wake = callback;
    return () => {
      unlistened = true;
    };
  };
  const dispose = app.api.nativeImportListener();
  await Promise.resolve();
  assert.equal(app.state.importWakes, 1);
  app.context.canClaimNativeImport = false;
  app.api.nativeImportClaim();
  app.context.canClaimNativeImport = true;
  app.context.importPicking.current = true;
  app.api.nativeImportClaim();
  assert.equal(app.calls.length, 0);
  app.api.releaseImportPicking();
  assert.equal(app.state.importWakes, 2);
  app.api.nativeImportClaim();
  assert.equal(app.calls[0].command, "claim_workspace_import");
  assert.equal(app.calls[0].args, undefined);
  wake();
  app.api.nativeImportClaim();
  assert.equal(app.calls.length, 1);
  app.context.dataDirectoryRevisionRef.current++;
  reply({ id: "native-id", name: "native.tto" });
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(app.state.dialog, null);
  assert.equal(app.calls[1].command, "cancel_workspace_import");
  assert.equal(app.calls[1].args.id, "native-id");
  assert.equal(app.state.importWakes, 4);
  assert.equal(app.context.nativeImportRequested.current, true);
  dispose();
  assert.equal(unlistened, true);
});

test("两种导出和导入的原生失败保留口令并显示错误，锁定时不调用原生", async () => {
  for (const kind of [
    "export",
    "export-hosts",
    { id: "selected", name: "archive.tto" },
  ] as const) {
    const app = fixture(kind, async () => {
      throw new Error("native failure");
    });
    const dialog = app.mountDialog();
    dialog.password("valid password");
    await dialog.submit();
    assert.ok(dialog.text().includes("native failure"));
    assert.equal(dialog.inputs()[0].props.value, "valid password");
    assert.equal(app.state.dialog, kind);
    assert.equal(app.notes.length, 0);
    const locked = fixture(kind);
    locked.context.workspaceLocked = true;
    await assert.rejects(locked.api.submit("valid password"));
    assert.equal(locked.calls.length, 0);
  }
});
