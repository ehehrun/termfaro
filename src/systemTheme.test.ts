import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { resolveAppTheme } from "./appTheme.ts";
import { sessionTheme } from "./sessionTheme.ts";
import type { Session } from "./sessionTypes.ts";
import { newHost } from "./types.ts";

const compiled = ts.transpileModule(
  readFileSync(new URL("./useSystemTheme.ts", import.meta.url), "utf8"),
  { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } },
).outputText;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

type NativeTheme = "dark" | "light" | null;
function mount({
  desktop = true,
  mediaDark = false,
  read = async (): Promise<NativeTheme> => "dark",
  registration = Promise.resolve(),
} = {}) {
  const calls: string[] = [];
  const errors: unknown[] = [];
  const mediaListeners = new Set<() => void>();
  const nativeListeners: ((event: { payload: "light" | "dark" }) => void)[] = [];
  const media = {
    matches: mediaDark,
    addEventListener(name: string, handler: () => void) {
      assert.equal(name, "change");
      mediaListeners.add(handler);
    },
    removeEventListener(name: string, handler: () => void) {
      assert.equal(name, "change");
      mediaListeners.delete(handler);
    },
  };
  const cells: any[] = [];
  let settled = 0;
  const props = {
    desktop,
    onError: (error: unknown) => { errors.push(error); },
    onSettled: () => { settled++; },
  };
  let index = 0;
  let dirty = true;
  let mounted = true;
  let value = false;
  let afterUnmount = 0;
  let unlisten = 0;
  let effects: (() => void)[] = [];
  const hooks = {
    useState(initial: any) {
      const slot = index++;
      if (!(slot in cells)) cells[slot] = typeof initial === "function" ? initial() : initial;
      return [cells[slot], (next: any) => {
        if (!mounted) { afterUnmount++; return; }
        const selected = typeof next === "function" ? next(cells[slot]) : next;
        if (!Object.is(cells[slot], selected)) { cells[slot] = selected; dirty = true; }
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
      if (previous === undefined || deps.some((dep, i) => !Object.is(dep, previous.deps[i]))) {
        cells[slot] = { deps, cleanup: previous?.cleanup };
        effects.push(() => {
          previous?.cleanup?.();
          cells[slot].cleanup = effect();
        });
      }
    },
  };
  const exported: any = {};
  runInNewContext(compiled, {
    exports: exported,
    window: { matchMedia(query: string) {
      assert.equal(query, "(prefers-color-scheme: dark)");
      return media;
    } },
    require(name: string) {
      if (name === "react") return hooks;
      if (name === "@tauri-apps/api/webviewWindow") return {
        getCurrentWebviewWindow() {
          calls.push("window");
          return {
            onThemeChanged(handler: typeof nativeListeners[number]) {
              calls.push("subscribe");
              nativeListeners.push(handler);
              return registration.then(() => () => { unlisten++; });
            },
            theme() { calls.push("read"); return read(); },
          };
        },
      };
      throw new Error("Unexpected import " + name);
    },
  });
  function render() {
    let loops = 0;
    while (dirty && mounted) {
      assert.ok(++loops < 15, "Hook did not settle");
      index = 0; dirty = false; effects = [];
      value = exported.useSystemTheme(props.desktop, props.onError, props.onSettled);
      for (const effect of effects) effect();
    }
  }
  render();
  return {
    calls, errors, mediaListeners,
    dark: () => value,
    settled: () => settled,
    unlisten: () => unlisten,
    afterUnmount: () => afterUnmount,
    async settle() {
      for (let i = 0; i < 12; i++) { await Promise.resolve(); render(); }
    },
    media(dark: boolean) {
      media.matches = dark;
      for (const handler of mediaListeners) handler();
      render();
    },
    native(theme: "dark" | "light", listener = nativeListeners.length - 1) {
      nativeListeners[listener]({ payload: theme });
      render();
    },
    update(next: Partial<typeof props>) {
      Object.assign(props, next); dirty = true; render();
    },
    unmount() {
      mounted = false;
      for (const cell of cells) cell?.cleanup?.();
    },
  };
}

function jumpSession(): Session {
  return {
    key: "jump-session", title: "Gateway", status: "starting", directoryRevision: 1,
    history: [], historySupported: false,
    request: { kind: "ssh", host: {
      ...newHost(), theme: "system",
      jumpserver: { asset: "asset-id", username: "remote-user" },
    } },
  };
}

test("desktop native dark overrides a light media snapshot for JumpServer System themes", async () => {
  const app = mount();
  assert.equal(app.dark(), false);
  assert.deepEqual(app.calls, ["window", "subscribe"]);
  await app.settle();
  assert.deepEqual(app.calls, ["window", "subscribe", "read"]);
  assert.equal(app.dark(), true);
  const session = jumpSession();
  assert.equal(resolveAppTheme(sessionTheme(session, "dracula"), app.dark()).colorScheme, "dark");
  assert.equal(resolveAppTheme(sessionTheme({ ...session, theme: "github-light" }, "dracula"), app.dark()).colorScheme, "light");
  assert.equal(app.mediaListeners.size, 0);
  app.native("light");
  assert.equal(resolveAppTheme(sessionTheme(session, "dracula"), app.dark()).colorScheme, "light");
  assert.equal(resolveAppTheme(sessionTheme({ ...session, theme: "nord" }, "github-light"), app.dark()).colorScheme, "dark");
  app.media(true);
  assert.equal(app.dark(), false, "desktop must not receive a second conflicting media signal");
  app.native("dark");
  assert.equal(app.dark(), true);
  app.unmount();
  assert.equal(app.unlisten(), 1);
});

test("a late initial query cannot overwrite a newer native theme event", async () => {
  for (const obsolete of ["light", null] as const) {
    const queried = deferred<NativeTheme>();
    const app = mount({ read: () => queried.promise });
    await app.settle();
    assert.equal(app.settled(), 0);
    app.native("dark");
    assert.equal(app.settled(), 1);
    queried.resolve(obsolete); await app.settle();
    assert.equal(app.dark(), true);
    assert.equal(app.errors.length, 0);
    assert.equal(app.settled(), 1);
    app.unmount();
  }
});

test("late native listener registration is released after unmount without reading the window", async () => {
  const registered = deferred<void>();
  const app = mount({ registration: registered.promise });
  app.unmount();
  registered.resolve(); await app.settle();
  assert.deepEqual(app.calls, ["window", "subscribe"]);
  assert.equal(app.unlisten(), 1);
  app.native("dark");
  assert.equal(app.afterUnmount(), 0);
  assert.equal(app.errors.length, 0);
  assert.equal(app.settled(), 0);
});

test("late native queries and queued events cannot write state after unmount", async () => {
  for (const failed of [false, true]) {
    const queried = deferred<NativeTheme>();
    const app = mount({ read: () => queried.promise });
    await app.settle(); app.unmount();
    if (failed) queried.reject(new Error("window already closed")); else queried.resolve("dark");
    await app.settle(); app.native("light");
    assert.equal(app.unlisten(), 1);
    assert.equal(app.afterUnmount(), 0);
    assert.equal(app.errors.length, 0);
    assert.equal(app.settled(), 0);
  }
});

test("native subscription, query and null-result failures are reported explicitly", async () => {
  const subscriptionFailure = new Error("Theme subscription permission denied");
  const queryFailure = new Error("Could not read native theme");
  for (const setup of [
    { registration: Promise.reject(subscriptionFailure), failure: subscriptionFailure, reads: 0 },
    { read: async (): Promise<NativeTheme> => { throw queryFailure; }, failure: queryFailure, reads: 1 },
    { read: async (): Promise<NativeTheme> => null, failure: /did not return a system color scheme/, reads: 1 },
  ]) {
    const app = mount({ ...setup, mediaDark: true });
    await app.settle();
    assert.equal(app.errors.length, 1);
    if (setup.failure instanceof RegExp) assert.match(String(app.errors[0]), setup.failure);
    else assert.equal(app.errors[0], setup.failure);
    assert.equal(app.calls.filter((call) => call === "read").length, setup.reads);
    assert.equal(app.dark(), true, "a failed native read must not fabricate a light theme");
    assert.equal(app.settled(), 1);
    app.unmount();
  }
});

test("a replaced error callback is used without registering the native listener again", async () => {
  const queried = deferred<NativeTheme>();
  const app = mount({ read: () => queried.promise });
  await app.settle();
  const nextErrors: unknown[] = [];
  app.update({ onError: (error) => { nextErrors.push(error); } });
  const failure = new Error("late native query failure");
  queried.reject(failure); await app.settle();
  assert.deepEqual(app.errors, []);
  assert.deepEqual(nextErrors, [failure]);
  assert.equal(app.calls.filter((call) => call === "subscribe").length, 1);
  app.unmount();
});

test("web mode uses media changes and never asks Tauri for a window or listener", async () => {
  const app = mount({ desktop: false, mediaDark: true });
  await app.settle();
  assert.equal(app.dark(), true);
  assert.equal(app.settled(), 1);
  assert.deepEqual(app.calls, []);
  assert.equal(app.mediaListeners.size, 1);
  app.media(false);
  assert.equal(app.dark(), false);
  assert.equal(app.settled(), 1);
  app.unmount();
  assert.equal(app.mediaListeners.size, 0);
});

test("startup readiness waits for the native result and uses the current callback without resubscribing", async () => {
  const queried = deferred<NativeTheme>();
  const app = mount({ read: () => queried.promise });
  await app.settle();
  assert.equal(app.settled(), 0);
  let settled = 0;
  app.update({ onSettled: () => { settled++; } });
  queried.resolve("dark"); await app.settle();
  assert.equal(app.dark(), true);
  assert.equal(settled, 1);
  assert.equal(app.settled(), 0);
  assert.equal(app.calls.filter(call => call === "subscribe").length, 1);
  app.native("light");
  assert.equal(settled, 1);
  app.unmount();
});

test("switching to web mode removes native subscriptions and rejects old native results", async () => {
  const queried = deferred<NativeTheme>();
  const app = mount({ read: () => queried.promise });
  await app.settle();
  app.update({ desktop: false });
  assert.equal(app.unlisten(), 1);
  queried.resolve("dark"); await app.settle();
  app.native("dark");
  assert.equal(app.dark(), false);
  app.media(true);
  assert.equal(app.dark(), true);
  assert.equal(app.errors.length, 0);
  app.unmount();
});

test("switching to desktop removes the media listener and adopts the native theme", async () => {
  const app = mount({ desktop: false, read: async (): Promise<NativeTheme> => "dark" });
  app.update({ desktop: true });
  await app.settle();
  assert.equal(app.mediaListeners.size, 0);
  assert.equal(app.dark(), true);
  app.media(false);
  assert.equal(app.dark(), true);
  app.unmount();
});
