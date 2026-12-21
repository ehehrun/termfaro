import type { ThemeId } from "./appTheme";
import type { HostIconId } from "./hostIcons";

export type HostProtocol = "ssh" | "telnet" | "vnc";

export interface Host {
  id: string;
  name: string;
  protocol?: HostProtocol;
  hostname: string;
  port: number;
  username: string;
  group: string;
  tags: string[];
  identityFile: string;
  credentialId?: string;
  jumpserver?: {
    asset: string;
    username: string;
  };
  jumpserverMenu?: boolean;
  proxyJump: string;
  note: string;
  startupCommand?: string;
  idleTimeoutMinutes?: number;
  favorite: boolean;
  theme?: ThemeId;
  createdAt?: number;
  lastUsedAt?: number;
  icon?: HostIconId;
  detectedIcon?: HostIconId;
}

export type Credential =
  | {
      kind: "sshKey";
      id: string;
      name: string;
      username: string;
      identityFile: string;
      storedPrivateKey?: boolean;
      publicKey?: string;
    }
  | {
      kind: "password";
      id: string;
      name: string;
      username: string;
    };

export interface Snippet {
  id: string;
  name: string;
  command: string;
  group: string;
  hostIds?: string[];
  icon?: string;
}
export interface Tunnel {
  id: string;
  name: string;
  hostId: string;
  kind: "local" | "remote" | "dynamic";
  listenPort: number;
  destinationHost: string;
  destinationPort: number;
}
export type GroupIcon =
  | "folder"
  | "server"
  | "database"
  | "cloud"
  | "code"
  | "bookmark";

export interface HostGroup {
  name: string;
  icon: GroupIcon;
  color?: string;
}

export interface LocalTerminal {
  id: string;
  name: string;
  group: string;
  workingDirectory: string;
  startupCommand: string;
  favorite: boolean;
  theme?: ThemeId;
  createdAt?: number;
  lastUsedAt?: number;
}

export interface SerialConnection {
  id: string;
  name: string;
  group: string;
  port: string;
  baudRate: number;
  dataBits: 5 | 6 | 7 | 8;
  stopBits: 1 | 2;
  parity: "none" | "odd" | "even";
  flowControl: "none" | "hardware" | "software";
  charset: "utf8" | "gb18030" | "shiftJis";
  lineEnding: "cr" | "lf" | "crlf";
  localEcho: boolean;
  favorite: boolean;
  theme?: ThemeId;
  createdAt?: number;
  lastUsedAt?: number;
}

export type SavedWorkspaceNode =
  | {
      type: "leaf";
      kind: HostProtocol | "sftp" | "local" | "serial";
      profileId: string;
      title: string;
    }
  | {
      type: "split";
      direction: "row" | "column";
      ratio: number;
      first: SavedWorkspaceNode;
      second: SavedWorkspaceNode;
    };

export interface SavedWorkspace {
  id: string;
  name: string;
  group: string;
  favorite: boolean;
  root: SavedWorkspaceNode;
  focusedIndex: number;
  createdAt?: number;
  lastUsedAt?: number;
}

export interface Workspace {
  version: number;
  hosts: Host[];
  snippets: Snippet[];
  tunnels: Tunnel[];
  groups?: HostGroup[];
  localTerminals?: LocalTerminal[];
  serialConnections?: SerialConnection[];
  savedWorkspaces?: SavedWorkspace[];
  healthScans?: HealthScanTask[];
}
export interface HealthThreshold {
  warning: number;
  critical: number;
}
export interface HealthScanChecks {
  cpu: HealthThreshold | null;
  memory: HealthThreshold | null;
  disk: (HealthThreshold & { mounts: string[] }) | null;
  docker: {
    required: string[];
    ignored: string[];
    restartWarning: number;
    restartWindowSeconds: number;
  } | null;
  nginx: {
    kind: "service" | "container";
    name: string;
    url: string;
    expectedStatus: number;
  } | null;
  ports: number[];
}
export interface HealthScanTask {
  id: string;
  name: string;
  hostIds: string[];
  checks: HealthScanChecks;
  overrides: { hostId: string; checks: HealthScanChecks }[];
}
export interface HealthCheckResult {
  kind: "cpu" | "memory" | "disk" | "docker" | "nginx" | "port";
  name: string;
  status: "normal" | "warning" | "critical" | "unknown" | "unsupported";
  value: number | null;
  unit: string | null;
  detail: string;
}
export interface HealthDockerSample {
  id: string;
  name: string;
  restartCount: number;
  observedAt: number;
}
export interface HealthScanHostResult {
  hostId: string;
  name: string;
  hostname: string;
  port: number;
  credentialName: string | null;
  startedAt: number | null;
  endedAt: number | null;
  status:
    | "queued"
    | "authenticating"
    | "scanning"
    | "completed"
    | "failed"
    | "cancelled"
    | "unsupported";
  checks: HealthCheckResult[];
  docker: HealthDockerSample[];
  error: string | null;
}
export interface HealthScanRun {
  id: string;
  taskId: string;
  taskName: string;
  startedAt: number;
  endedAt: number | null;
  status: "running" | "completed" | "cancelled" | "interrupted";
  hosts: HealthScanHostResult[];
}
export type HealthScanEvent =
  | { type: "host"; runId: string; result: HealthScanHostResult }
  | {
      type: "auth";
      runId: string;
      hostId: string;
      promptId: string;
      prompt: string;
      kind: "confirm" | "secret" | "text";
      error: string | null;
    }
  | { type: "finished"; run: HealthScanRun }
  | { type: "error"; runId: string; message: string };
export interface ConnectionLog {
  id: string;
  hostId: string;
  name: string;
  hostname: string;
  port: number;
  username: string;
  credentialName: string | null;
  startedAt: number;
  connectedAt: number | null;
  endedAt: number | null;
  activeDurationMs: number;
  status: "connecting" | "connected" | "closed" | "failed" | "interrupted";
  info: string;
  exitCode: number | null;
}
export interface VaultConfig {
  url: string;
  mount: string;
  path: string;
  namespace: string;
}
export const emptyWorkspace: Workspace = {
  version: 1,
  hosts: [],
  snippets: [],
  tunnels: [],
};
export const emptyVaultConfig: VaultConfig = {
  url: "",
  mount: "secret",
  path: "termfaro/workspace",
  namespace: "",
};
export function newHost(): Host {
  return {
    id: crypto.randomUUID(),
    name: "",
    hostname: "",
    port: 22,
    username: "",
    group: "",
    tags: [],
    identityFile: "",
    proxyJump: "",
    note: "",
    favorite: false,
  };
}

export function newLocalTerminal(): LocalTerminal {
  return {
    id: crypto.randomUUID(),
    name: "",
    group: "",
    workingDirectory: "",
    startupCommand: "",
    favorite: false,
  };
}

export function newSerialConnection(): SerialConnection {
  return {
    id: crypto.randomUUID(),
    name: "",
    group: "",
    port: "",
    baudRate: 9600,
    dataBits: 8,
    stopBits: 1,
    parity: "none",
    flowControl: "none",
    charset: "utf8",
    lineEnding: "cr",
    localEcho: false,
    favorite: false,
  };
}
