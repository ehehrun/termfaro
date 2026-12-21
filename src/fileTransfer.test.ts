import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import {
  displayLocalFilePath,
  finishTransfers,
  pointInPane,
  selectFilePaths,
  sortedFiles,
  type DirectoryListing,
  type FileEntry,
  type TransferJob,
} from "./fileTransfer.ts";
import { sameHostConnection } from "./hostIdentity.ts";
import {
  initialNavigation,
  navigationReducer,
  type Page,
} from "./navigation.ts";

function transferJob(id: string, status: TransferJob["status"]): TransferJob {
  return {
    id,
    connectionId: "connection",
    direction: "upload",
    paths: [`/local/${id}.txt`],
    destination: "/remote",
    overwrite: false,
    status,
  };
}

test("transfer history follows finish order when a later queued task is cancelled first", () => {
  const first = transferJob("first", "running");
  const second = transferJob("second", "queued");
  const next = transferJob("next", "queued");
  const cancelled = finishTransfers([first, second, next], (job) =>
    job.id === second.id ? { status: "cancelled" } : undefined,
  );
  const completed = finishTransfers(cancelled, (job) =>
    job.id === first.id ? { status: "completed" } : undefined,
  );
  assert.deepEqual(completed, [
    next,
    { ...second, status: "cancelled" },
    { ...first, status: "completed" },
  ]);
});

test("finishing a task caps history at 50 without dropping or reordering pending tasks", () => {
  const pending = [
    transferJob("cancelling", "cancelling"),
    transferJob("conflict", "conflict"),
    transferJob("queued", "queued"),
  ];
  const history = Array.from({ length: 50 }, (_, index) =>
    transferJob(`completed-${index}`, "completed"),
  );
  const running = transferJob("running", "running");
  const result = finishTransfers([running, ...pending, ...history], (job) =>
    job.id === running.id
      ? { status: "error", error: "Remote permission denied" }
      : undefined,
  );
  assert.deepEqual(result, [
    ...pending,
    ...history.slice(1),
    { ...running, status: "error", error: "Remote permission denied" },
  ]);
  assert.strictEqual(
    finishTransfers(result, (job) =>
      job.id === running.id ? { status: "cancelled" } : undefined,
    ),
    result,
  );
});

