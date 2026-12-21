import assert from "node:assert/strict";
import test from "node:test";
import {
  english,
  languageOptions,
  loadLanguage,
  resolveLanguage,
  translate,
} from "./i18n.ts";
import { appEnglish } from "./locales/app.ts";
import { componentEnglish } from "./locales/components.ts";
import { settingsEnglish } from "./locales/settings.ts";
import { validationEnglish } from "./locales/validation.ts";
import { securityEnglish } from "./locales/security.ts";
import { terminalSidebarEnglish } from "./locales/terminalSidebar.ts";
import { serialEnglish } from "./locales/serial.ts";
import { customThemeEnglish } from "./locales/customThemes.ts";
import { deviceTransferEnglish } from "./locales/deviceTransfer.ts";
import { traditionalChinese } from "./locales/zh-Hant.ts";
import { japanese } from "./locales/ja.ts";
import { korean } from "./locales/ko.ts";
import { tibetan } from "./locales/bo.ts";

test("语言列表与 FrameVault 一致，系统选择尊重偏好顺序与中文地区", () => {
  assert.deepEqual(
    languageOptions.map((language) => language.id),
    ["system", "en", "zh-CN", "zh-Hant", "ja", "ko", "bo"],
  );
  for (const [preferred, expected] of [
    [["zh-TW"], "zh-Hant"],
    [["zh-HK"], "zh-Hant"],
    [["zh-MO"], "zh-Hant"],
    [["zh-Hans-TW"], "zh-CN"],
    [["zh-CN"], "zh-CN"],
    [["fr-FR", "ja-JP", "en-US"], "ja"],
    [["ko-KR", "ja-JP"], "ko"],
    [["bo-IN", "en-US"], "bo"],
    [["en-GB", "zh-TW"], "en"],
    [["fr-FR"], "en"],
    [[], "en"],
  ] as const)
    assert.equal(resolveLanguage("system", preferred), expected);
  assert.equal(resolveLanguage("zh-CN", ["ja-JP"]), "zh-CN");
});

test("每种新增语言完整覆盖原键、插值及终端控制字符", () => {
  const keys = Object.keys(english).sort();
  const parameters = (value: string) =>
    [...value.matchAll(/\{([a-zA-Z][a-zA-Z0-9_]*)\}/g)]
      .map((match) => match[1])
      .sort();
  const controls = (value: string) =>
    value.match(/[\u0000-\u001f\u007f]/g) ?? [];
  for (const catalog of [traditionalChinese, japanese, korean, tibetan]) {
    assert.deepEqual(Object.keys(catalog).sort(), keys);
    for (const [key, value] of Object.entries(catalog)) {
      assert.ok(value.length > 0, key);
      assert.deepEqual(parameters(value), parameters(key), key);
      assert.deepEqual(controls(value), controls(key), key);
    }
  }
});

test("语言资源加载后才使用，不静默替换成其他语言，用户文本保持原样", async () => {
  assert.throws(() => translate("bo", "关闭"), /catalog has not been loaded/);
  for (const language of [
    "en",
    "zh-CN",
    "zh-Hant",
    "ja",
    "ko",
    "bo",
  ] as const) {
    await loadLanguage(language);
    const text = translate(language, "编辑 {value0}", {
      value0: "server-{value1} #中文",
      value1: "changed",
    });
    assert.ok(text.includes("server-{value1} #中文"));
    assert.ok(!text.includes("changed"));
  }
  assert.equal(translate("zh-Hant", "关闭"), "關閉");
  assert.equal(translate("ja", "关闭"), "閉じる");
  assert.equal(translate("ko", "关闭"), "닫기");
  assert.match(translate("bo", "关闭"), /[\u0f00-\u0fff]/);
});

test("各界面共享文案的英文一致，翻译保留全部插值参数", () => {
  const seen = new Map<string, string>();
  const parameters = (message: string) =>
    [...message.matchAll(/\{([a-zA-Z][a-zA-Z0-9_]*)\}/g)]
      .map((match) => match[1])
      .sort();
  for (const catalog of [
    appEnglish,
    componentEnglish,
    settingsEnglish,
    validationEnglish,
    securityEnglish,
    terminalSidebarEnglish,
    serialEnglish,
    customThemeEnglish,
    deviceTransferEnglish,
  ]) {
    for (const [source, translated] of Object.entries(catalog)) {
      assert.ok(translated.length > 0, source);
      assert.deepEqual(parameters(translated), parameters(source), source);
      if (seen.has(source)) assert.equal(translated, seen.get(source), source);
      seen.set(source, translated);
    }
  }
  assert.equal(Object.keys(english).length, seen.size);
});

test("语言切换使用同一界面文案，用户提供的名称不被再次当作模板处理", () => {
  assert.equal(translate("zh-CN", "关闭"), "关闭");
  assert.equal(translate("en", "关闭"), "Close");
  assert.equal(
    translate("en", "编辑 {value0}", {
      value0: "server-{value1}",
      value1: "changed",
    }),
    "Edit server-{value1}",
  );
  assert.equal(
    translate("zh-CN", "编辑 {value0}", { value0: "生产-网关#01" }),
    "编辑 生产-网关#01",
  );
});
