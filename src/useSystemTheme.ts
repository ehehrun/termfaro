import { useEffect, useRef, useState } from "react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

const darkPreference = "(prefers-color-scheme: dark)";

export function useSystemTheme(
  desktop: boolean,
  onError: (error: unknown) => void,
  onSettled?: () => void,
): boolean {
  const [dark, setDark] = useState(
    () => window.matchMedia(darkPreference).matches,
  );
  const reportError = useRef(onError);
  reportError.current = onError;
  const reportSettled = useRef(onSettled);
  reportSettled.current = onSettled;

  useEffect(() => {
    if (!desktop) {
      const preference = window.matchMedia(darkPreference);
      const update = () => setDark(preference.matches);
      preference.addEventListener("change", update);
      update();
      reportSettled.current?.();
      return () => preference.removeEventListener("change", update);
    }

    let active = true;
    let settled = false;
    let revision = 0;
    let unlisten: (() => void) | null = null;
    const settle = () => {
      if (settled) return;
      settled = true;
      reportSettled.current?.();
    };
    void (async () => {
      const nativeWindow = getCurrentWebviewWindow();
      const stop = await nativeWindow.onThemeChanged(({ payload }) => {
        if (!active) return;
        revision++;
        setDark(payload === "dark");
        settle();
      });
      if (!active) {
        stop();
        return;
      }
      unlisten = stop;
      const requestedRevision = revision;
      const theme = await nativeWindow.theme();
      if (!active || requestedRevision !== revision) return;
      if (theme === null)
        throw new Error("The native window did not return a system color scheme.");
      setDark(theme === "dark");
      settle();
    })().catch((error) => {
      if (active) {
        reportError.current(error);
        settle();
      }
    });

    return () => {
      active = false;
      if (unlisten !== null) unlisten();
    };
  }, [desktop]);

  return dark;
}
