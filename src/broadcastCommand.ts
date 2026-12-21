import { collectSessionKeys, type SessionGroup } from "./sessionLayout.ts";
import type { Session } from "./sessionTypes.ts";

export const broadcastCommandControls = /[\p{Cc}\u2028\u2029]/u;
const encoder = new TextEncoder();
const maxInputBytes = 1024 * 1024;

export function broadcastTargets(
  sessions: readonly Session[],
  group: SessionGroup | undefined,
  directoryRevision: number,
): Session[] {
  if (group === undefined || group.root.type !== "split") return [];
  const byKey = new Map(sessions.map((session) => [session.key, session]));
  const targets: Session[] = [];
  for (const key of collectSessionKeys(group.root)) {
    const session = byKey.get(key);
    if (
      session !== undefined &&
      !session.locked &&
      session.status === "running" &&
      session.request.kind === "ssh" &&
      session.directoryRevision === directoryRevision
    )
      targets.push(session);
  }
  return targets;
}

export function broadcastCommandError(
  command: string,
):
  | "请填写单行命令。"
  | "命令只能包含一行，不能包含控制字符。"
  | "广播命令不能超过 1 MiB。"
  | null {
  if (broadcastCommandControls.test(command))
    return "命令只能包含一行，不能包含控制字符。";
  if (command.trim() === "") return "请填写单行命令。";
  if (encoder.encode(command + "\r").byteLength > maxInputBytes)
    return "广播命令不能超过 1 MiB。";
  return null;
}

export function broadcastCommandInput(command: string): string {
  const error = broadcastCommandError(command);
  if (error !== null) throw new Error(error);
  return command + "\r";
}
