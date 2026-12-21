import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { AppAppearance, CustomTheme, ThemeId } from "./appTheme";
import type { Language } from "./i18n";
import type { CloudSyncFolders } from "./cloudSync";
import type { MouseHighlightSettings } from "./mouseHighlight";

export type FontSelection =
  | { kind: "system"; family: string }
  | { kind: "imported"; id: string };

export interface FontInfo {
  family: string;
  monospace: boolean;
  cjk: boolean;
}

export interface ImportedFont extends FontInfo {
  id: string;
  path: string;
}

export interface UiPreferences {
  theme: ThemeId;
  appearance?: AppAppearance;
  customThemes?: CustomTheme[];
  appFont?: FontSelection;
  terminalFont?: FontSelection;
  language?: Language;
  cloudSyncFolders?: CloudSyncFolders;
  cloudSyncEnabled?: boolean;
  mouseHighlight?: MouseHighlightSettings;
}

const appFonts =
  'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", sans-serif';
const terminalFonts =
  '"SFMono-Regular", Consolas, "Liberation Mono", Menlo, "Noto Sans Mono CJK SC", "PingFang SC", "Microsoft YaHei", monospace';
const loadedFonts = new Map<string, FontFace>();

export function fontFamily(
  selection: FontSelection | undefined,
  target: "app" | "terminal",
): string {
  const base = target === "app" ? appFonts : terminalFonts;
  if (selection === undefined) return base;
  // xterm must remeasure when an imported face becomes available after a retry.
  if (selection.kind === "imported" && !loadedFonts.has(selection.id))
    return base;
  const family =
    selection.kind === "system"
      ? selection.family
      : `TermfaroFont-${selection.id}`;
  return `${JSON.stringify(family)}, ${base}`;
}

export async function loadFont(selection: FontSelection | undefined) {
  if (selection?.kind !== "imported" || loadedFonts.has(selection.id)) return;
  const path = await invoke<string>("imported_font_path", { id: selection.id });
  const face = new FontFace(
    `TermfaroFont-${selection.id}`,
    `url(${JSON.stringify(convertFileSrc(path))})`,
  );
  await face.load();
  document.fonts.add(face);
  loadedFonts.set(selection.id, face);
}

export function releaseUnusedFonts(preferences: UiPreferences) {
  const used = new Set<string>();
  for (const selection of [preferences.appFont, preferences.terminalFont]) {
    if (selection?.kind === "imported") used.add(selection.id);
  }
  for (const [id, face] of loadedFonts) {
    if (!used.has(id)) {
      document.fonts.delete(face);
      loadedFonts.delete(id);
    }
  }
}
