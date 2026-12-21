import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import * as helpers from "./healthScan.ts";
import {
  emptyWorkspace,
  newHost,
  type HealthScanEvent,
  type HealthScanRun,
  type Workspace,
} from "./types.ts";

type Element = { type: string; props: Record<string, any> };
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((accept) => {
    resolve = accept;
  });
  return { promise, resolve };
}
const task = {
  ...helpers.newHealthScanTask("Scan", ["host"]),
  id: "task",
  name: "Scan",
};
function initialRun(): HealthScanRun {
  return {
    id: "run",
    taskId: "task",
    taskName: "Scan",
    startedAt: 100,
    endedAt: null,
    status: "running",
    hosts: [
      {
        hostId: "host",
        name: "Host",
        hostname: "example.test",
        port: 22,
        credentialName: "Credential",
        startedAt: null,
        endedAt: null,
        status: "queued",
        checks: [],
        docker: [],
        error: null,
      },
    ],
  };
}

// Run the real component handlers without a browser. Only React hooks, child
// rendering and the native boundary are controlled; state transitions stay real.
function mount(
  invoke: (command: string, args: any) => Promise<any>,
  workspace: Workspace = {
    ...emptyWorkspace,
    hosts: [{ ...newHost(), id: "host" }],
    healthScans: [task],
  },
) {
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const same = (a: unknown[] | undefined, b: unknown[]) =>
    a !== undefined &&
    a.length === b.length &&
    a.every((value, i) => Object.is(value, b[i]));
  const hooks = {
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells))
        cells[slot] = typeof initial === "function" ? initial() : initial;
      return [
        cells[slot],
        (value: any) => {
          const next = typeof value === "function" ? value(cells[slot]) : value;
          if (!Object.is(cells[slot], next)) {
            cells[slot] = next;
            dirty = true;
          }
        },
      ];
    },
    useRef(value: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: value };
      return cells[slot];
    },
    useMemo(factory: () => unknown, deps: unknown[]) {
      const slot = index++;
      if (!(slot in cells) || !same(cells[slot].deps, deps))
        cells[slot] = { deps, value: factory() };
      return cells[slot].value;
    },
    useLayoutEffect(effect: () => any, deps: unknown[]) {
      const slot = index++;
      if (!(slot in cells) || !same(cells[slot].deps, deps)) {
        const old = cells[slot];
        effects.push(() => {
          old?.cleanup?.();
          cells[slot] = { deps, cleanup: effect() };
        });
      }
    },
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const source = ts.transpileModule(
    readFileSync(
      new URL("./components/HealthScansView.tsx", import.meta.url),
      "utf8",
    ),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        jsx: ts.JsxEmit.ReactJSX,
        target: ts.ScriptTarget.ES2022,
      },
    },
  ).outputText;
  const exported: any = {};
  const errors: string[] = [];
  const notices: string[] = [];
  const saved: Workspace[] = [];
  class Channel {
    onmessage: ((event: HealthScanEvent) => void) | null = null;
  }
  runInNewContext(source, {
    exports: exported,
    Intl,
    Map,
    Set,
    crypto,
    structuredClone,
    require: (name: string) => {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "@tauri-apps/api/core") return { invoke, Channel };
      if (name === "lucide-react")
        return new Proxy({}, { get: (_, key) => String(key) });
      if (name === "../I18nContext")
        return { useI18n: () => ({ t: (key: string) => key, language: "en" }) };
      if (name === "../healthScan") return helpers;
      if (name.endsWith(".css")) return {};
      return { [name.split("/").at(-1)!]: name.split("/").at(-1) };
    },
  });
  const props = {
    workspace,
    active: true,
    desktop: true,
    directoryRevision: 0,
    onSave: async (value: Workspace) => {
      saved.push(value);
    },
    onError: (value: string) => errors.push(value),
    onNotice: (value: string) => notices.push(value),
  };
  function render() {
    let steps = 0;
    while (dirty) {
      assert.ok(++steps < 30, "render loop");
      dirty = false;
      index = 0;
      effects = [];
      tree = exported.HealthScansView(props);
      for (const effect of effects) effect();
    }
  }
  render();
  function all(type?: string): Element[] {
    const result: Element[] = [];
    function visit(node: any) {
      if (Array.isArray(node)) {
        node.forEach(visit);
        return;
      }
      if (node && typeof node === "object" && "props" in node) {
        if (type === undefined || node.type === type) result.push(node);
        visit(node.props.children);
      }
    }
    visit(tree);
    return result;
  }
  function text(node: any): string {
    return Array.isArray(node)
      ? node.map(text).join("")
      : node && typeof node === "object"
        ? text(node.props?.children)
        : node === undefined || node === null
          ? ""
          : String(node);
  }
  return {
    props,
    errors,
    notices,
    saved,
    render,
    update(changes: Partial<typeof props>) {
      Object.assign(props, changes);
      dirty = true;
      render();
    },
    all,
    text: () => text(tree),
    async settle() {
      for (let i = 0; i < 12; i++) {
        await Promise.resolve();
        render();
      }
    },
    button(label: string) {
      const found = all("button").find((node) => text(node).includes(label));
      assert.ok(found, `missing button ${label}`);
      return found;
    },
    unmount() {
      for (const cell of cells)
        if (cell && typeof cell.cleanup === "function") cell.cleanup();
    },
  };
}

