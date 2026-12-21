import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import {
  Activity,
  Edit3,
  Plus,
  Play,
  RefreshCw,
  Square,
  Trash2,
} from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import type { MessageKey } from "../i18n";
import type {
  HealthCheckResult,
  HealthScanEvent,
  HealthScanHostResult,
  HealthScanRun,
  HealthScanTask,
  Workspace,
} from "../types";
import {
  applyHealthScanEvent,
  healthHostConclusion,
  healthMetric,
  newHealthScanTask,
} from "../healthScan";
import { ChoiceField } from "./ChoiceField";
import { HealthScanEditor } from "./HealthScanEditor";
import { Modal } from "./Modal";
import { RightDrawer } from "./RightDrawer";
import { SshAuthDialog, type SshAuthChallenge } from "./SshAuthDialog";
import "./LibraryViews.css";
import "./HealthScansView.css";

interface Props {
  workspace: Workspace;
  active: boolean;
  desktop: boolean;
  directoryRevision: number;
  onSave(workspace: Workspace): Promise<void>;
  onError(message: string): void;
  onNotice?(message: string): void;
  preselectedHostIds?: readonly string[];
  onConsumePreselection?(): void;
}

interface PendingAuth extends SshAuthChallenge {
  runId: string;
  hostId: string;
}
const checkNames = {
  cpu: "CPU",
  memory: "内存",
  disk: "磁盘",
  docker: "Docker",
  nginx: "Nginx",
  port: "端口",
} as const;
const checkLabels = {
  normal: "正常",
  warning: "预警",
  critical: "异常",
  unknown: "未完成",
  unsupported: "不支持",
} as const satisfies Record<HealthCheckResult["status"], MessageKey>;
const hostLabels = {
  queued: "待扫描",
  authenticating: "等待验证",
  scanning: "扫描中",
  completed: "已完成",
  failed: "未完成",
  cancelled: "已取消",
  unsupported: "不支持",
} as const satisfies Record<HealthScanHostResult["status"], MessageKey>;

function upsertRun(runs: HealthScanRun[], run: HealthScanRun) {
  return [run, ...runs.filter((item) => item.id !== run.id)].sort(
    (a, b) => b.startedAt - a.startedAt,
  );
}

