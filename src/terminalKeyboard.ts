export type TerminalFontZoomAction = "increase" | "decrease" | "reset";

export function isImeKeyEvent(
  event: Pick<KeyboardEvent, "isComposing" | "keyCode">,
): boolean {
  return event.isComposing || event.keyCode === 229;
}

export function handleTerminalKeyEvent(
  event: KeyboardEvent,
  onSearchRequest: () => void,
  fontZoom?: {
    usesMetaKey: boolean;
    onFontZoom(action: TerminalFontZoomAction): void;
  },
): boolean {
  // xterm needs legacy 229 events to receive digits and punctuation outside composition.
  if (event.keyCode === 229) return true;
  // WebKit can expose the real key code while its native IME still owns the key.
  if (event.isComposing) return false;
  if (
    fontZoom !== undefined &&
    !event.altKey &&
    (fontZoom.usesMetaKey
      ? event.metaKey && !event.ctrlKey
      : event.ctrlKey && !event.metaKey)
  ) {
    let action: TerminalFontZoomAction | undefined;
    if (
      event.key === "+" ||
      event.key === "=" ||
      event.code === "NumpadAdd" ||
      event.code === "NumpadEqual"
    )
      action = "increase";
    else if (event.key === "-" || event.code === "NumpadSubtract")
      action = "decrease";
    else if (
      event.key === "0" ||
      (event.key === "Unidentified" && event.code === "Numpad0")
    )
      action = "reset";

    if (action !== undefined) {
      event.preventDefault();
      if (event.type === "keydown") fontZoom.onFontZoom(action);
      return false;
    }
  }
  if (
    (event.metaKey || event.ctrlKey) &&
    event.key.toLowerCase() === "f" &&
    event.type === "keydown"
  ) {
    event.preventDefault();
    onSearchRequest();
    return false;
  }
  return true;
}