test("真实扫描入口合并早到事件，持久化错误在刷新后保留，部分未知不显示全绿", async () => {
  const start = deferred<HealthScanRun>();
  const run = initialRun();
  const completed = {
    ...run,
    status: "completed" as const,
    endedAt: 150,
    hosts: [
      {
        ...run.hosts[0],
        status: "completed" as const,
        checks: [
          {
            kind: "disk" as const,
            name: "/",
            status: "normal" as const,
            value: 60,
            unit: "%",
            detail: "known",
          },
          {
            kind: "disk" as const,
            name: "/data",
            status: "unknown" as const,
            value: null,
            unit: "%",
            detail: "denied",
          },
        ],
      },
    ],
  };
  const harness = mount(async (command, args) => {
    if (command === "get_data_directory") return { directory: "/store" };
    if (command === "list_health_scan_history") return [];
    if (command === "start_health_scan") {
      args.onEvent.onmessage({
        type: "host",
        runId: run.id,
        result: completed.hosts[0],
      });
      args.onEvent.onmessage({
        type: "error",
        runId: run.id,
        message: "history disk full",
      });
      args.onEvent.onmessage({ type: "finished", run: completed });
      return start.promise;
    }
    throw Error(command);
  });
  await harness.settle();
  const pending = harness.button("立即扫描").props.onClick();
  await harness.settle();
  const taskChoice = harness
    .all("ChoiceField")
    .find((node) => node.props.label === "扫描任务")!;
  assert.equal(taskChoice.props.disabled, true);
  start.resolve(run);
  await pending;
  await harness.settle();
  assert.match(harness.text(), /60.0% · 未完成/);
  assert.ok(
    harness
      .all("span")
      .some(
        (node) =>
          node.props.className === "health-scan-status unknown" &&
          String(node.props.children).includes("60.0"),
      ),
  );
  assert.deepEqual(harness.errors, ["history disk full"]);
  const refresh = harness
    .all("button")
    .find((node) => node.props["aria-label"] === "刷新")!;
  refresh.props.onClick();
  await harness.settle();
  assert.match(harness.text(), /history disk full/);
  assert.match(harness.text(), /60.0% · 未完成/);
});

test("真实验证回执保留后续问题，超时状态清掉旧弹窗，离页不抢焦点", async () => {
  let channel: any;
  const answer = deferred<void>();
  const run = initialRun();
  const harness = mount(async (command, args) => {
    if (command === "get_data_directory") return { directory: "/store" };
    if (command === "list_health_scan_history") return [];
    if (command === "start_health_scan") {
      channel = args.onEvent;
      return run;
    }
    if (command === "answer_health_scan_auth") return answer.promise;
    if (command === "cancel_health_scan") return;
    throw Error(command);
  });
  await harness.settle();
  harness.button("立即扫描").props.onClick();
  await harness.settle();
  const auth = (id: string) => ({
    type: "auth",
    runId: run.id,
    hostId: "host",
    promptId: id,
    prompt: "OTP",
    kind: "secret",
    error: null,
  });
  channel.onmessage(auth("first"));
  await harness.settle();
  const first = harness.all("SshAuthDialog")[0];
  assert.ok(first);
  const pending = first.props.onAnswer("123456");
  channel.onmessage(auth("second"));
  await harness.settle();
  answer.resolve();
  await pending;
  await harness.settle();
  assert.equal(
    harness.all("SshAuthDialog")[0].props.challenge.promptId,
    "second",
  );
  channel.onmessage({
    type: "host",
    runId: run.id,
    result: { ...run.hosts[0], status: "failed", error: "timeout" },
  });
  await harness.settle();
  assert.equal(harness.all("SshAuthDialog").length, 0);
  harness.update({ active: false });
  channel.onmessage(auth("background"));
  await harness.settle();
  assert.equal(harness.all("SshAuthDialog").length, 0);
  assert.equal(harness.notices.length, 1);
});