function component(file: string, name: string) {
  const source = ts.createSourceFile(
    file,
    readFileSync(new URL(file, import.meta.url), "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const declaration = source.statements.find(
    (node) => ts.isFunctionDeclaration(node) && node.name?.text === name,
  );
  assert.ok(declaration && ts.isFunctionDeclaration(declaration));
  assert.ok(declaration.body);
  return declaration.body;
}
function declaration(body: ts.Block, name: string) {
  const node = body.statements.find(
    (statement) =>
      ts.isFunctionDeclaration(statement) && statement.name?.text === name,
  );
  assert.ok(node);
  return node.getText();
}
const compile = (source: string) =>
  ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;

test("主机菜单打开文件传输标签并连接指定主机，有待处理传输时保留当前连接", async () => {
  const app = component("./App.tsx", "App");
  let onSFTP: ts.Expression | undefined;
  function visit(node: ts.Node) {
    if (
      ts.isJsxAttribute(node) &&
      node.name.getText() === "onSFTP" &&
      node.initializer &&
      ts.isJsxExpression(node.initializer)
    )
      onSFTP = node.initializer.expression;
    ts.forEachChild(node, visit);
  }
  visit(app);
  assert.ok(onSFTP);
  const host = {
    id: "sftp-target",
    name: "目标主机",
    hostname: "target.example",
  };
  let requestedHostId: string | null = null;
  let navigation = initialNavigation;
  runInNewContext(
    compile(
      `${declaration(app, "openHostFileTransfer")}\n(${onSFTP.getText()})()`,
    ),
    {
      host,
      sshHosts: [host],
      checkHostSelectionScope: () => {},
      dataDirectoryRevision: 1,
      saveInFlight: { current: false },
      unlockInFlight: { current: false },
      setFileTransferHostId: (id: string) => (requestedHostId = id),
      nav: (page: Page) => {
        navigation = navigationReducer(navigation, { type: "navigate", page });
      },
      notify: assert.fail,
    },
  );
  assert.equal(navigation.page, "transfer");
  assert.deepEqual(navigation.toolTabs, ["transfer"]);
  assert.equal(navigation.homePage, initialNavigation.homePage);
  assert.strictEqual(
    navigation.openedHomePages,
    initialNavigation.openedHomePages,
  );
  assert.equal(requestedHostId, host.id);

  const transfer = component(
    "./components/FileTransferView.tsx",
    "FileTransferView",
  );
  const calls: string[] = [];
  const connectedHosts: (typeof host)[] = [];
  const other = {
    id: "other-target",
    name: "另一台主机",
    hostname: "other-target.example",
  };
  const hosts = [host, other];
  const current = {
    id: "existing",
    host: { id: "other", hostname: "other.example" },
    directoryRevision: 1,
    status: "connected",
  };
  const context = {
    hosts,
    latest: { current: { hosts } },
    connectionRef: { current: null as typeof current | null },
    hostSwitchClose: { current: null as Promise<boolean> | null },
    directoryRevision: 1,
    pendingCount: 0,
    setHostId: (id: string) => calls.push(`select ${id}`),
    connect: (target: typeof host) => connectedHosts.push(target),
    disconnect: (): Promise<boolean> =>
      assert.fail("已有传输时不能断开当前连接"),
    sameHostConnection,
    notify: () => calls.push("notify"),
    t: (message: string) => message,
  };
  const openRequestedHost = runInNewContext(
    compile(`${declaration(transfer, "openRequestedHost")}\nopenRequestedHost`),
    context,
  );
  await openRequestedHost(requestedHostId, () => true);
  assert.deepEqual(calls, [`select ${host.id}`]);
  assert.strictEqual(connectedHosts[0], host);
  context.connectionRef.current = current;
  context.pendingCount = 1;
  await openRequestedHost(requestedHostId, () => true);
  assert.deepEqual(calls.slice(1), [`select ${host.id}`, "notify"]);
  assert.strictEqual(context.connectionRef.current, current);

  context.pendingCount = 0;
  let finishDisconnect!: () => void;
  const closing = new Promise<void>((resolve) => {
    finishDisconnect = resolve;
  });
  context.disconnect = async () => {
    assert.equal(context.connectionRef.current?.status, "connected");
    context.connectionRef.current = { ...current, status: "disconnecting" };
    await closing;
    context.connectionRef.current = null;
    return true;
  };
  let firstRequestIsCurrent = true;
  const first = openRequestedHost(host.id, () => firstRequestIsCurrent);
  firstRequestIsCurrent = false;
  const last = openRequestedHost(other.id, () => true);
  assert.equal(connectedHosts.length, 1);
  finishDisconnect();
  await Promise.all([first, last]);
  assert.equal(connectedHosts.length, 2);
  assert.strictEqual(connectedHosts[1], other);
});

test("文件右键保留命中的多选，其他项目只操作单项，空白处保留当前目录", () => {
  const entries: FileEntry[] = ["第一个", "空 格", "第三个"].map((name) => ({
    name,
    path: `/远端/${name}`,
    kind: "file",
    size: 12,
    modified: null,
  }));
  const listing: DirectoryListing = { path: "/远端", parent: "/", entries };
  let selection = new Set([entries[0].path, entries[1].path]);
  const menus: { listing: DirectoryListing; entry: FileEntry | null; entries: FileEntry[] }[] = [];
  const pane = component("./components/FileTransferView.tsx", "FilePane");
  const open = runInNewContext(compile(`${declaration(pane, "openMenu")}\nopenMenu`), {
    canOpenMenu: true,
    listing,
    entries,
    selection,
    anchor: { current: null },
    onSelection: (next: Set<string>) => (selection = next),
    menuTrigger: { current: null },
    setMenu: (menu: (typeof menus)[number]) => menus.push(menu),
  });
  const trigger = { focus() {} };
  open(trigger, entries[1]);
  assert.deepEqual(Array.from(menus[0].entries), entries.slice(0, 2));
  assert.strictEqual(menus[0].entry, entries[1]);
  open(trigger, null);
  assert.equal(menus[1].entries.length, 0);
  assert.strictEqual(menus[1].listing, listing);
  assert.equal(selection.size, 2);
  open(trigger, entries[2]);
  assert.deepEqual(Array.from(selection), [entries[2].path]);
  assert.deepEqual(Array.from(menus[2].entries), [entries[2]]);
});

test("文件菜单使用原始路径，本地定位拒绝远端和过期目录并报告失败", async () => {
  const localEntry = { path: String.raw`\\?\C:\Files\a #.txt` };
  const remoteEntry = { path: "/srv/远端/a b.txt" };
  const local = { path: String.raw`\\?\C:\Files` };
  const remote = { path: "/srv/远端" };
  const calls: [string, string[], string][] = [];
  const clipboard: string[] = [];
  const revealed: [string, string][] = [];
  const notices: string[] = [];
  const localDesired = { current: local.path };
  const remoteDesired = { current: remote.path };
  const pane = component("./components/FileTransferView.tsx", "FileTransferView");
  const action = runInNewContext(compile(
    ["currentListing", "copyPath", "fileAction"].map((name) => declaration(pane, name)).join("\n") + "\nfileAction",
  ), {
    latest: { current: { active: true, modalPending: false } },
    mutationRunning: { current: false },
    localRef: { current: local },
    remoteRef: { current: remote },
    localDesired,
    remoteDesired,
    connectionRef: { current: { status: "connected" } },
    enqueue: (direction: string, paths: string[], dest: string) =>
      calls.push([direction, Array.from(paths), dest]),
    navigator: { clipboard: { async writeText(path: string) { clipboard.push(path); } } },
    revealLabel: "Show in File Explorer",
    alive: { current: true },
    notify: (message: string) => notices.push(message),
    t: (key: string, { error }: { error: string }) => key.replace("{error}", error),
    async invoke(command: string, { path }: { path: string }) {
      revealed.push([command, path]);
      throw new Error("File has been removed");
    },
  });
  action("local", local, { kind: "transfer", entries: [localEntry] });
  action("remote", remote, { kind: "transfer", entries: [remoteEntry] });
  action("local", local, { kind: "copy", path: localEntry.path });
  action("local", local, { kind: "reveal", path: localEntry.path });
  action("remote", remote, { kind: "reveal", path: remoteEntry.path });
  remoteDesired.current = "/another-directory";
  action("local", local, { kind: "transfer", entries: [localEntry] });
  action("remote", remote, { kind: "transfer", entries: [remoteEntry] });
  localDesired.current = "/another-directory";
  action("local", local, { kind: "reveal", path: localEntry.path });
  await Promise.resolve();
  assert.deepEqual(calls, [
    ["upload", [localEntry.path], remote.path],
    ["download", [remoteEntry.path], local.path],
  ]);
  assert.deepEqual(clipboard, [localEntry.path]);
  assert.deepEqual(revealed, [["reveal_local_entry", localEntry.path]]);
  assert.deepEqual(notices, ["无法在文件管理器中显示：Error: File has been removed"]);
});

test("删除混合选区时只有确认的文件夹会授权递归删除", async () => {
  const entries = [
    { kind: "directory", name: "资料 目录", path: "/srv/资料 目录" },
    { kind: "file", name: "notes", path: "/srv/notes" },
    { kind: "symlink", name: "link", path: "/srv/link" },
  ];
  const listing = { path: "/srv", entries };
  const calls: [string, string, boolean][] = [];
  const refreshes: string[] = [];
  const pane = component("./components/FileTransferView.tsx", "FileTransferView");
  const submit = runInNewContext(
    compile(
      `${declaration(pane, "currentListing")}\n${declaration(pane, "submitFileMutation")}\nsubmitFileMutation`,
    ),
    {
      alive: { current: true },
      latest: { current: { directoryRevision: 4 } },
      connectionRef: { current: { id: "remote-session", status: "connected" } },
      remoteRef: { current: listing },
      remoteDesired: { current: listing.path },
      mutationVisible: true,
      mutationRunning: { current: false },
      running: { current: null },
      setMutationBusy() {},
      setMutationError() {},
      setMutation() {},
      async invoke(command: string, args: { id: string; path: string; recursive: boolean }) {
        assert.equal(command, "delete_file_entry");
        calls.push([args.id, args.path, args.recursive]);
      },
      async readRemote(path: string) { refreshes.push(path); },
      notify: assert.fail,
    },
  );
  await submit({
    kind: "delete", side: "remote", entries, listing,
    connectionId: "remote-session", directoryRevision: 4,
  });
  assert.deepEqual(calls, [
    ["remote-session", "/srv/资料 目录", true],
    ["remote-session", "/srv/notes", false],
    ["remote-session", "/srv/link", false],
  ]);
  assert.deepEqual(refreshes, ["/srv"]);
});

test("本地路径只简化磁盘与 UNC 的显示，设备路径及原字符保持不变", () => {
  assert.equal(
    displayLocalFilePath(String.raw`\\?\C:\Users\ehehrun`),
    String.raw`C:\Users\ehehrun`,
  );
  assert.equal(
    displayLocalFilePath(String.raw`\\?\UNC\server\share\中文 文件`),
    String.raw`\\server\share\中文 文件`,
  );
  for (const path of [
    String.raw`\\?\Volume{1234}\data`,
    String.raw`\\?\GLOBALROOT\Device\HarddiskVolume1`,
    String.raw`\\.\COM3`,
    String.raw`C:\Users\ehehrun`,
    "/home/user/中文 文件",
  ])
    assert.equal(displayLocalFilePath(path), path);
});

test("实际路径栏提交保留未修改的原生路径，编辑后原样提交，远端路径不改写", () => {
  const source = ts.createSourceFile(
    "FileTransferView.tsx",
    readFileSync(
      new URL("./components/FileTransferView.tsx", import.meta.url),
      "utf8",
    ),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const pane = source.statements.find(
    (node) => ts.isFunctionDeclaration(node) && node.name?.text === "FilePane",
  );
  assert.ok(pane);
  const effects: ts.Node[] = [];
  const submits: ts.Node[] = [];
  function visit(node: ts.Node) {
    if (
      ts.isCallExpression(node) &&
      node.expression.getText(source) === "useEffect" &&
      node.arguments[0].getText(source).includes("setPath(")
    )
      effects.push(node.arguments[0]);
    if (
      ts.isJsxAttribute(node) &&
      node.name.getText(source) === "onSubmit" &&
      node.initializer !== undefined &&
      ts.isJsxExpression(node.initializer)
    )
      submits.push(node.initializer.expression!);
    ts.forEachChild(node, visit);
  }
  visit(pane);
  assert.equal(effects.length, 2);
  assert.equal(submits.length, 1);
  const compile = (node: ts.Node) =>
    ts.transpileModule(`(${node.getText(source)})`, {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
    }).outputText;
  for (const nativePath of [
    String.raw`\\?\C:\Users\ehehrun`,
    String.raw`\\?\UNC\server\share\中文 文件`,
    String.raw`\\?\C:\${"long-directory\\".repeat(30)}file. `,
  ]) {
    const navigated: string[] = [];
    const context = {
      listing: { path: nativePath },
      side: "local",
      path: "",
      query: "旧目录筛选",
      anchor: { current: "old" },
      available: true,
      busy: false,
      error: "",
      displayLocalFilePath,
      setPath(value: string) {
        context.path = value;
      },
      setQuery(value: string) {
        context.query = value;
      },
      onNavigate(value: string) {
        navigated.push(value);
      },
    };
    runInNewContext(compile(effects[0]), context)();
    assert.equal(context.path, displayLocalFilePath(nativePath));
    assert.equal(context.anchor.current, null);
    assert.equal(context.query, "");
    context.path = "invalid directory";
    context.error = "directory does not exist";
    runInNewContext(compile(effects[1]), context)();
    assert.equal(context.path, displayLocalFilePath(nativePath));
    const submit = runInNewContext(compile(submits[0]), context);
    submit({ preventDefault() {} });
    assert.deepEqual(navigated, [nativePath]);
    context.path = String.raw`D:\手动输入的目录`;
    submit({ preventDefault() {} });
    assert.equal(navigated[1], context.path);
    context.busy = true;
    submit({ preventDefault() {} });
    assert.equal(navigated.length, 2);
    context.side = "remote";
    context.listing.path = "/home/remote/中文 文件";
    runInNewContext(compile(effects[0]), context)();
    assert.equal(context.path, context.listing.path);
  }
});

const files: FileEntry[] = [
  { name: "z.txt", path: "/work/z.txt", kind: "file", size: 5, modified: null },
  {
    name: "uploads",
    path: "/work/uploads",
    kind: "directory",
    size: null,
    modified: null,
  },
  {
    name: "a '[]' file.txt",
    path: "/work/a '[]' file.txt",
    kind: "file",
    size: 8,
    modified: null,
  },
];

test("Shift 选择使用实际显示顺序，文件原始路径保持不变", () => {
  const visible = sortedFiles(files);
  assert.strictEqual(visible[0], files[1]);
  assert.deepEqual(
    [
      ...selectFilePaths(
        visible,
        new Set(),
        files[0].path,
        files[1].path,
        true,
        false,
      ),
    ],
    [files[1].path, files[2].path, files[0].path],
  );
  assert.equal(files[0].name, "z.txt");
});

test("修饰键选择可反选；范围追加不会丢失已有文件", () => {
  const selected = new Set([files[0].path, files[2].path]);
  assert.deepEqual(
    [...selectFilePaths(files, selected, files[0].path, null, false, true)],
    [files[2].path],
  );
  const visible = sortedFiles(files);
  const combined = selectFilePaths(
    visible,
    new Set([files[0].path]),
    files[2].path,
    files[1].path,
    true,
    true,
  );
  assert.equal(combined.size, 3);
});

test("目录切换后失效的范围锚点只选择当前文件", () => {
  assert.deepEqual(
    [
      ...selectFilePaths(
        files,
        new Set(["/old/file"]),
        files[2].path,
        "/old/file",
        true,
        false,
      ),
    ],
    [files[2].path],
  );
});

test("文件可按名称、大小、修改时间双向排序，缺失元数据在末尾", () => {
  const items: FileEntry[] = [
    { ...files[0], name: "file10", size: 10, modified: 12 },
    { ...files[1], modified: 30 },
    { ...files[2], name: "file2", size: 2, modified: 8 },
    { ...files[0], name: "tie", path: "/work/tie", size: 10, modified: null },
  ];
  const names = (entries: FileEntry[]) => entries.map((entry) => entry.name);
  assert.deepEqual(names(sortedFiles(items)), ["uploads", "file2", "file10", "tie"]);
  assert.deepEqual(names(sortedFiles(items, { key: "name", direction: "descending" })), [
    "uploads", "tie", "file10", "file2",
  ]);
  assert.deepEqual(names(sortedFiles(items, { key: "size", direction: "ascending" })), [
    "file2", "file10", "tie", "uploads",
  ]);
  assert.deepEqual(names(sortedFiles(items, { key: "size", direction: "descending" })), [
    "file10", "tie", "file2", "uploads",
  ]);
  assert.deepEqual(names(sortedFiles(items, { key: "modified", direction: "descending" })), [
    "uploads", "file10", "file2", "tie",
  ]);
  assert.deepEqual(names(items), ["file10", "uploads", "file2", "tie"]);
});

test("按文件名筛选时，隐藏项目退出选区和右键目标", () => {
  const pane = component("./components/FileTransferView.tsx", "FilePane");
  const listing = { path: "/work", parent: "/", entries: files };
  const state = {
    listing,
    orderedEntries: sortedFiles(files),
    selection: new Set([files[0].path, files[1].path]),
    anchor: { current: files[0].path as string | null },
    menu: { listing } as { listing: DirectoryListing } | null,
    query: "",
    setQuery(value: string) { state.query = value; },
    setMenu(menu: { listing: DirectoryListing } | null) { state.menu = menu; },
    onSelection(selection: Set<string>) { state.selection = selection; },
  };
  const search = runInNewContext(
    compile(`${declaration(pane, "changeSearch")}\nchangeSearch`),
    state,
  );
  search("UPLOAD");
  assert.equal(state.query, "UPLOAD");
  assert.equal(state.anchor.current, null);
  assert.equal(state.menu, null);
  assert.deepEqual([...state.selection], [files[1].path]);
});

test("拖放命中检查包含左上边界，排除右下边界与面板外部", () => {
  const bounds = { left: 500, right: 1000, top: 80, bottom: 700 };
  assert.equal(pointInPane({ x: 700, y: 300 }, bounds), true);
  assert.equal(pointInPane({ x: 500, y: 80 }, bounds), true);
  assert.equal(pointInPane({ x: 1000, y: 300 }, bounds), false);
  assert.equal(pointInPane({ x: 700, y: 700 }, bounds), false);
  assert.equal(pointInPane({ x: 499, y: 300 }, bounds), false);
});

test("系统文件拖放按平台换算落点，只上传到命中的远程目录", async () => {
  const view = component("./components/FileTransferView.tsx", "FileTransferView");
  const registration = view.statements.find((statement) =>
    ts.isExpressionStatement(statement) &&
    ts.isCallExpression(statement.expression) &&
    statement.expression.expression.getText() === "useEffect" &&
    statement.expression.arguments[0].getText().includes(".onDragDropEvent("),
  );
  assert.ok(registration && ts.isExpressionStatement(registration));
  assert.ok(ts.isCallExpression(registration.expression));
  const setup = registration.expression.arguments[0];
  for (const [platform, dpr, nativeScale] of [
    ["macos", 2, 1],
    ["linux", 2, 1],
    ["windows", 1.5, 1.5],
  ] as const) {
    const bounds = { left: 500, right: 1000, top: 80, bottom: 700 };
    const folder = { dataset: { directoryPath: "/remote/目标 folder" } };
    const queue = {};
    const remotePane = {
      getBoundingClientRect: () => bounds,
      contains: (element: unknown) => element === folder,
    };
    const latest = { current: { active: true, modalPending: false, notify: assert.fail } };
    const enqueued: [string, string[], string][] = [];
    let highlight: string | null = null;
    let unlistened = false;
    let receive!: (event: { payload: unknown }) => void;
    const dispose = runInNewContext(compile(`
      ${declaration(view, "destinationAt")}
      const dragCallbacks = { current: { destinationAt, enqueue } };
      (${setup.getText()})();
    `), {
      active: true,
      desktop: true,
      platform,
      window: { devicePixelRatio: dpr },
      latest,
      pointInPane,
      pointerDrag: { current: null },
      connectionRef: { current: { status: "connected" } },
      remotePane: { current: remotePane },
      remoteRef: { current: { path: "/remote" } },
      document: {
        elementFromPoint: (x: number, y: number) => {
          if (x === 750 && y === 300)
            return { closest: (selector: string) => selector === "[data-directory-path]" ? folder : null };
          if (x === 750 && y === 650)
            return { closest: (selector: string) => selector === ".ft-queue" ? queue : null };
          return null;
        },
      },
      enqueue: (direction: string, paths: string[], destination: string) =>
        enqueued.push([direction, paths, destination]),
      setDropTarget: (target: string | null) => { highlight = target; },
      getCurrentWebview: () => ({
        async onDragDropEvent(handler: typeof receive) {
          receive = handler;
          return () => { unlistened = true; };
        },
      }),
    });
    const paths = ["/local/资料 1.txt", "/local/子目录"];
    const overFolder = { x: 750 * nativeScale, y: 300 * nativeScale };
    receive({ payload: { type: "over", position: overFolder } });
    assert.equal(highlight, "remote", platform);
    receive({ payload: { type: "drop", position: overFolder, paths } });
    assert.equal(highlight, null);
    receive({ payload: { type: "drop", position: { x: 850 * nativeScale, y: overFolder.y }, paths } });
    receive({ payload: { type: "drop", position: { x: 250 * nativeScale, y: overFolder.y }, paths } });
    const overQueue = { x: overFolder.x, y: 650 * nativeScale };
    receive({ payload: { type: "over", position: overFolder } });
    receive({ payload: { type: "over", position: overQueue } });
    assert.equal(highlight, null, platform);
    receive({ payload: { type: "drop", position: overQueue, paths } });
    latest.current.modalPending = true;
    receive({ payload: { type: "drop", position: overFolder, paths } });
    await Promise.resolve();
    dispose();
    assert.equal(unlistened, true);
    latest.current.modalPending = false;
    receive({ payload: { type: "drop", position: overFolder, paths } });
    assert.deepEqual(enqueued, [
      ["upload", paths, "/remote/目标 folder"],
      ["upload", paths, "/remote"],
    ]);
  }
});
