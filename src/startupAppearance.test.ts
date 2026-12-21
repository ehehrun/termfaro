import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { resolveAppAppearance } from "./appTheme.ts";
import { defaultMouseHighlight } from "./mouseHighlight.ts";
import { emptyWorkspace } from "./types.ts";

const source = ts.createSourceFile("App.tsx",
  readFileSync(new URL("./App.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
function find(matches: (node: ts.Node) => boolean) {
  const found: ts.Node[] = [];
  function visit(node: ts.Node) { if (matches(node)) found.push(node); ts.forEachChild(node, visit); }
  visit(source);
  assert.equal(found.length, 1, "Expected one production startup handler");
  return found[0];
}
const effect = (find(node => ts.isCallExpression(node) && node.expression.getText(source) === "useLayoutEffect" &&
  node.arguments[0].getText(source).includes("backgroundUpdate.current")) as ts.CallExpression).arguments[0].getText(source);
const check = (find(node => ts.isVariableDeclaration(node) && node.name.getText(source) === "checkWorkspace") as ts.VariableDeclaration)
  .initializer as ts.CallExpression;
const load = find(node => ts.isFunctionDeclaration(node) && node.name?.text === "loadAppData").getText(source);
const dock = find(node => ts.isFunctionDeclaration(node) && node.name?.text === "openDockLocalTerminals").getText(source);
const drainDock = (find(node => ts.isCallExpression(node) && node.expression.getText(source) === "useEffect" &&
  node.arguments[0].getText(source).includes("void openDockLocalTerminals()")) as ts.CallExpression).arguments[0].getText(source);
const compiled = ts.transpileModule(`
  exports.mount = function(native, helpers, desktop) {
    let ready = false, systemThemeSettled = !desktop, systemDark = false;
    let preferences = {theme: 'system'}, appPalette, colorScheme, cleanup;
    const backgroundUpdate = {current: Promise.resolve()}, mainPresented = {current: false};
    const document = native.document, invoke = native.invoke, getCurrentWebviewWindow = () => native.window;
    const notify = native.notify, t = key => key, isMac = helpers.isMac;
    const resolveAppAppearance = helpers.resolveAppAppearance;
    const defaultMouseHighlight = helpers.defaultMouseHighlight;
    const apply = ${effect};
    function commit() {
      cleanup?.();
      appPalette = resolveAppAppearance(preferences.appearance ?? 'system', systemDark);
      colorScheme = appPalette.colorScheme;
      broadcastContext.current = {ready, workspaceLocked};
      sessionWindowAppearance.current = {preferences, systemDark, resolvedLanguage: 'en'};
      cleanup = apply();
    }
    const unlockInFlight = {current: false}, preferencesDraft = {current: null};
    const preferencesRef = {current: preferences}, dataDirectoryRevisionRef = {current: 1};
    const workspaceRef = {current: helpers.emptyWorkspace}, languageRevision = {current: 0};
    const credentialsLoaded = {current: false}, credentialsRef = {current: []};
    const broadcastContext = {current: {ready: false, workspaceLocked: true}};
    const saveInFlight = {current: false}, mainWindowClosing = {current: false}, dockRequestInFlight = {current: false};
    const sessionWindowAppearance = {current: null}, sessionWindowContext = 'startup-context';
    let workspaceLocked = true, checked = false, error = '', protection;
    let sessionWindowReady = true, saving = false, unlocking = false;
    const drainDock = ${drainDock};
    const wakeDockRequests = () => {native.wake(); drainDock()};
    const setReady = value => {ready = value; commit()};
    const setPreferences = value => {preferences = value; commit()};
    const setWorkspaceLocked = value => {workspaceLocked = value};
    const setWorkspaceChecked = value => {checked = value};
    const setStartupError = value => {error = value};
    const setStorageProtection = value => {protection = value};
    const setUnlocking = value => {unlocking = value}, setProfileCatalog = () => {}, setLegacyDirectory = () => {};
    const setSaving = value => {saving = value};
    const setResolvedLanguage = () => {}, setWorkspace = () => {}, setSessions = () => {};
    const setCredentialStorage = () => {}, setCredentials = () => {}, setCredentialError = () => {};
    const resolveLanguage = () => 'en', navigator = {languages: ['en']};
    const loadLanguage = native.language, restoreFonts = native.fonts;
    const restoreOpenSessions = async () => {}, loadCredentials = async () => {}, persistPreferences = async () => {};
    ${load}
    ${dock}
    const checkWorkspace = ${check.arguments[0].getText(source)};
    commit();
    return {
      check: checkWorkspace,
      theme(dark) {systemDark = dark; systemThemeSettled = true; commit()},
      appearance(value) {setPreferences({...preferences, appearance: value})},
      dock: openDockLocalTerminals,
      signalDock: wakeDockRequests,
      unmount() {cleanup?.()},
      state: () => ({ready, locked: workspaceLocked, checked, error, protection, preferences, presented: mainPresented.current}),
      async settle() {for (let i = 0; i < 24; i++) await Promise.resolve()},
    };
  };
`, {compilerOptions: {module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022}}).outputText;

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>(done => {resolve = done});
  return {promise, resolve};
}
function mount(options: {
  desktop?: boolean;
  protection?: "local" | "password";
  failCommand?: string;
  appearance?: "night" | "day" | "system";
  fonts?: () => Promise<void>;
  background?: (value: string) => Promise<void>;
  present?: () => Promise<void>;
  isMac?: boolean;
  dockRequests?: string[];
} = {}) {
  const trace: string[] = [], errors: string[] = [], reads: string[] = [];
  const dockQueue = [...(options.dockRequests ?? [])], children: string[] = [];
  let background = "initial", applied = "initial", shown = 0;
  const document = {documentElement: {style: {
    colorScheme: "light",
    color: "#202228",
    setProperty(name: string, value: string) {
      assert.equal(name, "--window-background");
      background = value; trace.push(`document:${value}`);
    },
  }}};
  const native = {
    document,
    notify(message: string) {errors.push(message)},
    wake() {trace.push("wake-dock")},
    fonts: options.fonts ?? (async () => {}),
    language: async () => {},
    window: {async setBackgroundColor(value: string) {
      trace.push(`request:${value}`);
      await options.background?.(value);
      applied = value; trace.push(`applied:${value}`);
    }},
    async invoke(command: string, args?: any) {
      reads.push(command);
      if (command === options.failCommand) throw Error(`Failed ${command}`);
      if (command === "present_main_window") {
        trace.push(`present:${background}:${applied}`);
        await options.present?.(); shown++;
        return;
      }
      switch (command) {
        case "list_profiles": return {profiles: []};
        case "bootstrap_app_storage": return {protection: options.protection ?? "local"};
        case "load_workspace": return emptyWorkspace;
        case "load_preferences": return {theme: "system", appearance: options.appearance ?? "night"};
        case "get_credentials_storage": return {storage: "file"};
        case "apply_mouse_highlight": return;
        case "claim_dock_local_terminal_request": return dockQueue.length === 0 ? null : dockQueue[0];
        case "open_local_terminal_window":
          assert.equal(args.requestId, dockQueue.shift());
          children.push(args.requestId); trace.push(`child:${args.requestId}`);
          return `session-${args.requestId}`;
        default: throw Error(`Unexpected startup command: ${command}`);
      }
    },
  };
  const context: any = {exports: {}};
  runInNewContext(compiled, context);
  const app = context.exports.mount(native, {resolveAppAppearance, emptyWorkspace, defaultMouseHighlight,
    isMac: options.isMac ?? false}, options.desktop ?? true);
  return {...app, trace, errors, reads, shown: () => shown, background: () => background, applied: () => applied,
    foreground: () => document.documentElement.style.color, children, dockQueue};
}

test("actual storage startup waits for saved Night preferences and font loading before presenting on a light OS", async () => {
  const fonts = deferred(), paint = deferred();
  const app = mount({fonts: () => fonts.promise, background: () => paint.promise});
  app.theme(false);
  const opened = app.check(); await app.settle();
  assert.equal(app.state().ready, false);
  assert.equal(app.trace.some((value: string) => value.startsWith("request:")), false);
  fonts.resolve(); await opened; await app.settle();
  const dark = resolveAppAppearance("night", false).style["--background"];
  assert.equal(app.background(), dark);
  assert.equal(app.foreground(), resolveAppAppearance("night", false).style["--foreground"]);
  assert.equal(app.shown(), 0);
  paint.resolve(); await app.settle();
  assert.equal(app.applied(), dark);
  assert.equal(app.shown(), 1);
  assert.equal(app.trace.at(-1), `present:${dark}:${dark}`);
});

test("System startup remains hidden until the authoritative native theme settles", async () => {
  const app = mount({appearance: "system"});
  await app.check(); await app.settle();
  assert.equal(app.state().ready, true);
  assert.equal(app.shown(), 0);
  assert.equal(app.trace.some((value: string) => value.startsWith("request:")), false);
  app.theme(true); await app.settle();
  const dark = resolveAppAppearance("system", true).style["--background"];
  assert.equal(app.trace.at(-1), `present:${dark}:${dark}`);
});

test("queued Dock terminals wait for main presentation, then drain after the one startup focus", async () => {
  const paint = deferred(), presentation = deferred();
  const app = mount({isMac: true, dockRequests: ["first"],
    background: () => paint.promise, present: () => presentation.promise});
  app.signalDock(); await app.check(); await app.settle();
  await app.dock();
  assert.equal(app.reads.includes("claim_dock_local_terminal_request"), false);
  assert.deepEqual(app.children, []);
  app.theme(false); await app.settle();
  app.signalDock(); await app.settle();
  assert.equal(app.reads.includes("claim_dock_local_terminal_request"), false);
  paint.resolve(); await app.settle();
  assert.equal(app.shown(), 0);
  assert.deepEqual(app.children, []);
  presentation.resolve(); await app.settle();
  assert.equal(app.shown(), 1);
  assert.deepEqual(app.children, ["first"]);
  const presented = app.trace.findIndex((event: string) => event.startsWith("present:"));
  const awakened = app.trace.indexOf("wake-dock", presented);
  assert.ok(presented >= 0 && awakened > presented);
  assert.ok(app.trace.indexOf("child:first") > awakened);
  app.dockQueue.push("later"); app.signalDock(); await app.settle();
  assert.deepEqual(app.children, ["first", "later"]);
  assert.equal(app.reads.filter((command: string) => command === "present_main_window").length, 1);
  const failed = mount({isMac: true, dockRequests: ["unpresented"],
    present: async () => {throw Error("Main presentation failed")}});
  failed.theme(false); await failed.check(); await failed.settle();
  failed.signalDock(); await failed.settle();
  assert.deepEqual(failed.children, []);
  assert.deepEqual(failed.dockQueue, ["unpresented"]);
});

test("password gate and bootstrap/data failures present usable initial UI without reading locked preferences", async () => {
  const locked = mount({protection: "password"}); locked.theme(true);
  await locked.check(); await locked.settle();
  assert.equal(locked.state().locked, true);
  assert.equal(locked.state().checked, true);
  assert.equal(locked.shown(), 1);
  assert.equal(locked.reads.includes("load_workspace"), false);
  assert.equal(locked.reads.includes("load_preferences"), false);
  for (const failCommand of ["list_profiles", "bootstrap_app_storage", "load_preferences"]) {
    const app = mount({failCommand}); app.theme(true);
    await app.check(); await app.settle();
    assert.equal(app.state().ready, true);
    assert.match(app.state().error, new RegExp(failCommand));
    assert.equal(app.shown(), 1);
  }
});

test("a slower old native palette cannot overwrite or present ahead of the newer committed palette", async () => {
  const first = deferred(), second = deferred(); let writes = 0;
  const app = mount({background: () => (++writes === 1 ? first.promise : second.promise)});
  app.theme(false); await app.check(); await app.settle();
  app.appearance("day"); await app.settle();
  const light = resolveAppAppearance("day", false).style["--background"];
  assert.equal(writes, 1);
  first.resolve(); await app.settle();
  assert.equal(writes, 2);
  assert.equal(app.shown(), 0);
  second.resolve(); await app.settle();
  assert.equal(app.applied(), light);
  assert.equal(app.trace.at(-1), `present:${light}:${light}`);
  app.appearance("night"); await app.settle();
  assert.equal(app.shown(), 1, "later appearance changes do not refocus an already presented window");
});

test("cancelled presentation and background/presentation errors do not silently succeed or retry", async () => {
  const paint = deferred();
  const cancelled = mount({background: () => paint.promise}); cancelled.theme(false);
  await cancelled.check(); await cancelled.settle(); cancelled.unmount();
  paint.resolve(); await cancelled.settle();
  assert.equal(cancelled.shown(), 0);
  const failedPaint = mount({background: async () => {throw Error("Native paint failed")}});
  failedPaint.theme(false); await failedPaint.check(); await failedPaint.settle();
  assert.match(failedPaint.errors[0], /Native paint failed/);
  assert.equal(failedPaint.applied(), "initial");
  assert.equal(failedPaint.shown(), 1, "a rendered error must not stay hidden");
  const failedShow = mount({present: async () => {throw Error("Native show failed")}});
  failedShow.theme(false); await failedShow.check(); await failedShow.settle();
  assert.match(failedShow.errors[0], /Native show failed/);
  assert.equal(failedShow.state().presented, false);
  assert.equal(failedShow.reads.filter((command: string) => command === "present_main_window").length, 1);
});

test("browser startup applies its document appearance without native window operations", async () => {
  const app = mount({desktop: false});
  await app.check(); await app.settle();
  assert.equal(app.state().ready, true);
  assert.deepEqual(app.reads, []);
  assert.equal(app.shown(), 0);
});

const main = ts.transpileModule(readFileSync(new URL("./main.tsx", import.meta.url), "utf8"), {
  compilerOptions: {module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX, target: ts.ScriptTarget.ES2022},
}).outputText;
async function fatal(stage: "language" | "chunk" | "render", label = "main", paintFails = false) {
  const calls: string[] = [], root = {textContent: "", setAttribute(name: string, value: string) {calls.push(`${name}:${value}`)}};
  let background = "#202329", foreground = "#f4f4f5";
  if (stage === "render") {
    const app = mount({appearance: "night"});
    app.theme(false); await app.check(); await app.settle();
    background = app.background(); foreground = app.foreground();
  }
  const document = {documentElement: {style: {color: foreground}}, getElementById: () => root};
  runInNewContext(main, {
    exports: {}, document, navigator: {languages: ["en"]}, queueMicrotask,
    getComputedStyle: () => ({getPropertyValue: (name: string) => {
      assert.equal(name, "--window-background"); return background;
    }}),
    console: {error(error: unknown) {calls.push(`console:${String(error)}`)}},
    require(name: string) {
      if (name === "react-dom/client") return {default: {createRoot: (_root: unknown, options: any) => ({
        render() {
          if (stage === "render") {
            options.onUncaughtError(Error("Render failed"));
            root.textContent = "React cleared failed content";
          }
        },
      })}};
      if (name === "react/jsx-runtime") return {jsx: (type: unknown, props: unknown) => ({type, props})};
      if (name === "@tauri-apps/api/core") return {isTauri: () => true, invoke: async (command: string) => {calls.push(command)}};
      if (name === "@tauri-apps/api/webviewWindow") return {getCurrentWebviewWindow: () => ({
        label, async setBackgroundColor(value: string) {calls.push(`background:${value}`); if (paintFails) throw Error("Fatal paint failed")},
        async close() {calls.push("close")},
      })};
      if (name === "@tauri-apps/api/event") return {emitTo: async () => {calls.push("session-error")}};
      if (name === "./i18n") return {resolveLanguage: () => "en", loadLanguage: async () => {if (stage === "language") throw Error("Language failed")}};
      if (name === "./App" || name === "./SessionWindow") {
        if (stage === "chunk") throw Error("Chunk failed");
        return {App: "App", SessionWindow: "SessionWindow"};
      }
      if (name.endsWith(".css")) return {};
      throw Error(`Unexpected entry import: ${name}`);
    },
  });
  for (let i = 0; i < 24; i++) await Promise.resolve();
  return {calls, root, foreground: document.documentElement.style.color};
}

test("language/chunk failures and asynchronous React render errors present explicit main-window errors", async () => {
  for (const stage of ["language", "chunk", "render"] as const) {
    const state = await fatal(stage);
    assert.match(state.root.textContent, /Could not start the application/);
    assert.match(state.root.textContent, new RegExp(stage, "i"));
    assert.ok(state.calls.indexOf("background:#202329") < state.calls.indexOf("present_main_window"));
    assert.equal(state.calls.filter(call => call === "present_main_window").length, 1);
    assert.equal(state.foreground, resolveAppAppearance("night", false).style["--foreground"]);
  }
  const failedPaint = await fatal("render", "main", true);
  assert.match(failedPaint.root.textContent, /Fatal paint failed/);
  assert.equal(failedPaint.calls.includes("present_main_window"), true);
  const session = await fatal("language", "session-original");
  assert.deepEqual(session.calls, ["role:alert", "session-error", "close"]);
});

test("startup uses an external stylesheet so Tauri does not require a nonce on xterm's runtime styles", () => {
  const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
  assert.doesNotMatch(html, /<style\b/i);
  const head = html.slice(0, html.indexOf("</head>"));
  assert.match(head, /<link\b[^>]*rel="stylesheet"[^>]*href="\/src\/styles\.css"/);
  const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
  const backgrounds = [...css.matchAll(/--window-background:\s*(#[\da-f]{6});/gi)];
  assert.deepEqual(backgrounds.map(match => match[1]),
    [false, true].map(dark => resolveAppAppearance("system", dark).style["--background"]));
  assert.match(css, /background:\s*var\(--window-background\)/);
});
