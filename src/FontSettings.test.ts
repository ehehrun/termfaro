import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import type { FontInfo, FontSelection, ImportedFont } from "./fonts.ts";

type Element = { type: any; props: Record<string, any> };
const compiled = ts.transpileModule(
  readFileSync(
    new URL("./components/FontSettings.tsx", import.meta.url),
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

// Keep the real picker and import handlers, controlling only hooks and the native boundary.
function mount(
  subject: "FontSelector" | "FontSettings",
  props: Record<string, any>,
  invoke: (command: string) => Promise<unknown> = async () => [],
) {
  const cells: any[] = [];
  let index = 0;
  let dirty = true;
  let effects: (() => void)[] = [];
  let tree: Element;
  const hooks = {
    useId: () => "font-test",
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = initial;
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
      if (!(slot in cells))
        cells[slot] = {
          current:
            value === null
              ? { contains: () => false, querySelector: () => null, focus() {} }
              : value,
        };
      return cells[slot];
    },
    useEffect(effect: () => any, deps: unknown[]) {
      const slot = index++;
      const old = cells[slot];
      if (
        old === undefined ||
        old.deps.length !== deps.length ||
        !old.deps.every((value: unknown, i: number) =>
          Object.is(value, deps[i]),
        )
      )
        effects.push(() => {
          old?.cleanup?.();
          cells[slot] = { deps, cleanup: effect() };
        });
    },
  };
  const jsx = (type: any, props: Record<string, any>) => ({ type, props });
  const exported: any = {};
  runInNewContext(`${compiled}\nexports.FontSelector = FontSelector;`, {
    exports: exported,
    document: { addEventListener() {}, removeEventListener() {} },
    require: (name: string) => {
      if (name === "react") return hooks;
      if (name === "react/jsx-runtime") return { jsx, jsxs: jsx };
      if (name === "../I18nContext")
        return {
          useI18n: () => ({
            t: (key: string, values: Record<string, string> = {}) =>
              key.replace(/\{(\w+)\}/g, (_, key: string) => values[key]),
          }),
        };
      if (name === "@tauri-apps/api/core") return { invoke };
      if (name === "../fonts")
        return { fontFamily: () => "fixture font family" };
      if (name === "lucide-react")
        return new Proxy({}, { get: (_, key) => String(key) });
      if (name.endsWith(".css")) return {};
      throw new Error(`Unexpected import ${name}`);
    },
  });
  function render() {
    let count = 0;
    while (dirty) {
      assert.ok(++count < 30, "render loop");
      dirty = false;
      index = 0;
      effects = [];
      tree = exported[subject](props);
      for (const effect of effects) effect();
    }
  }
  function all(): Element[] {
    const found: Element[] = [];
    function visit(node: any) {
      if (Array.isArray(node)) node.forEach(visit);
      else if (node && typeof node === "object" && "props" in node) {
        found.push(node);
        visit(node.props.children);
      }
    }
    visit(tree);
    return found;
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
    render,
    all,
    text: () => text(tree),
    input: () => all().find((node) => node.props.role === "combobox")!,
    options: () =>
      all()
        .filter((node) => node.props.role === "option")
        .map((node) => ({ ...node, text: text(node) })),
    async settle() {
      for (let i = 0; i < 12; i++) {
        await Promise.resolve();
        render();
      }
    },
    import() {
      all()
        .find((node) => node.type === "button" && text(node) === "导入字体")!
        .props.onClick();
    },
  };
}

const system: FontInfo[] = [
  { family: "CJK proportional", cjk: true, monospace: false },
  { family: "Latin Mono #1", cjk: false, monospace: true },
  { family: "CJK Mono", cjk: true, monospace: true },
  { family: "Latin proportional", cjk: false, monospace: false },
];
const imported: ImportedFont[] = system.map((font, index) => ({
  ...font,
  family: `Imported ${font.family}`,
  id: `font-${index}`,
  path: `/fixture/font-${index}.ttf`,
}));
function picker(app: boolean, selection?: FontSelection) {
  const selected: (FontSelection | undefined)[] = [];
  const view = mount("FontSelector", {
    app,
    fonts: system,
    importedFonts: imported,
    selection,
    disabled: false,
    loading: false,
    onChange: (font: FontSelection | undefined) => selected.push(font),
  });
  view.input().props.onClick();
  view.render();
  return { ...view, selected };
}

test("应用列表按字符样本筛选，终端只保留等宽并允许 Latin 字体", () => {
  const app = picker(true);
  assert.deepEqual(
    app.options().map((option) => option.text),
    [
      "系统默认",
      "CJK proportional",
      "CJK Mono等宽",
      "Imported CJK proportional",
      "Imported CJK Mono等宽",
    ],
  );
  const terminal = picker(false);
  assert.deepEqual(
    terminal.options().map((option) => option.text),
    [
      "系统默认",
      "Latin Mono #1等宽",
      "CJK Mono等宽",
      "Imported Latin Mono #1等宽",
      "Imported CJK Mono等宽",
    ],
  );
  terminal.options()[1].props.onClick();
  terminal.render();
  assert.deepEqual(JSON.parse(JSON.stringify(terminal.selected)), [
    { kind: "system", family: "Latin Mono #1" },
  ]);
  assert.equal(terminal.options().length, 0);
});

test("旧非等宽终端和系统别名保留选择，标签不推断字体不可用", () => {
  const proportional = picker(false, {
    kind: "system",
    family: system[0].family,
  });
  assert.equal(proportional.input().props.value, "");
  proportional.input().props.onKeyDown({
    key: "Escape",
    nativeEvent: {},
    preventDefault() {},
    stopPropagation() {},
  });
  proportional.render();
  assert.equal(proportional.input().props.value, "CJK proportional（非等宽）");
  assert.deepEqual(proportional.selected, []);
  const alias = picker(false, { kind: "system", family: "旧系统别名" });
  alias.input().props.onKeyDown({
    key: "Escape",
    nativeEvent: {},
    preventDefault() {},
    stopPropagation() {},
  });
  alias.render();
  assert.equal(alias.input().props.value, "旧系统别名（不在当前字体列表中）");
  assert.deepEqual(alias.selected, []);
});

test("实际候选为空时仍保留系统默认，并明确显示无匹配字体", () => {
  const view = mount("FontSelector", {
    app: false,
    fonts: [system[0]],
    importedFonts: [imported[0]],
    selection: undefined,
    disabled: false,
    loading: false,
    onChange() {
      assert.fail("opening an empty list must not change a font");
    },
  });
  view.input().props.onClick();
  view.render();
  assert.deepEqual(
    view.options().map((option) => option.text),
    ["系统默认"],
  );
  assert.ok(view.text().includes("没有符合条件的字体"));
});

test("导入状态正确区分应用、终端、两用与不可选，且保留原字体对象", async () => {
  const expected = [
    "已导入 Imported CJK proportional，可用作应用字体。",
    "已导入 Imported Latin Mono #1，可用作终端字体，缺字由系统补齐。",
    "已导入 Imported CJK Mono，可在下方选择应用或终端字体。",
    "Imported Latin proportional 已导入，但不符合应用或终端字体条件，未加入可选列表。",
  ];
  for (const [index, font] of imported.entries()) {
    const view = mount(
      "FontSettings",
      {
        desktop: true,
        busy: false,
        restoreError: "",
        onRetry: async () => {},
        onChange() {
          assert.fail("import must not automatically select a font");
        },
      },
      async (command) => (command === "import_font" ? font : []),
    );
    await view.settle();
    view.import();
    await view.settle();
    assert.ok(view.text().includes(expected[index]), view.text());
    const selectors = view
      .all()
      .filter((node) => node.type.name === "FontSelector");
    assert.equal(selectors.length, 2);
    assert.equal(selectors[0].props.importedFonts[0], font);
    assert.equal(selectors[1].props.importedFonts[0], font);
  }
});
