import ReactDOM from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { emitTo } from "@tauri-apps/api/event";
import { loadLanguage, resolveLanguage } from "./i18n";

const root = document.getElementById("root")!;
const initialLanguages = navigator.languages;
const sessionWindow =
  isTauri() && getCurrentWebviewWindow().label.startsWith("session-");
async function start() {
  const language = resolveLanguage("system", initialLanguages);
  await loadLanguage(language);
  const renderer = ReactDOM.createRoot(root, {
    onUncaughtError: (error) => {
      queueMicrotask(() => { void showStartupError(error); });
    },
  });
  if (sessionWindow) {
    const { SessionWindow } = await import("./SessionWindow");
    renderer.render(<SessionWindow initialLanguage={language} />);
  } else {
    const { App } = await import("./App");
    renderer.render(<App initialLanguages={initialLanguages} />);
  }
}
async function showStartupError(error: unknown) {
  root.setAttribute("role", "alert");
  root.textContent = `Could not start the application: ${String(error)}`;
  if (sessionWindow) {
    try {
      await emitTo("main", "session-window-error", { message: String(error) });
    } finally {
      await getCurrentWebviewWindow().close();
    }
  } else if (isTauri()) {
    const background = getComputedStyle(document.documentElement)
      .getPropertyValue("--window-background").trim();
    try {
      await getCurrentWebviewWindow().setBackgroundColor(background);
    } catch (backgroundError) {
      root.textContent += `\nCould not prepare the window background: ${String(backgroundError)}`;
    }
    try {
      await invoke("present_main_window");
    } catch (presentationError) {
      root.textContent += `\nCould not show the application window: ${String(presentationError)}`;
      console.error(presentationError);
    }
  }
}
void start().catch(showStartupError);
