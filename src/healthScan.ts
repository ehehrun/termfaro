import type {
  HealthCheckResult,
  HealthScanChecks,
  HealthScanEvent,
  HealthScanHostResult,
  HealthScanRun,
  HealthScanTask,
} from "./types";
import type { MessageKey } from "./i18n";

export function newHealthScanChecks(): HealthScanChecks {
  return {
    cpu: { warning: 85, critical: 95 },
    memory: { warning: 85, critical: 95 },
    disk: { warning: 15, critical: 5, mounts: [] },
    docker: null,
    nginx: null,
    ports: [],
  };
}

export function newHealthScanTask(
  baseName: string,
  hostIds: readonly string[] = [],
  tasks: readonly HealthScanTask[] = [],
): HealthScanTask {
  const names = new Set(tasks.map((task) => task.name));
  let number = 1;
  while (names.has(`${baseName} ${number}`)) number++;
  return {
    id: crypto.randomUUID(),
    name: `${baseName} ${number}`,
    hostIds: [...new Set(hostIds)],
    checks: newHealthScanChecks(),
    overrides: [],
  };
}

export function healthScanDraftError(task: HealthScanTask): MessageKey | null {
  if (task.name.trim() === "") return "请填写扫描任务名称。";
  if (task.hostIds.length === 0) return "请选择需要扫描的主机。";
  for (const checks of [
    task.checks,
    ...task.overrides.map((item) => item.checks),
  ]) {
    if (
      checks.cpu === null &&
      checks.memory === null &&
      checks.disk === null &&
      checks.docker === null &&
      checks.nginx === null &&
      checks.ports.length === 0
    )
      return "请至少启用一项检查。";
    for (const [kind, threshold] of [
      ["cpu", checks.cpu],
      ["memory", checks.memory],
      ["disk", checks.disk],
    ] as const) {
      if (threshold === null) continue;
      const { warning, critical } = threshold;
      if (
        !Number.isFinite(warning) ||
        !Number.isFinite(critical) ||
        warning < 0 ||
        critical < 0 ||
        warning > 100 ||
        critical > 100 ||
        (kind === "disk" ? critical > warning : critical < warning)
      )
        return "阈值须在 0–100 之间，严重阈值应比预警阈值更严格。";
    }
  }
  return null;
}

export function applyHealthScanEvent(
  run: HealthScanRun,
  event: HealthScanEvent,
) {
  if (event.type === "finished")
    return event.run.id === run.id ? event.run : run;
  if (event.runId !== run.id || event.type !== "host") return run;
  return {
    ...run,
    hosts: run.hosts.map((host) =>
      host.hostId === event.result.hostId ? event.result : host,
    ),
  };
}

export function healthHostConclusion(host: HealthScanHostResult) {
  if (host.status === "unsupported") return "unsupported" as const;
  if (host.status === "cancelled") return "cancelled" as const;
  if (host.status !== "completed") return "unknown" as const;
  if (host.checks.some((check) => check.status === "critical"))
    return "critical" as const;
  if (host.checks.some((check) => check.status === "warning"))
    return "warning" as const;
  if (
    host.checks.length === 0 ||
    host.checks.some(
      (check) => check.status === "unknown" || check.status === "unsupported",
    )
  )
    return "unknown" as const;
  return "normal" as const;
}

export function healthMetric(
  host: HealthScanHostResult,
  kind: HealthCheckResult["kind"],
) {
  const values = host.checks.filter(
    (check) => check.kind === kind && check.value !== null,
  );
  if (values.length === 0) return null;
  return kind === "disk"
    ? values.reduce((lowest, check) =>
        check.value! < lowest.value! ? check : lowest,
      )
    : values[0];
}

export function replaceHealthChecks(
  task: HealthScanTask,
  hostId: string | null,
  checks: HealthScanChecks,
): HealthScanTask {
  if (hostId === null) return { ...task, checks };
  const existing = task.overrides.some((item) => item.hostId === hostId);
  return {
    ...task,
    overrides: existing
      ? task.overrides.map((item) =>
          item.hostId === hostId ? { ...item, checks } : item,
        )
      : [...task.overrides, { hostId, checks }],
  };
}
