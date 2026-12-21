import type { SessionRequest, TerminalAttachment } from "./components/TerminalPane";
import type { VncAttachment } from "./components/VncPane";
import type { ThemeId } from "./appTheme";
import type { TerminalTransferSnapshot } from "./terminalTransfer";

export type SessionAttachment = TerminalAttachment | VncAttachment;

export interface SessionWindowController {
  prepareTransfer(): Promise<{
    transferId: string;
    snapshot?: TerminalTransferSnapshot;
  }>;
  cancelTransfer(): Promise<void>;
  markTransferred(): void;
  focus(): void;
}

export interface SessionUnlockMethods {
  pin: boolean;
  biometrics: boolean;
}

export interface Session {
  key: string;
  title: string;
  request: SessionRequest;
  directoryRevision: number;
  history: string[];
  historySupported: boolean;
  locked?: SessionUnlockMethods;
  managedAuth?: boolean;
  shellReady?: boolean;
  expectedDirectory?: string;
  theme?: ThemeId;
  status: "idle" | "starting" | "running" | "exited" | "error";
  exitCode?: number;
}
