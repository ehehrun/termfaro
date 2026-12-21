import type { IBufferRange } from "@xterm/xterm";

export interface TerminalLinkPress {
  x: number;
  y: number;
  selection: IBufferRange | undefined;
}

export function canActivateTerminalLink(
  event: Pick<
    MouseEvent,
    "button" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey"
  >,
  mac: boolean,
  dragging: boolean,
): boolean {
  if (event.button !== 0 || event.altKey || event.shiftKey || dragging)
    return false;
  return mac
    ? event.metaKey && !event.ctrlKey
    : event.ctrlKey && !event.metaKey;
}

export function isTerminalLinkDrag(
  press: TerminalLinkPress | null,
  event: Pick<MouseEvent, "clientX" | "clientY">,
  selection: IBufferRange | undefined,
): boolean {
  if (press === null) return false;
  if (Math.hypot(event.clientX - press.x, event.clientY - press.y) > 4)
    return true;
  if (
    selection === undefined ||
    (selection.start.x === selection.end.x &&
      selection.start.y === selection.end.y)
  )
    return false;
  const previous = press.selection;
  return (
    previous === undefined ||
    selection.start.x !== previous.start.x ||
    selection.start.y !== previous.start.y ||
    selection.end.x !== previous.end.x ||
    selection.end.y !== previous.end.y
  );
}