export function HealthScansView(props: Props) {
  const {
    workspace,
    active,
    desktop,
    directoryRevision,
    onSave,
    onError,
    preselectedHostIds,
    onConsumePreselection,
  } = props;
  const { t, language } = useI18n();
  const latest = useRef(props);
  latest.current = props;
  const [taskId, setTaskId] = useState("");
  const [runs, setRuns] = useState<HealthScanRun[]>([]);
  const [runId, setRunId] = useState("");
  const [query, setQuery] = useState("");
  const [onlyProblems, setOnlyProblems] = useState(false);
  const [selectedHostId, setSelectedHostId] = useState<string | null>(null);
  const [editor, setEditor] = useState<{
    task: HealthScanTask;
    editing: boolean;
    addedHostIds?: readonly string[];
  } | null>(null);
  const [deleting, setDeleting] = useState<HealthScanTask | null>(null);
  const [busy, setBusy] = useState(false);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState("");
  const [runError, setRunError] = useState("");
  const [auth, setAuth] = useState<PendingAuth | null>(null);
  const lifetime = useRef(0);
  const action = useRef(false);
  const readInFlight = useRef(false);
  const currentRun = useRef<HealthScanRun | null>(null);
  const earlyEvents = useRef<HealthScanEvent[] | null>(null);
  const tasks = workspace.healthScans ?? [];
  const task = tasks.find((item) => item.id === taskId);
  const running = currentRun.current?.status === "running";
  const selectedRun = runs.find((item) => item.id === runId);
  const selectedHost = selectedRun?.hosts.find(
    (item) => item.hostId === selectedHostId,
  );
  const choiceNames = new Map(tasks.map((item) => [item.id, item.name]));
  for (const item of runs)
    if (!choiceNames.has(item.taskId))
      choiceNames.set(item.taskId, item.taskName);
  const taskRuns = runs.filter((item) => item.taskId === taskId);
  const formatter = useMemo(
    () =>
      new Intl.DateTimeFormat(language, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      }),
    [language],
  );

  useLayoutEffect(() => {
    lifetime.current++;
    return () => {
      lifetime.current++;
      const run = currentRun.current;
      if (run !== null && run.status === "running")
        void invoke("cancel_health_scan", { runId: run.id }).catch((cause) =>
          latest.current.onError(String(cause)),
        );
    };
  }, []);

  useLayoutEffect(() => {
    if (!active || !desktop) return;
    void readHistory();
  }, [active, desktop, directoryRevision]);

  useLayoutEffect(() => {
    if (choiceNames.has(taskId)) return;
    const first = tasks[0]?.id ?? runs[0]?.taskId ?? "";
    if (taskId !== first) setTaskId(first);
  }, [tasks, taskId, runs]);

  useLayoutEffect(() => {
    if (runs.some((item) => item.id === runId && item.taskId === taskId))
      return;
    const first = runs.find((item) => item.taskId === taskId);
    const next = first === undefined ? "" : first.id;
    if (runId !== next) setRunId(next);
  }, [runs, taskId, runId]);

  useLayoutEffect(() => {
    if (!active || preselectedHostIds === undefined || running) return;
    const existing = tasks.find((item) => item.id === taskId);
    setEditor(
      existing === undefined
        ? {
            task: newHealthScanTask(t("健康扫描"), preselectedHostIds, tasks),
            editing: false,
            addedHostIds: preselectedHostIds,
          }
        : {
            task: {
              ...existing,
              hostIds: [
                ...new Set([...existing.hostIds, ...preselectedHostIds]),
              ],
            },
            editing: true,
            addedHostIds: preselectedHostIds,
          },
    );
    onConsumePreselection?.();
  }, [active, preselectedHostIds, running]);

  async function readHistory() {
    if (!desktop || readInFlight.current) return;
    const scope = lifetime.current;
    readInFlight.current = true;
    setReading(true);
    setError("");
    try {
      const info = await invoke<{ directory: string }>("get_data_directory");
      if (scope !== lifetime.current) return;
      const history = await invoke<HealthScanRun[]>(
        "list_health_scan_history",
        { expectedDirectory: info.directory },
      );
      if (scope !== lifetime.current) return;
      const current = currentRun.current;
      const next = current === null ? history : upsertRun(history, current);
      setRuns(next);
    } catch (cause) {
      if (scope === lifetime.current)
        setError(t("读取扫描历史失败：{error}", { error: String(cause) }));
    } finally {
      if (scope === lifetime.current) {
        readInFlight.current = false;
        setReading(false);
      }
    }
  }

  function receive(event: HealthScanEvent, scope: number) {
    if (scope !== lifetime.current) return;
    if (earlyEvents.current !== null) {
      earlyEvents.current.push(event);
      return;
    }
    const current = currentRun.current;
    if (current === null) return;
    const eventId = event.type === "finished" ? event.run.id : event.runId;
    if (eventId !== current.id) return;
    if (event.type === "auth") {
      setAuth({
        runId: event.runId,
        hostId: event.hostId,
        promptId: event.promptId,
        prompt: event.prompt,
        kind: event.kind,
        canUseCredential: false,
        ...(event.error === null ? {} : { error: event.error }),
      });
      if (!latest.current.active)
        latest.current.onNotice?.(
          t("健康扫描正在等待身份验证，请返回健康扫描继续。"),
        );
      return;
    }
    if (event.type === "error") {
      setRunError(event.message);
      onError(event.message);
      return;
    }
    if (event.type === "host" && event.result.status !== "authenticating")
      setAuth((current) =>
        current !== null &&
        current.runId === event.runId &&
        current.hostId === event.result.hostId
          ? null
          : current,
      );
    const next = applyHealthScanEvent(current, event);
    currentRun.current = next;
    setRuns((previous) => upsertRun(previous, next));
    if (event.type === "finished") setAuth(null);
  }

  async function start() {
    if (!active || !desktop || task === undefined || action.current || running)
      return;
    const scope = lifetime.current;
    action.current = true;
    setBusy(true);
    setError("");
    setAuth(null);
    setRunError("");
    try {
      const info = await invoke<{ directory: string }>("get_data_directory");
      if (scope !== lifetime.current) return;
      const channel = new Channel<HealthScanEvent>();
      earlyEvents.current = [];
      channel.onmessage = (event) => receive(event, scope);
      const initial = await invoke<HealthScanRun>("start_health_scan", {
        taskId: task.id,
        expectedDirectory: info.directory,
        onEvent: channel,
      });
      if (scope !== lifetime.current) {
        await invoke("cancel_health_scan", { runId: initial.id });
        return;
      }
      currentRun.current = initial;
      setRuns((previous) => upsertRun(previous, initial));
      setTaskId(task.id);
      setRunId(initial.id);
      setSelectedHostId(null);
      const pending = earlyEvents.current;
      earlyEvents.current = null;
      for (const event of pending) receive(event, scope);
    } catch (cause) {
      earlyEvents.current = null;
      if (scope === lifetime.current) setError(String(cause));
    } finally {
      if (scope === lifetime.current) {
        action.current = false;
        setBusy(false);
      }
    }
  }

  async function cancel() {
    const run = currentRun.current;
    if (run === null || run.status !== "running" || action.current) return;
    action.current = true;
    setBusy(true);
    try {
      await invoke("cancel_health_scan", { runId: run.id });
    } catch (cause) {
      setError(String(cause));
    } finally {
      action.current = false;
      setBusy(false);
    }
  }

  async function saveTask(draft: HealthScanTask) {
    if (editor === null) return;
    const current = latest.current.workspace;
    const existing = current.healthScans ?? [];
    if (editor.editing && !existing.some((item) => item.id === draft.id))
      throw new Error(t("扫描任务已被删除，请重新创建。"));
    if (!editor.editing && existing.some((item) => item.id === draft.id))
      throw new Error(t("扫描任务已存在，请重新创建。"));
    await onSave({
      ...current,
      healthScans: editor.editing
        ? existing.map((item) => (item.id === draft.id ? draft : item))
        : [...existing, draft],
    });
    setTaskId(draft.id);
    setRunId("");
  }

  async function removeTask() {
    if (deleting === null || action.current) return;
    action.current = true;
    setBusy(true);
    setError("");
    try {
      const current = latest.current.workspace;
      await onSave({
        ...current,
        healthScans: (current.healthScans ?? []).filter(
          (item) => item.id !== deleting.id,
        ),
      });
      setDeleting(null);
    } catch (cause) {
      setError(String(cause));
    } finally {
      action.current = false;
      setBusy(false);
    }
  }

  function hostLabel(
    host: HealthScanHostResult,
    run: HealthScanRun,
  ): MessageKey {
    if (host.status === "completed") {
      const conclusion = healthHostConclusion(host);
      return conclusion === "cancelled" ? "已取消" : checkLabels[conclusion];
    }
    if (
      run.status !== "running" &&
      ["queued", "authenticating", "scanning"].includes(host.status)
    )
      return "未完成";
    return hostLabels[host.status];
  }

  const visible = (selectedRun === undefined ? [] : selectedRun.hosts).filter(
    (host) =>
      [host.name, host.hostname].some((value) =>
        value.toLocaleLowerCase().includes(query.toLocaleLowerCase()),
      ) &&
      (!onlyProblems || healthHostConclusion(host) !== "normal"),
  );
  function metricCell(
    host: HealthScanHostResult,
    kind: HealthCheckResult["kind"],
  ) {
    const metric = healthMetric(host, kind);
    const incomplete = host.checks.some(
      (check) =>
        check.kind === kind &&
        (check.status === "unknown" || check.status === "unsupported"),
    );
    return metric === null ? (
      "—"
    ) : (
      <span
        className={`health-scan-status ${incomplete && metric.status === "normal" ? "unknown" : metric.status}`}
        title={metric.detail}
      >
        {metric.value!.toFixed(1)}
        {metric.unit}
        {incomplete && ` · ${t("未完成")}`}
      </span>
    );
  }

  return (
    <div className="library-workspace health-scans-view">
      <div className="library-content">
        <div className="library-page">
          <div className="page-intro health-scans-toolbar">
            <ChoiceField
              className="health-scan-task-choice"
              label={t("扫描任务")}
              hideLabel
              placeholder={t("选择扫描任务")}
              value={taskId}
              disabled={busy || running || choiceNames.size === 0}
              options={[...choiceNames].map(([value, label]) => ({
                value,
                label,
              }))}
              onChange={(id) => {
                setTaskId(id);
                const first = runs.find((item) => item.taskId === id);
                setRunId(first === undefined ? "" : first.id);
                setSelectedHostId(null);
              }}
            />
            <div className="health-scans-actions">
              <button
                className="button secondary small"
                disabled={!desktop || busy || running}
                onClick={() =>
                  setEditor({
                    task: newHealthScanTask(t("健康扫描"), [], tasks),
                    editing: false,
                  })
                }
              >
                <Plus size={14} />
                {t("新建任务")}
              </button>
              <button
                className="icon-button"
                disabled={task === undefined || busy || running}
                aria-label={t("编辑扫描任务")}
                title={t("编辑扫描任务")}
                onClick={() => setEditor({ task: task!, editing: true })}
              >
                <Edit3 size={15} />
              </button>
              <button
                className="icon-button"
                disabled={task === undefined || busy || running}
                aria-label={t("删除扫描任务")}
                title={t("删除扫描任务")}
                onClick={() => setDeleting(task!)}
              >
                <Trash2 size={15} />
              </button>
              <button
                className="button primary small"
                disabled={!desktop || task === undefined || busy || running}
                onClick={() => void start()}
              >
                <Play size={13} />
                {t("立即扫描")}
              </button>
              {running && (
                <button
                  className="button secondary small"
                  disabled={busy}
                  onClick={() => void cancel()}
                >
                  <Square size={12} />
                  {t("取消扫描")}
                </button>
              )}
            </div>
          </div>
          {error !== "" && (
            <p className="lv-error" role="alert">
              {error}
            </p>
          )}
          {runError !== "" && (
            <p className="lv-error" role="alert">
              {runError}
            </p>
          )}
          <div className="health-scan-filters">
            <ChoiceField
              className="health-scan-run-choice"
              label={t("扫描历史")}
              hideLabel
              placeholder={t("扫描历史")}
              value={runId}
              disabled={taskRuns.length === 0}
              options={taskRuns.map((item) => ({
                value: item.id,
                label: `${formatter.format(item.startedAt)} · ${t(
                  item.status === "running"
                    ? "扫描中"
                    : item.status === "cancelled"
                      ? "已取消"
                      : item.status === "interrupted"
                        ? "未完成"
                        : "已完成",
                )}`,
              }))}
              onChange={(id) => {
                setRunId(id);
                setSelectedHostId(null);
              }}
            />
            <input
              type="search"
              value={query}
              aria-label={t("搜索主机名称")}
              placeholder={t("搜索主机名称")}
              onChange={(event) => setQuery(event.target.value)}
              autoComplete="off"
            />
            <label className="health-filter-toggle">
              <input
                type="checkbox"
                checked={onlyProblems}
                onChange={(event) => setOnlyProblems(event.target.checked)}
              />
              {t("仅看异常和未完成")}
            </label>
            <button
              className="icon-button"
              aria-label={t("刷新")}
              title={t("刷新")}
              disabled={reading || !desktop}
              onClick={() => void readHistory()}
            >
              {reading ? <LighthouseLoader size={14} /> : <RefreshCw size={14} />}
            </button>
            {selectedRun !== undefined && (
              <span className="health-scan-progress">
                {
                  selectedRun.hosts.filter(
                    (host) =>
                      !["queued", "authenticating", "scanning"].includes(
                        host.status,
                      ),
                  ).length
                }{" "}
                / {selectedRun.hosts.length}
              </span>
            )}
          </div>
          {selectedRun === undefined ? (
            <div className="health-scan-empty">
              <Activity size={26} />
              <p>
                {tasks.length === 0
                  ? t("新建任务并选择主机，开始健康扫描。")
                  : t("选择任务并立即扫描，或查看历史结果。")}
              </p>
            </div>
          ) : (
            <div className="health-scans-table-wrap">
              <table className="health-scans-table">
                <thead>
                  <tr>
                    <th>{t("主机")}</th>
                    <th>CPU</th>
                    <th>{t("内存")}</th>
                    <th>{t("磁盘可用")}</th>
                    <th>{t("服务检查")}</th>
                    <th>{t("结论")}</th>
                  </tr>
                </thead>
                <tbody>
                  {visible.map((host) => {
                    const extras = host.checks.filter((check) =>
                      ["docker", "nginx", "port"].includes(check.kind),
                    );
                    const problems = extras.filter(
                      (check) => check.status !== "normal",
                    );
                    return (
                      <tr key={host.hostId}>
                        <td>
                          <button
                            className="health-scan-host-button"
                            onClick={() => setSelectedHostId(host.hostId)}
                          >
                            <strong>{host.name}</strong>
                            <code>
                              {host.hostname}:{host.port}
                            </code>
                          </button>
                        </td>
                        <td>{metricCell(host, "cpu")}</td>
                        <td>{metricCell(host, "memory")}</td>
                        <td>{metricCell(host, "disk")}</td>
                        <td>
                          {extras.length === 0
                            ? "—"
                            : t("{count} / {total} 项需关注", {
                                count: problems.length,
                                total: extras.length,
                              })}
                        </td>
                        <td>
                          <span
                            className={`health-scan-status ${healthHostConclusion(host)}`}
                          >
                            {t(hostLabel(host, selectedRun))}
                          </span>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
              {visible.length === 0 && (
                <p className="small muted">{t("没有匹配的扫描结果。")}</p>
              )}
            </div>
          )}
        </div>
      </div>
      {editor !== null && (
        <HealthScanEditor
          key={editor.task.id}
          task={editor.task}
          editing={editor.editing}
          active={active}
          hosts={workspace.hosts.filter((host) => (host.protocol ?? "ssh") === "ssh")}
          targetTasks={editor.addedHostIds === undefined ? undefined : tasks}
          onChooseTask={(id) => {
            const ids = editor.addedHostIds!;
            const target = tasks.find((item) => item.id === id);
            setEditor(
              target === undefined
                ? {
                    task: newHealthScanTask(t("健康扫描"), ids, tasks),
                    editing: false,
                    addedHostIds: ids,
                  }
                : {
                    task: {
                      ...target,
                      hostIds: [...new Set([...target.hostIds, ...ids])],
                    },
                    editing: true,
                    addedHostIds: ids,
                  },
            );
          }}
          onSave={saveTask}
          onClose={() => setEditor(null)}
        />
      )}
      {selectedHost !== undefined && selectedRun !== undefined && (
        <RightDrawer
          active={active}
          title={t("扫描详情")}
          onClose={() => setSelectedHostId(null)}
        >
          <div className="drawer-fields health-scan-details">
            <dl>
              <dt>{t("主机")}</dt>
              <dd>{selectedHost.name}</dd>
              <dt>{t("主机地址")}</dt>
              <dd>
                {selectedHost.hostname}:{selectedHost.port}
              </dd>
              <dt>{t("凭据名称")}</dt>
              <dd>
                {selectedHost.credentialName === null
                  ? t("未记录凭据名称")
                  : selectedHost.credentialName}
              </dd>
              <dt>{t("扫描时间")}</dt>
              <dd>
                {selectedHost.startedAt === null
                  ? "—"
                  : formatter.format(selectedHost.startedAt)}
              </dd>
              <dt>{t("结论")}</dt>
              <dd>{t(hostLabel(selectedHost, selectedRun))}</dd>
            </dl>
            {selectedHost.error !== null && (
              <p className="lv-error">{selectedHost.error}</p>
            )}
            {selectedHost.checks.map((check, index) => (
              <section
                className="health-scan-check"
                key={`${check.kind}-${index}`}
              >
                <header>
                  <h3>
                    {check.kind === "cpu" ||
                    check.kind === "docker" ||
                    check.kind === "nginx"
                      ? checkNames[check.kind]
                      : t(checkNames[check.kind])}{" "}
                    · {check.name}
                  </h3>
                  <span className={`health-scan-status ${check.status}`}>
                    {t(checkLabels[check.status])}
                  </span>
                </header>
                {check.value !== null && (
                  <p>
                    {check.value.toFixed(1)}
                    {check.unit}
                  </p>
                )}
                <pre>{check.detail}</pre>
              </section>
            ))}
          </div>
        </RightDrawer>
      )}
      {deleting !== null && (
        <Modal
          open={active}
          preventClose={busy}
          labelledBy="health-delete-title"
          onClose={() => setDeleting(null)}
        >
          <section className="modal compact-modal">
            <h2 id="health-delete-title">{t("删除扫描任务？")}</h2>
            <p>{deleting.name}</p>
            <p className="muted">{t("扫描历史仍会保留。")}</p>
            <footer className="modal-actions">
              <button
                className="button secondary"
                autoFocus
                disabled={busy}
                onClick={() => setDeleting(null)}
              >
                {t("取消")}
              </button>
              <button
                className="button danger"
                disabled={busy}
                onClick={() => void removeTask()}
              >
                {t("删除")}
              </button>
            </footer>
          </section>
        </Modal>
      )}
      {auth !== null && active && (
        <SshAuthDialog
          key={auth.promptId}
          challenge={auth}
          hostName={
            currentRun.current?.hosts.find(
              (host) => host.hostId === auth.hostId,
            )?.name ?? auth.hostId
          }
          onAnswer={async (answer) => {
            await invoke("answer_health_scan_auth", {
              runId: auth.runId,
              hostId: auth.hostId,
              promptId: auth.promptId,
              answer,
            });
            setAuth((current) =>
              current?.promptId === auth.promptId ? null : current,
            );
          }}
        />
      )}
    </div>
  );
}
