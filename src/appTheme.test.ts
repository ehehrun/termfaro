import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import {
  appThemes,
  communityThemeIds,
  featuredThemes,
  customThemeOptions,
  resolveAppAppearance,
  resolveAppTheme,
  selectableBuiltinThemes,
  themeKey,
  type CustomTheme,
} from "./appTheme.ts";

test("应用日夜模式独立于终端配色，两个跟随系统选项读取系统外观", () => {
  const day = resolveAppAppearance("day", true);
  const night = resolveAppAppearance("night", false);
  assert.equal(day.colorScheme, "light");
  assert.equal(night.colorScheme, "dark");
  assert.equal(resolveAppAppearance("system", false), day);
  assert.equal(resolveAppAppearance("system", true), night);
  assert.equal(night.style["--foreground"], "#f4f4f5");
  assert.equal(resolveAppTheme("system", true).style["--foreground"], "#f4f4f5");
  assert.equal(
    night.style["--background"],
    resolveAppTheme("system", true).style["--background"],
  );
  assert.equal(resolveAppTheme("system", true).colorScheme, "dark");
  assert.equal(resolveAppTheme("system", false).colorScheme, "light");
  assert.equal(resolveAppTheme("termfaro-dark", false).colorScheme, "dark");
});

test("旧内置主题 ID 读取为同一配色，界面使用新名称且不重写保存值", () => {
  const saved = { theme: "termato-dark" } as const;
  const original = JSON.stringify(saved);
  assert.strictEqual(
    resolveAppTheme(saved.theme, false),
    resolveAppTheme("termfaro-dark", false),
  );
  assert.equal(themeKey(saved.theme), "termfaro-dark");
  const choices = selectableBuiltinThemes(saved.theme);
  assert.equal(choices.filter((theme) => theme.id === "termfaro-dark").length, 1);
  assert.equal(choices.find((theme) => theme.id === "termfaro-dark")!.name, "Termfaro Dark");
  assert.equal(JSON.stringify(saved), original);
});

test("自定义配色保留完整颜色和原名称，不跟随系统或修改来源主题", () => {
  const original = resolveAppTheme("nord", false);
  const bytes = JSON.stringify(original);
  const custom: CustomTheme = {
    id: "custom:9e0e8ac6-e552-43a5-bc78-36ba982b3e01",
    name: "自己取的名字 {name} #1",
    colorScheme: "light",
    style: {
      ...original.style,
      "--background": "#123abc",
      "--ansi-blue": "#Ff0011",
    },
  };
  const restored: CustomTheme = JSON.parse(JSON.stringify(custom));
  assert.deepEqual(resolveAppTheme(restored, true), custom);
  assert.deepEqual(resolveAppTheme(restored, false), custom);
  assert.equal(themeKey(restored), custom.id);
  assert.equal(JSON.stringify(original), bytes);
  assert.equal(restored.style["--ansi-blue"], "#Ff0011");
});

test("主机携带的自定义方案独立于本机主题库，并以实际选中快照展示", () => {
  const selected: CustomTheme = {
    id: "custom:9e0e8ac6-e552-43a5-bc78-36ba982b3e02",
    name: "主机实际配色",
    ...resolveAppTheme("dracula", false),
  };
  const libraryVersion: CustomTheme = {
    ...selected,
    name: "另一目录同 ID",
    style: { ...selected.style, "--background": "#112233" },
  };
  const library = [libraryVersion];
  const before = JSON.stringify(library);
  assert.deepEqual(customThemeOptions([], selected), [selected]);
  assert.strictEqual(customThemeOptions(library, selected)[0], selected);
  assert.equal(JSON.stringify(library), before);
  assert.strictEqual(customThemeOptions(library, "nord"), library);
});

function luminance(color: string): number {
  const channels = color
    .slice(1)
    .match(/../g)!
    .map((channel) => {
      const value = parseInt(channel, 16) / 255;
      return value <= 0.04045
        ? value / 12.92
        : ((value + 0.055) / 1.055) ** 2.4;
    });
  return channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
}

function contrast(first: string, second: string): number {
  const left = luminance(first);
  const right = luminance(second);
  return (Math.max(left, right) + 0.05) / (Math.min(left, right) + 0.05);
}

test("每套配色完整覆盖应用语义变量与终端 ANSI 色，不借用其他主题的颜色", () => {
  const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
  const base = css.match(/\.app-shell\s*\{([^}]+)\}/)![1];
  const tokens = [...base.matchAll(/(--[\w-]+)\s*:/g)]
    .map((match) => match[1])
    .filter((name) => name !== "--sidebar-width")
    .sort();
  assert.equal(tokens.filter((name) => name.startsWith("--ansi-")).length, 16);
  for (const theme of appThemes) {
    const { colorScheme, style } = resolveAppTheme(theme.id, false);
    assert.deepEqual(Object.keys(style).sort(), tokens, theme.name);
    if (theme.colorScheme !== undefined)
      assert.equal(colorScheme, theme.colorScheme);
    assert.equal(style["--sidebar"], style["--background"], theme.name);
    for (const [name, value] of Object.entries(style)) {
      assert.match(
        value,
        name === "--modal-backdrop" ? /^rgb\(/ : /^#[\da-f]{6}$/i,
        `${theme.name} ${name}`,
      );
    }
  }
});

