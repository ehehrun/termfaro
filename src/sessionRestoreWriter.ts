import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { SessionRestore } from "./sessionRestore";

interface SessionRestoreWriter {
  reset(directory: string, snapshot: SessionRestore | null): void;
  schedule(snapshot: SessionRestore | null): void;
  flush(): Promise<void>;
}

type Snapshot = SessionRestore | null;

interface RestoreTarget {
  directory: string;
  saved: string;
  latest: { snapshot: Snapshot; serialized: string };
}

export function createSessionRestoreWriter(
  save: (directory: string, snapshot: Snapshot) => Promise<void>,
  onError: (error: unknown) => void,
): SessionRestoreWriter & { dispose(): void } {
  let target: RestoreTarget | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let inFlight: { target: RestoreTarget; done: Promise<void> } | null = null;

  function clearTimer() {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  }

  async function writePending(current: RestoreTarget, drain: boolean) {
    while (target === current) {
      const startsWrite = inFlight === null;
      if (inFlight === null) {
        if (!drain && timer !== null) return;
        const { snapshot, serialized } = current.latest;
        if (serialized === current.saved) return;
        const done = (async () => {
          await save(current.directory, snapshot);
          current.saved = serialized;
        })().finally(() => {
          inFlight = null;
        });
        inFlight = { target: current, done };
      }
      const write = inFlight;
      try {
        await write.done;
      } catch (error) {
        if (write.target === current && target === current) throw error;
      }
      if (startsWrite && !drain) return;
    }
  }

  return {
    reset(directory, snapshot) {
      clearTimer();
      const serialized = JSON.stringify(snapshot);
      target = {
        directory,
        saved: serialized,
        latest: { snapshot, serialized },
      };
    },
    schedule(snapshot) {
      const current = target;
      if (current === null) return;
      const serialized = JSON.stringify(snapshot);
      if (serialized === current.latest.serialized) return;
      current.latest = { snapshot, serialized };
      clearTimer();
      if (serialized === current.saved && inFlight?.target !== current) return;
      timer = setTimeout(() => {
        timer = null;
        void writePending(current, false).catch((error) => {
          if (target === current) onError(error);
        });
      }, 150);
    },
    async flush() {
      clearTimer();
      if (target !== null) await writePending(target, true);
    },
    dispose() {
      clearTimer();
      target = null;
    },
  };
}

export function useSessionRestoreWriter(
  onError: (error: unknown) => void,
): SessionRestoreWriter {
  const errorHandler = useRef(onError);
  errorHandler.current = onError;
  const [writer] = useState(() =>
    createSessionRestoreWriter(
      (expectedDirectory, snapshot) =>
        invoke("save_session_restore", { expectedDirectory, snapshot }),
      (error) => errorHandler.current(error),
    ),
  );
  useEffect(() => writer.dispose, [writer]);
  return writer;
}
