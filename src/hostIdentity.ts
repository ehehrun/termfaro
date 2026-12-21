import type { Host } from "./types";

export function isDirectSsh(host: Host): boolean {
  return (
    (host.protocol ?? "ssh") === "ssh" &&
    host.jumpserver === undefined &&
    host.jumpserverMenu !== true &&
    host.proxyJump === ""
  );
}

export function sameHostConnection(left: Host, right: Host): boolean {
  return (
    (left.protocol ?? "ssh") === (right.protocol ?? "ssh") &&
    left.hostname === right.hostname &&
    left.port === right.port &&
    left.username === right.username &&
    left.identityFile === right.identityFile &&
    left.credentialId === right.credentialId &&
    left.proxyJump === right.proxyJump &&
    (left.jumpserverMenu === true) === (right.jumpserverMenu === true) &&
    left.jumpserver?.asset === right.jumpserver?.asset &&
    left.jumpserver?.username === right.jumpserver?.username
  );
}
