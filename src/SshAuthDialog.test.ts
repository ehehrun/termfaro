import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { isOtpPrompt } from "./sshAuthPrompt.ts";

type Element = { type: string; props: Record<string, any> };
type Answer = (answer: string | null, useCredential: boolean) => Promise<void>;

const compiled = ts.transpileModule(
  readFileSync(new URL("./components/SshAuthDialog.tsx", import.meta.url), "utf8"),
  { compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.ReactJSX,
    target: ts.ScriptTarget.ES2022,
  } },
).outputText;

function deferred() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

function mount(onAnswer: Answer) {
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let mounted = true;
  let writesAfterUnmount = 0;
  let effects: (() => void)[] = [];
  let tree: Element;
  const hooks = {
    useId: () => "auth-title",
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = typeof initial === "function" ? initial() : initial;
      return [cells[slot], (value: any) => {
        if (!mounted) { writesAfterUnmount++; return; }
        const next = typeof value === "function" ? value(cells[slot]) : value;
        if (!Object.is(cells[slot], next)) { cells[slot] = next; dirty = true; }
      }];
    },
    useRef(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: initial };
      return cells[slot];
    },
    useEffect(effect: () => (() => void) | void, deps: unknown[]) {
      const slot = index++;
      const previous = cells[slot];
      if (previous === undefined || deps.some((value, i) => !Object.is(value, previous.deps[i]))) {
        cells[slot] = { deps, cleanup: previous?.cleanup };
        effects.push(() => {
          previous?.cleanup?.();
          cells[slot].cleanup = effect();
        });
      }
    },
    useLayoutEffect(effect: () => (() => void) | void, deps: unknown[]) {
      hooks.useEffect(effect, deps);
    },
  };
  const jsx = (type: string, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  runInNewContext(compiled, {
    exports: exported,
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "../I18nContext") return { useI18n: () => ({ t: (key: string) => key }) };
      if (name === "../sshAuthPrompt") return { isOtpPrompt };
      if (name === "./Modal") return { Modal: "Modal" };
      if (name.endsWith(".css")) return {};
      throw new Error("Unexpected import " + name);
    },
  });
  function render() {
    while (mounted && dirty) {
      dirty = false; index = 0; effects = [];
      tree = exported.SshAuthDialog({
        challenge: { promptId: "otp", prompt: "OTP Code:", kind: "secret", canUseCredential: false },
        hostName: "Example host",
        onAnswer,
      });
      for (const effect of effects) effect();
    }
  }
  function nodes(type: string) {
    const result: Element[] = [];
    const visit = (node: any) => {
      if (Array.isArray(node)) node.forEach(visit);
      else if (node && typeof node === "object" && "props" in node) {
        if (node.type === type) result.push(node);
        visit(node.props.children);
      }
    };
    visit(tree);
    return result;
  }
  function text(node: any): string {
    if (Array.isArray(node)) return node.map(text).join("");
    if (node && typeof node === "object") return text(node.props.children);
    return node === undefined || node === null || typeof node === "boolean" ? "" : String(node);
  }
  async function settle() {
    for (let i = 0; i < 12; i++) { await Promise.resolve(); render(); }
  }
  render();
  return {
    nodes, settle,
    cancel: () => nodes("button")[0].props.onClick(),
    submit: () => nodes("form")[0].props.onSubmit({ preventDefault() {} }),
    close: () => nodes("Modal")[0].props.onClose(),
    fill(value: string) { nodes("input")[0].props.onChange({ target: { value } }); render(); },
    text: () => text(tree),
    unmount() {
      mounted = false;
      for (const cell of cells) cell?.cleanup?.();
    },
    isMounted: () => mounted,
    writesAfterUnmount: () => writesAfterUnmount,
  };
}

test("失效认证报错之后仍能取消，父层关闭弹窗后不再更新组件状态", async () => {
  const calls: [string | null, boolean][] = [];
  const app = mount(async (answer, useCredential) => {
    calls.push([answer, useCredential]);
    if (answer !== null) throw new Error("SSH 认证问题已结束或不匹配。");
    app.unmount();
  });
  app.fill("Ab1  ");
  app.submit(); await app.settle();
  assert.match(app.text(), /SSH 认证问题已结束或不匹配/);
  assert.equal(app.nodes("button")[0].props.disabled, false);
  app.cancel(); await app.settle();
  assert.deepEqual(calls, [["Ab1  ", false], [null, false]]);
  assert.equal(app.isMounted(), false);
  assert.equal(app.writesAfterUnmount(), 0);
});

test("同一渲染中的重复取消及关闭手势只发起一次取消", async () => {
  const pending = deferred();
  const calls: [string | null, boolean][] = [];
  const app = mount(async (answer, useCredential) => {
    calls.push([answer, useCredential]);
    await pending.promise;
  });
  const cancel = app.nodes("button")[0].props.onClick;
  const close = app.nodes("Modal")[0].props.onClose;
  cancel(); cancel(); close();
  assert.deepEqual(calls, [[null, false]]);
  await app.settle();
  assert.equal(app.nodes("Modal")[0].props.preventClose, true);
  assert.equal(app.nodes("button").every((node) => node.props.disabled), true);
  pending.resolve(); await app.settle();
  assert.equal(app.nodes("button")[0].props.disabled, false);
  app.unmount();
});

test("真实关闭失败显示原始错误并允许重试，不冒充已关闭", async () => {
  let calls = 0;
  const app = mount(async (answer) => {
    assert.equal(answer, null);
    if (++calls === 1) throw new Error("Could not terminate SSH process");
    app.unmount();
  });
  app.cancel(); await app.settle();
  assert.equal(app.isMounted(), true);
  assert.match(app.text(), /Could not terminate SSH process/);
  assert.equal(app.nodes("button")[0].props.disabled, false);
  app.close(); await app.settle();
  assert.equal(calls, 2);
  assert.equal(app.isMounted(), false);
  assert.equal(app.writesAfterUnmount(), 0);
});

test("认证答复完成或失败时，已经卸载的弹窗不再写入状态", async () => {
  for (const failed of [false, true]) {
    const pending = deferred();
    const app = mount(() => pending.promise);
    app.fill("OtpRawValue"); app.submit(); await app.settle();
    app.unmount();
    if (failed) pending.reject(new Error("Connection already exited")); else pending.resolve();
    await app.settle();
    assert.equal(app.writesAfterUnmount(), 0, String(failed));
  }
});
