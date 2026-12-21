import type { ThemeId } from "./appTheme";
import type { Session } from "./sessionTypes";
import type { Host, LocalTerminal, SerialConnection } from "./types";

export function sessionTheme(session: Session, defaultTheme: ThemeId): ThemeId {
  const hostTheme =
    session.request.kind === "local"
      ? session.request.profile?.theme
      : session.request.kind === "serial"
        ? session.request.profile.theme
        : session.request.host.theme;
  return session.theme ?? hostTheme ?? defaultTheme;
}

export function updateHostThemes(
  sessions: Session[],
  hosts: Host[],
  directoryRevision: number,
  localTerminals: LocalTerminal[] = [],
  serialConnections: SerialConnection[] = [],
): Session[] {
  if (
    sessions.length === 0 ||
    (hosts.length === 0 &&
      localTerminals.length === 0 &&
      serialConnections.length === 0)
  )
    return sessions;
  const byId = new Map(hosts.map((host) => [host.id, host]));
  const localById = new Map(
    localTerminals.map((profile) => [profile.id, profile]),
  );
  const serialById = new Map(
    serialConnections.map((profile) => [profile.id, profile]),
  );
  let changed = false;
  const updated = sessions.map((session) => {
    const request = session.request;
    if (session.directoryRevision !== directoryRevision) return session;
    if (request.kind === "serial") {
      const profile = serialById.get(request.profile.id);
      if (profile === undefined || profile.theme === request.profile.theme)
        return session;
      changed = true;
      return {
        ...session,
        request: {
          ...request,
          profile: { ...request.profile, theme: profile.theme },
        },
      };
    }
    if (request.kind === "local") {
      if (request.profile === undefined) return session;
      const profile = localById.get(request.profile.id);
      if (profile === undefined || profile.theme === request.profile.theme)
        return session;
      changed = true;
      return {
        ...session,
        request: {
          ...request,
          profile: { ...request.profile, theme: profile.theme },
        },
      };
    }
    const host = byId.get(request.host.id);
    if (host === undefined || request.host.theme === host.theme) return session;
    changed = true;
    return {
      ...session,
      request: { ...request, host: { ...request.host, theme: host.theme } },
    };
  });
  return changed ? updated : sessions;
}
