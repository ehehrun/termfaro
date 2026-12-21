export type Platform =
  | "macos"
  | "windows"
  | "linux"
  | "ios"
  | "android"
  | "unknown";

export function detectPlatform(
  target: string | undefined,
  native: boolean,
  browser: Pick<Navigator, "platform" | "userAgent" | "maxTouchPoints">,
): Platform {
  if (target !== undefined) {
    switch (target) {
      case "darwin":
        return "macos";
      case "windows":
      case "linux":
      case "ios":
      case "android":
        return target;
      case "androideabi":
        return "android";
      default:
        throw new Error(`Unsupported Tauri platform: ${target}`);
    }
  }
  if (native)
    throw new Error("TAURI_ENV_PLATFORM is missing from the native build");
  if (/Android/.test(browser.userAgent)) return "android";
  if (
    /iPhone|iPad|iPod/.test(browser.platform) ||
    /iPhone|iPad|iPod/.test(browser.userAgent) ||
    (browser.platform.startsWith("Mac") && browser.maxTouchPoints > 1)
  )
    return "ios";
  if (browser.platform.startsWith("Mac")) return "macos";
  if (browser.platform.startsWith("Win")) return "windows";
  if (browser.platform.startsWith("Linux")) return "linux";
  return "unknown";
}

export function usesMetaKey(platform: Platform): boolean {
  return platform === "macos" || platform === "ios";
}
