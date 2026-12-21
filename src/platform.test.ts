import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import ts from "typescript";
import { loadEnv } from "vite";
import viteConfig from "../vite.config.ts";
import { detectPlatform, usesMetaKey, type Platform } from "./platform.ts";

const macBrowser = {
  platform: "MacIntel",
  userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
  maxTouchPoints: 0,
};
const targets: [string, Platform][] = [
  ["darwin", "macos"],
  ["windows", "windows"],
  ["linux", "linux"],
  ["ios", "ios"],
  ["android", "android"],
  ["androideabi", "android"],
];

test("原生平台遵循 Tauri target，移动平台不会被浏览器标识误判为桌面", () => {
  for (const [target, expected] of targets) {
    assert.equal(detectPlatform(target, true, macBrowser), expected);
    assert.equal(detectPlatform(target, false, macBrowser), expected);
  }
  assert.throws(() => detectPlatform(undefined, true, macBrowser), /missing/);
  for (const target of ["", "win32", "freebsd", "future-platform"])
    assert.throws(
      () => detectPlatform(target, true, macBrowser),
      /Unsupported Tauri platform/,
    );
});

test("只有浏览器预览按设备信息识别平台，区分 iPadOS 和 Android", () => {
  assert.equal(detectPlatform(undefined, false, macBrowser), "macos");
  assert.equal(
    detectPlatform(undefined, false, { ...macBrowser, maxTouchPoints: 5 }),
    "ios",
  );
  for (const platform of ["iPhone", "iPad", "iPod"])
    assert.equal(
      detectPlatform(undefined, false, { ...macBrowser, platform }),
      "ios",
    );
  assert.equal(
    detectPlatform(undefined, false, {
      platform: "Linux armv8l",
      userAgent: "Mozilla/5.0 (Linux; Android 15; Pixel)",
      maxTouchPoints: 5,
    }),
    "android",
  );
  assert.equal(
    detectPlatform(undefined, false, { ...macBrowser, platform: "Win32" }),
    "windows",
  );
  assert.equal(
    detectPlatform(undefined, false, {
      ...macBrowser,
      platform: "Linux x86_64",
    }),
    "linux",
  );
  assert.equal(
    detectPlatform(undefined, false, {
      ...macBrowser,
      platform: "Unlisted OS",
    }),
    "unknown",
  );
  for (const platform of ["macos", "ios"] as const)
    assert.equal(usesMetaKey(platform), true);
  for (const platform of ["windows", "linux", "android", "unknown"] as const)
    assert.equal(usesMetaKey(platform), false);
});

function platformInitialization(file: string, names: string[]): string {
  const source = ts.createSourceFile(
    file,
    readFileSync(new URL(file, import.meta.url), "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const declarations = new Map<string, ts.Expression>();
  function visit(node: ts.Node) {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      names.includes(node.name.text) &&
      node.initializer !== undefined
    ) {
      assert.equal(declarations.has(node.name.text), false);
      declarations.set(node.name.text, node.initializer);
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  const script = names
    .map((name) => {
      const expression = declarations.get(name);
      assert.ok(expression, `Missing ${name} in ${file}`);
      return `const ${name} = ${expression.getText(source)};`;
    })
    .join("\n");
  assert.ok(script.includes("import.meta.env.TAURI_ENV_PLATFORM"));
  return ts.transpileModule(
    `(() => { ${script.replaceAll("import.meta.env.TAURI_ENV_PLATFORM", "target")} return { ${names.join(", ")} }; })()`,
    { compilerOptions: { target: ts.ScriptTarget.ES2022 } },
  ).outputText;
}

test("实际 Vite 环境和应用初始化读取构建 target，iOS 不获得 macOS 窗控或桌面入口", () => {
  const app = platformInitialization("./App.tsx", [
    "platform",
    "desktop",
    "isMac",
    "metaKey",
    "commandKey",
  ]);
  const terminal = platformInitialization("./components/TerminalPane.tsx", [
    "platform",
    "windows",
    "mac",
  ]);
  const original = process.env.TAURI_ENV_PLATFORM;
  try {
    for (const [target, expected] of targets) {
      process.env.TAURI_ENV_PLATFORM = target;
      const env = loadEnv("production", process.cwd(), viteConfig.envPrefix);
      const context = {
        detectPlatform,
        usesMetaKey,
        isTauri: () => true,
        navigator: macBrowser,
        target: env.TAURI_ENV_PLATFORM,
      };
      const evaluate = (source: string) => vm.runInNewContext(source, context);
      const actualApp = evaluate(app);
      assert.equal(actualApp.platform, expected);
      assert.equal(actualApp.isMac, expected === "macos");
      assert.equal(
        actualApp.desktop,
        ["macos", "windows", "linux"].includes(expected),
      );
      assert.equal(
        actualApp.metaKey,
        expected === "macos" || expected === "ios",
      );
      const actualTerminal = evaluate(terminal);
      assert.equal(actualTerminal.platform, expected);
      assert.equal(actualTerminal.windows, expected === "windows");
      assert.equal(
        actualTerminal.mac,
        expected === "macos" || expected === "ios",
      );
    }
  } finally {
    if (original === undefined) delete process.env.TAURI_ENV_PLATFORM;
    else process.env.TAURI_ENV_PLATFORM = original;
  }
});