test("正文、输入框和主按钮的文本保持可读对比度，选区不会遮住文字", () => {
  const palettes = [
    ...appThemes.map((theme) => ({
      name: theme.name,
      ...resolveAppTheme(theme.id, false),
    })),
    { name: "应用夜间模式", ...resolveAppAppearance("night", false) },
  ];
  for (const { name, colorScheme, style } of palettes) {
    const textColors =
      colorScheme === "dark"
        ? (["--foreground", "--secondary", "--tertiary"] as const)
        : (["--foreground"] as const);
    for (const background of [
      "--background",
      "--surface",
      "--surface-raised",
      "--canvas",
      "--hover",
      "--accent-soft",
    ] as const) {
      for (const text of textColors)
        assert.ok(
          contrast(style[text], style[background]) >= 4.5,
          `${name} ${text} on ${background}`,
        );
    }
    assert.ok(
      contrast(style["--secondary"], style["--background"]) >= 4.5,
      `${name} secondary`,
    );
    assert.ok(
      contrast(style["--on-accent"], style["--accent"]) >= 4.5,
      `${name} primary button`,
    );
    assert.ok(
      contrast(style["--foreground"], style["--terminal-selection"]) >= 3,
      `${name} terminal selection`,
    );
  }
});

test("跟随系统切换石墨配色，显式选定的主题不受系统明暗变化影响", () => {
  assert.equal(
    resolveAppTheme("system", false),
    resolveAppTheme("graphite-light", false),
  );
  assert.equal(
    resolveAppTheme("system", true),
    resolveAppTheme("graphite-dark", true),
  );
  for (const theme of appThemes) {
    if (theme.id !== "system")
      assert.equal(
        resolveAppTheme(theme.id, false),
        resolveAppTheme(theme.id, true),
      );
  }
});

test("精选限制为九套，覆盖五种阅读偏好与明暗选择", () => {
  assert.equal(communityThemeIds.length, 9);
  assert.equal(new Set(communityThemeIds).size, communityThemeIds.length);
  assert.deepEqual(
    [...new Set(featuredThemes.map((theme) => theme.category))].sort(),
    ["高对比度", "柔和", "经典", "暖色", "冷色"].sort(),
  );
  const schemes = communityThemeIds.map(
    (id) => resolveAppTheme(id, false).colorScheme,
  );
  const light = schemes.filter((scheme) => scheme === "light").length;
  assert.ok(light >= 3);
  assert.ok(light / schemes.length >= 0.3);
  assert.ok(schemes.length - light >= 4);
});

test("精选选项不删除或替换原已选主题，返回原有主题记录", () => {
  const choices = selectableBuiltinThemes(undefined);
  assert.deepEqual(
    choices.map((theme) => theme.id),
    ["system", ...communityThemeIds],
  );
  assert.ok(!choices.some((theme) => theme.id === "vscode-red"));
  const selected = appThemes.find((theme) => theme.id === "vscode-red")!;
  const current = selectableBuiltinThemes("vscode-red");
  assert.strictEqual(current[current.length - 1], selected);
  assert.equal(current.filter((theme) => theme.id === "system").length, 1);
  assert.equal(selectableBuiltinThemes("nord").length, choices.length);
});

test("VS Code 主题保留固定官方快照的底色和终端 ANSI 身份", () => {
  // Microsoft vscode cd2259bdf72ec7421e70ae80999ceb46f8bd86fe.
  for (const [id, background] of [
    ["vscode-dark-modern", "#1f1f1f"],
    ["vscode-light-modern", "#ffffff"],
    ["vscode-abyss", "#000c18"],
    ["vscode-kimbie-dark", "#221a0f"],
    ["vscode-quiet-light", "#f5f5f5"],
    ["vscode-high-contrast", "#000000"],
    ["vscode-red", "#390000"],
  ] as const)
    assert.equal(
      resolveAppTheme(id, false).style["--background"].toLowerCase(),
      background,
      id,
    );
  const ansi = [
    "--ansi-black",
    "--ansi-red",
    "--ansi-green",
    "--ansi-yellow",
    "--ansi-blue",
    "--ansi-magenta",
    "--ansi-cyan",
    "--ansi-white",
    "--ansi-bright-black",
    "--ansi-bright-red",
    "--ansi-bright-green",
    "--ansi-bright-yellow",
    "--ansi-bright-blue",
    "--ansi-bright-magenta",
    "--ansi-bright-cyan",
    "--ansi-bright-white",
  ] as const;
  const expected = [
    [
      "vscode-abyss",
      [
        "#111111",
        "#ff9da4",
        "#d1f1a9",
        "#ffeead",
        "#bbdaff",
        "#ebbbff",
        "#99ffff",
        "#cccccc",
        "#333333",
        "#ff7882",
        "#b8f171",
        "#ffe580",
        "#80baff",
        "#d778ff",
        "#78ffff",
        "#ffffff",
      ],
    ],
    [
      "vscode-high-contrast",
      [
        "#000000",
        "#cd0000",
        "#00cd00",
        "#cdcd00",
        "#0000ee",
        "#cd00cd",
        "#00cdcd",
        "#e5e5e5",
        "#7f7f7f",
        "#ff0000",
        "#00ff00",
        "#ffff00",
        "#5c5cff",
        "#ff00ff",
        "#00ffff",
        "#ffffff",
      ],
    ],
  ] as const;
  for (const [id, colors] of expected) {
    const { style } = resolveAppTheme(id, false);
    assert.deepEqual(
      ansi.map((key) => style[key].toLowerCase()),
      colors,
      id,
    );
  }
});
