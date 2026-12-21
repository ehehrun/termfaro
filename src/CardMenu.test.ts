import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { placeAnchoredMenu } from "./menuPlacement.ts";

function mount(role = "menuitem") {
  const document = { activeElement: null as any };
  class Node {
    parent: Node | null = null;
    contains(node: Node | null): boolean {
      return node !== null && (node === this || this.contains(node.parent));
    }
  }
  const trigger = Object.assign(new Node(), {
    isConnected: true,
    rect: {
      top: 350,
      bottom: 374,
      left: 366,
      right: 390,
      width: 24,
      height: 24,
    },
    focusCalls: 0,
    focus(options: unknown) {
      assert.deepEqual({ ...(options as object) }, { preventScroll: true });
      this.focusCalls++;
      document.activeElement = this;
    },
    getBoundingClientRect() {
      return this.rect;
    },
  });
  const menu: any = Object.assign(new Node(), {
    top: 0,
    scrollTop: 0,
    scrollHeight: 148,
    offsetHeight: 150,
    clientHeight: 148,
    clientTop: 1,
    getBoundingClientRect() {
      return { top: this.top, width: 220, height: this.offsetHeight };
    },
    querySelector(selector: string) {
      return this.querySelectorAll(selector)[0] ?? null;
    },
    querySelectorAll(selector: string) {
      return selector.includes(`[role="${role}"]`) ? items : [];
    },
    focus() {
      document.activeElement = this;
    },
  });
  const items: any[] = [0, 1, 2].map((index) =>
    Object.assign(new Node(), {
      parent: menu,
      getBoundingClientRect() {
        const top = menu.top + 5 + index * 30 - menu.scrollTop;
        return { top, bottom: top + 30 };
      },
      focus(options: unknown) {
        assert.deepEqual({ ...(options as object) }, { preventScroll: true });
        document.activeElement = this;
      },
    }),
  );
  const listeners = new Map<string, Set<(event: any) => void>>();
  const window = {
    innerWidth: 400,
    innerHeight: 400,
    addEventListener(name: string, handler: (event: any) => void) {
      if (!listeners.has(name)) listeners.set(name, new Set());
      listeners.get(name)!.add(handler);
    },
    removeEventListener(name: string, handler: (event: any) => void) {
      listeners.get(name)!.delete(handler);
    },
  };
  let observer!: { callback(): void; disconnected: boolean };
  class ResizeObserver {
    disconnected = false;
    callback: () => void;
    constructor(callback: () => void) {
      this.callback = callback;
      observer = this;
    }
    observe(element: unknown) {
      assert.equal(element, menu);
    }
    disconnect() {
      this.disconnected = true;
    }
  }
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let effects: (() => void)[] = [];
  let tree: any;
  let closed = 0;
  const props = {
    anchor: { current: trigger },
    id: "menu",
    label: "Host actions",
    onClose: () => {
      closed++;
    },
    children: [],
  };
  const hooks = {
    useRef(value: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = { current: value };
      return cells[slot];
    },
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = initial;
      return [
        cells[slot],
        (value: any) => {
          const next = typeof value === "function" ? value(cells[slot]) : value;
          if (next !== cells[slot]) {
            cells[slot] = next;
            dirty = true;
          }
        },
      ];
    },
    useLayoutEffect(effect: () => any, deps: unknown[]) {
      const slot = index++;
      const old = cells[slot];
      if (old === undefined || deps.some((value, i) => value !== old.deps[i]))
        effects.push(() => {
          old?.cleanup?.();
          cells[slot] = { deps, cleanup: effect() };
        });
    },
  };
  const jsx = (type: unknown, props: any) => ({ type, props });
  const exported: any = {};
  const source = ts.transpileModule(
    readFileSync(new URL("./components/CardMenu.tsx", import.meta.url), "utf8"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        jsx: ts.JsxEmit.ReactJSX,
        target: ts.ScriptTarget.ES2022,
      },
    },
  ).outputText;
  runInNewContext(source, {
    exports: exported,
    window,
    document,
    Node,
    ResizeObserver,
    require: (name: string) =>
      name === "react"
        ? hooks
        : name === "react/jsx-runtime"
          ? { jsx, jsxs: jsx }
          : { placeAnchoredMenu },
  });
  function render() {
    let passes = 0;
    while (dirty) {
      assert.ok(++passes < 10);
      dirty = false;
      index = 0;
      effects = [];
      tree = exported.CardMenu(props);
      const element = tree.props.children[1];
      element.props.ref.current = menu;
      menu.top = element.props.style.top;
      for (const effect of effects) effect();
    }
  }
  render();
  return {
    document,
    trigger,
    menu,
    items,
    window,
    observer,
    listeners,
    get closed() {
      return closed;
    },
    get popup() {
      return tree.props.children[1];
    },
    get backdrop() {
      return tree.props.children[0];
    },
    fire(name: string, event: any = {}) {
      for (const handler of listeners.get(name) ?? []) handler(event);
      render();
    },
    unmount() {
      for (const cell of cells)
        if (cell && typeof cell.cleanup === "function") cell.cleanup();
    },
  };
}

function key(harness: ReturnType<typeof mount>, value: string) {
  harness.popup.props.onKeyDown({
    key: value,
    nativeEvent: {},
    currentTarget: harness.menu,
    preventDefault() {},
    stopPropagation() {},
  });
}

test("real card-menu lifecycle places before focusing, repositions and cleans open-only listeners", () => {
  const h = mount();
  assert.equal(h.popup.props.style.top, 195);
  assert.equal(h.document.activeElement, h.items[0]);
  h.window.innerHeight = 300;
  h.trigger.rect.top = 240;
  h.trigger.rect.bottom = 264;
  h.fire("resize");
  assert.equal(h.popup.props.style.top, 85);
  h.fire("scroll", { target: h.items[0] });
  assert.equal(h.closed, 0);
  h.fire("scroll", { target: null });
  assert.equal(h.closed, 1);
  h.unmount();
  assert.ok([...h.listeners.values()].every((entries) => entries.size === 0));
  assert.equal(h.observer.disconnected, true);
  assert.equal(h.trigger.focusCalls, 0);
});

test("keyboard navigation scrolls only the menu, and Escape restores its original trigger", () => {
  const h = mount();
  h.menu.clientHeight = 50;
  h.menu.offsetHeight = 52;
  key(h, "End");
  assert.equal(h.document.activeElement, h.items[2]);
  assert.equal(h.menu.scrollTop, 44);
  key(h, "Home");
  assert.equal(h.document.activeElement, h.items[0]);
  assert.equal(h.menu.scrollTop, 4);
  key(h, "Escape");
  assert.equal(h.closed, 1);
  h.unmount();
  assert.equal(h.trigger.focusCalls, 1);
});

test("radio menu items receive initial focus and support arrow navigation", () => {
  const h = mount("menuitemradio");
  assert.equal(h.document.activeElement, h.items[0]);
  key(h, "ArrowDown");
  assert.equal(h.document.activeElement, h.items[1]);
  h.unmount();
});

test("outside dismissal and blur never restore focus over a new target", () => {
  for (const outside of [true, false]) {
    const h = mount();
    const target = {};
    h.document.activeElement = target;
    if (outside) h.backdrop.props.onClick();
    else h.fire("blur");
    assert.equal(h.closed, 1);
    h.unmount();
    assert.equal(h.document.activeElement, target);
    assert.equal(h.trigger.focusCalls, 0);
  }
});