test("卸载取消准确运行，迟到启动回执也会取消，旧目录事件不能更新页面", async () => {
  const reply = deferred<HealthScanRun>();
  const cancelled: string[] = [];
  let channel: any;
  const harness = mount(async (command, args) => {
    if (command === "get_data_directory") return { directory: "/old-store" };
    if (command === "list_health_scan_history") return [];
    if (command === "start_health_scan") {
      channel = args.onEvent;
      return reply.promise;
    }
    if (command === "cancel_health_scan") {
      cancelled.push(args.runId);
      return;
    }
    throw Error(command);
  });
  await harness.settle();
  harness.button("立即扫描").props.onClick();
  await harness.settle();
  harness.unmount();
  reply.resolve(initialRun());
  await harness.settle();
  assert.deepEqual(cancelled, ["run"]);
  channel.onmessage({ type: "error", runId: "run", message: "old directory" });
  await harness.settle();
  assert.deepEqual(harness.errors, []);
  assert.doesNotMatch(harness.text(), /old directory/);
});

test("已开始的扫描离页继续，组件卸载取消当前运行", async () => {
  const cancelled: string[] = [];
  const harness = mount(async (command, args) => {
    if (command === "get_data_directory") return { directory: "/store" };
    if (command === "list_health_scan_history") return [];
    if (command === "start_health_scan") return initialRun();
    if (command === "cancel_health_scan") {
      cancelled.push(args.runId);
      return;
    }
    throw Error(command);
  });
  await harness.settle();
  harness.button("立即扫描").props.onClick();
  await harness.settle();
  harness.update({ active: false });
  await harness.settle();
  assert.deepEqual(cancelled, []);
  harness.unmount();
  await harness.settle();
  assert.deepEqual(cancelled, ["run"]);
});

test("保存扫描任务使用最新工作区，避免覆盖同时更新的主机信息", async () => {
  const harness = mount(async (command) => {
    if (command === "get_data_directory") return { directory: "/store" };
    if (command === "list_health_scan_history") return [];
    throw Error(command);
  });
  await harness.settle();
  harness.button("新建任务").props.onClick();
  await harness.settle();
  const editor = harness.all("HealthScanEditor")[0];
  assert.ok(editor);
  const hosts = [{ ...harness.props.workspace.hosts[0], lastUsedAt: 99 }];
  harness.update({ workspace: { ...harness.props.workspace, hosts } });
  const draft = { ...editor.props.task, name: "New scan" };
  await harness.all("HealthScanEditor")[0].props.onSave(draft);
  assert.equal(harness.saved[0].hosts, hosts);
  assert.equal(harness.saved[0].healthScans![1], draft);
});

test("编辑期间任务被删除时拒绝复活旧任务，保留错误交给编辑器展示", async () => {
  const harness = mount(async (command) => {
    if (command === "get_data_directory") return { directory: "/store" };
    if (command === "list_health_scan_history") return [];
    throw Error(command);
  });
  await harness.settle();
  harness
    .all("button")
    .find((node) => node.props["aria-label"] === "编辑扫描任务")!
    .props.onClick();
  await harness.settle();
  harness.update({
    workspace: { ...harness.props.workspace, healthScans: [] },
  });
  await assert.rejects(
    harness.all("HealthScanEditor")[0].props.onSave(task),
    /扫描任务已被删除/,
  );
  assert.deepEqual(harness.saved, []);
});
