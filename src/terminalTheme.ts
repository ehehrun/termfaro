import type { ITheme } from "@xterm/xterm";

export function readTerminalTheme(element: HTMLElement): ITheme {
  const style = getComputedStyle(element);
  const color = (name: string) => style.getPropertyValue(name).trim();
  return {
    background: color("--background"),
    foreground: color("--foreground"),
    cursor: color("--foreground"),
    cursorAccent: color("--background"),
    selectionBackground: color("--terminal-selection"),
    selectionInactiveBackground: color("--terminal-selection"),
    selectionForeground: color("--foreground"),
    black: color("--ansi-black"),
    red: color("--ansi-red"),
    green: color("--ansi-green"),
    yellow: color("--ansi-yellow"),
    blue: color("--ansi-blue"),
    magenta: color("--ansi-magenta"),
    cyan: color("--ansi-cyan"),
    white: color("--ansi-white"),
    brightBlack: color("--ansi-bright-black"),
    brightRed: color("--ansi-bright-red"),
    brightGreen: color("--ansi-bright-green"),
    brightYellow: color("--ansi-bright-yellow"),
    brightBlue: color("--ansi-bright-blue"),
    brightMagenta: color("--ansi-bright-magenta"),
    brightCyan: color("--ansi-bright-cyan"),
    brightWhite: color("--ansi-bright-white"),
  };
}
