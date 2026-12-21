import { useRef, useState, type FormEvent } from "react";
import { Plus, Save, Server, X } from "lucide-react";
import { useI18n } from "../I18nContext";
import type { HealthScanChecks, HealthScanTask, Host } from "../types";
import {
  healthScanDraftError,
  newHealthScanChecks,
  replaceHealthChecks,
} from "../healthScan";
import { ChoiceField } from "./ChoiceField";
import { HostIcon } from "./HostIcon";
import { RightDrawer } from "./RightDrawer";
import "./HealthScanEditor.css";

interface Props {
  task: HealthScanTask;
  hosts: readonly Host[];
  active: boolean;
  editing: boolean;
  targetTasks?: readonly HealthScanTask[];
  onChooseTask?(id: string): void;
  onSave(task: HealthScanTask): Promise<void>;
  onClose(): void;
}

function lines(value: string) {
  return value.split("\n").filter((line) => line !== "");
}

function CheckFields({
  checks,
  onChange,
}: {
  checks: HealthScanChecks;
  onChange(checks: HealthScanChecks): void;
}) {
  const { t } = useI18n();
  const defaults = newHealthScanChecks();
  return (
    <>
      <section className="health-scan-section">
        <header>{t("基础指标")}</header>
        <table className="health-thresholds">
          <thead>
            <tr>
              <th>{t("检查项")}</th>
              <th>{t("预警阈值（%）")}</th>
              <th>{t("严重阈值（%）")}</th>
            </tr>
          </thead>
          <tbody>
            {(["cpu", "memory", "disk"] as const).map((kind) => {
              const value = checks[kind];
              const label =
                kind === "cpu"
                  ? "CPU"
                  : kind === "memory"
                    ? t("内存")
                    : t("磁盘");
              return (
                <tr key={kind}>
                  <td>
                    <label className="health-check-toggle">
                      <input
                        type="checkbox"
                        checked={value !== null}
                        onChange={(event) =>
                          onChange({
                            ...checks,
                            [kind]: event.target.checked
                              ? defaults[kind]
                              : null,
                          })
                        }
                      />
                      {label}
                    </label>
                  </td>
                  <td>
                    {value !== null && (
                      <input
                        type="number"
                        min="0"
                        max="100"
                        step="any"
                        aria-label={`${label} · ${t("预警阈值（%）")}`}
                        value={value.warning}
                        onChange={(event) =>
                          onChange({
                            ...checks,
                            [kind]: {
                              ...value,
                              warning: Number(event.target.value),
                            },
                          })
                        }
                      />
                    )}
                  </td>
                  <td>
                    {value !== null && (
                      <input
                        type="number"
                        min="0"
                        max="100"
                        step="any"
                        aria-label={`${label} · ${t("严重阈值（%）")}`}
                        value={value.critical}
                        onChange={(event) =>
                          onChange({
                            ...checks,
                            [kind]: {
                              ...value,
                              critical: Number(event.target.value),
                            },
                          })
                        }
                      />
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        <p className="small muted">
          {t("CPU、内存按已用比例判断，磁盘按可用比例判断。")}
        </p>
        {checks.disk !== null && (
          <label>
            {t("关注的挂载点")}
            <textarea
              key="mounts"
              defaultValue={checks.disk.mounts.join("\n")}
              placeholder={t("每行一个；留空检查全部实际挂载点。")}
              onChange={(event) =>
                onChange({
                  ...checks,
                  disk: { ...checks.disk!, mounts: lines(event.target.value) },
                })
              }
              spellCheck={false}
            />
          </label>
        )}
      </section>
      <section className="health-scan-section">
        <label className="health-check-toggle">
          <input
            type="checkbox"
            checked={checks.docker !== null}
            onChange={(event) =>
              onChange({
                ...checks,
                docker: event.target.checked
                  ? {
                      required: [],
                      ignored: [],
                      restartWarning: 3,
                      restartWindowSeconds: 300,
                    }
                  : null,
              })
            }
          />
          Docker
        </label>
        {checks.docker !== null && (
          <div className="health-check-fields">
            <label>
              {t("必须运行的容器")}
              <textarea
                defaultValue={checks.docker.required.join("\n")}
                placeholder={t("每行一个容器名称")}
                onChange={(event) =>
                  onChange({
                    ...checks,
                    docker: {
                      ...checks.docker!,
                      required: lines(event.target.value),
                    },
                  })
                }
                spellCheck={false}
              />
            </label>
            <label>
              {t("忽略的容器")}
              <textarea
                defaultValue={checks.docker.ignored.join("\n")}
                placeholder={t("每行一个容器名称")}
                onChange={(event) =>
                  onChange({
                    ...checks,
                    docker: {
                      ...checks.docker!,
                      ignored: lines(event.target.value),
                    },
                  })
                }
                spellCheck={false}
              />
            </label>
            <div className="health-check-pair">
              <label>
                {t("重启次数预警")}
                <input
                  type="number"
                  min="1"
                  max="1000000"
                  value={checks.docker.restartWarning}
                  onChange={(event) =>
                    onChange({
                      ...checks,
                      docker: {
                        ...checks.docker!,
                        restartWarning: Number(event.target.value),
                      },
                    })
                  }
                />
              </label>
              <label>
                {t("观察窗口（秒）")}
                <input
                  type="number"
                  min="1"
                  max="86400"
                  value={checks.docker.restartWindowSeconds}
                  onChange={(event) =>
                    onChange({
                      ...checks,
                      docker: {
                        ...checks.docker!,
                        restartWindowSeconds: Number(event.target.value),
                      },
                    })
                  }
                />
              </label>
            </div>
            <p className="small muted">
              {t("首次扫描或观察间隔不足时，重启频率显示为观察不足。")}
            </p>
          </div>
        )}
      </section>
      <section className="health-scan-section">
        <label className="health-check-toggle">
          <input
            type="checkbox"
            checked={checks.nginx !== null}
            onChange={(event) =>
              onChange({
                ...checks,
                nginx: event.target.checked
                  ? {
                      kind: "service",
                      name: "nginx",
                      url: "",
                      expectedStatus: 200,
                    }
                  : null,
              })
            }
          />
          Nginx
        </label>
        {checks.nginx !== null && (
          <div className="health-check-fields">
            <ChoiceField
              label={t("运行方式")}
              value={checks.nginx.kind}
              options={[
                { value: "service", label: t("系统服务") },
                { value: "container", label: t("Docker 容器") },
              ]}
              onChange={(kind) =>
                onChange({ ...checks, nginx: { ...checks.nginx!, kind } })
              }
            />
            <label>
              {checks.nginx.kind === "service"
                ? t("服务名称")
                : t("容器名称")}
              <input
                value={checks.nginx.name}
                onChange={(event) =>
                  onChange({
                    ...checks,
                    nginx: { ...checks.nginx!, name: event.target.value },
                  })
                }
                autoComplete="off"
                spellCheck={false}
              />
            </label>
            <label>
              {t("HTTP 健康检查地址")}
              <input
                value={checks.nginx.url}
                placeholder="http://127.0.0.1/health"
                onChange={(event) =>
                  onChange({
                    ...checks,
                    nginx: { ...checks.nginx!, url: event.target.value },
                  })
                }
                autoComplete="off"
                spellCheck={false}
              />
            </label>
            {checks.nginx.url !== "" && (
              <label>
                {t("期望 HTTP 状态码")}
                <input
                  type="number"
                  min="100"
                  max="599"
                  value={checks.nginx.expectedStatus}
                  onChange={(event) =>
                    onChange({
                      ...checks,
                      nginx: {
                        ...checks.nginx!,
                        expectedStatus: Number(event.target.value),
                      },
                    })
                  }
                />
              </label>
            )}
          </div>
        )}
      </section>
      <section className="health-scan-section">
        <header>
          {t("TCP 监听端口")}
          <button
            className="button secondary small"
            type="button"
            onClick={() =>
              onChange({ ...checks, ports: [...checks.ports, 80] })
            }
          >
            <Plus size={13} />
            {t("添加端口")}
          </button>
        </header>
        <div className="health-port-list">
          {checks.ports.map((port, index) => (
            <div key={index} className="health-port-row">
              <input
                type="number"
                min="1"
                max="65535"
                value={port}
                aria-label={t("TCP 监听端口")}
                onChange={(event) =>
                  onChange({
                    ...checks,
                    ports: checks.ports.map((value, position) =>
                      position === index ? Number(event.target.value) : value,
                    ),
                  })
                }
              />
              <button
                type="button"
                className="icon-button"
                aria-label={t("移除端口")}
                onClick={() =>
                  onChange({
                    ...checks,
                    ports: checks.ports.filter(
                      (_, position) => position !== index,
                    ),
                  })
                }
              >
                <X size={14} />
              </button>
            </div>
          ))}
        </div>
      </section>
    </>
  );
}

export function HealthScanEditor({
  task,
  hosts,
  active,
  editing,
  targetTasks,
  onChooseTask,
  onSave,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(task);
  const [query, setQuery] = useState("");
  const [group, setGroup] = useState("");
  const [target, setTarget] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inFlight = useRef(false);
  const selected = new Set(draft.hostIds);
  const available = new Map(hosts.map((host) => [host.id, host]));
  const missing = draft.hostIds.filter((id) => !available.has(id));
  const groups = [
    ...new Set(hosts.map((host) => host.group).filter((name) => name !== "")),
  ].sort();
  const visible = hosts.filter((host) =>
    host.name.toLocaleLowerCase().includes(query.toLocaleLowerCase()),
  );
  const override =
    target === null
      ? undefined
      : draft.overrides.find((item) => item.hostId === target);
  const checks = target === null ? draft.checks : override?.checks;

  function selectHost(id: string, checked: boolean) {
    setDraft((current) => ({
      ...current,
      hostIds: checked
        ? [...current.hostIds, id]
        : current.hostIds.filter((value) => value !== id),
      overrides: checked
        ? current.overrides
        : current.overrides.filter((item) => item.hostId !== id),
    }));
    if (!checked && target === id) setTarget(null);
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!active || inFlight.current) return;
    const problem = healthScanDraftError(draft);
    if (problem !== null) {
      setError(t(problem));
      return;
    }
    inFlight.current = true;
    setBusy(true);
    setError("");
    try {
      await onSave(draft);
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  }

  return (
    <RightDrawer
      active={active}
      title={editing ? t("编辑扫描任务") : t("新建扫描任务")}
      preventClose={busy}
      onClose={onClose}
    >
      <form
        className="drawer-form health-scan-editor"
        noValidate
        onSubmit={(event) => void save(event)}
      >
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={busy}>
            {targetTasks !== undefined && onChooseTask !== undefined && (
              <ChoiceField
                label={t("目标任务")}
                value={editing ? task.id : ""}
                options={[
                  { value: "", label: t("新建扫描任务") },
                  ...targetTasks.map((item) => ({
                    value: item.id,
                    label: item.name,
                  })),
                ]}
                onChange={onChooseTask}
              />
            )}
            <label>
              {t("任务名称")}
              <input
                autoFocus
                value={draft.name}
                maxLength={160}
                onChange={(event) =>
                  setDraft({ ...draft, name: event.target.value })
                }
                autoComplete="off"
              />
            </label>
            <section className="health-scan-section">
              <header>
                <span>
                  {t("扫描主机")} · {draft.hostIds.length}
                </span>
                <button
                  type="button"
                  className="button secondary small"
                  onClick={() => {
                    setDraft({
                      ...draft,
                      hostIds: [
                        ...new Set([
                          ...draft.hostIds,
                          ...hosts.map((host) => host.id),
                        ]),
                      ],
                    });
                  }}
                >
                  {t("全部主机")}
                </button>
              </header>
              <div className="health-scan-host-tools">
                <input
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder={t("搜索主机名称")}
                  aria-label={t("搜索主机名称")}
                />
                <ChoiceField
                  className="health-scan-group-choice"
                  label={t("按分组选择")}
                  hideLabel
                  value={group}
                  options={[
                    { value: "", label: t("按分组选择") },
                    ...groups.map((name) => ({ value: name, label: name })),
                  ]}
                  onChange={setGroup}
                />
                <button
                  type="button"
                  className="button secondary small"
                  disabled={group === ""}
                  onClick={() =>
                    setDraft({
                      ...draft,
                      hostIds: [
                        ...new Set([
                          ...draft.hostIds,
                          ...hosts
                            .filter((host) => host.group === group)
                            .map((host) => host.id),
                        ]),
                      ],
                    })
                  }
                >
                  {t("添加")}
                </button>
              </div>
              <div className="health-scan-host-list">
                {missing.map((id) => (
                  <div key={id} className="health-scan-missing-host">
                    <span>{t("不可用主机 {id}", { id })}</span>
                    <button
                      type="button"
                      className="icon-button"
                      onClick={() => selectHost(id, false)}
                      aria-label={t("移除主机绑定 {id}", { id })}
                    >
                      <X size={14} />
                    </button>
                  </div>
                ))}
                {visible.map((host) => (
                  <label
                    className={`health-scan-host-row${selected.has(host.id) ? " is-selected" : ""}`}
                    key={host.id}
                  >
                    <input
                      type="checkbox"
                      checked={selected.has(host.id)}
                      onChange={(event) =>
                        selectHost(host.id, event.target.checked)
                      }
                    />
                    <span className="health-scan-host-icon">
                      {host.icon === undefined &&
                      host.detectedIcon === undefined ? (
                        <Server size={15} />
                      ) : (
                        <HostIcon
                          icon={host.icon ?? host.detectedIcon!}
                          size={15}
                        />
                      )}
                    </span>
                    <span className="health-scan-host-name">{host.name}</span>
                    {(host.jumpserver !== undefined || host.jumpserverMenu === true) && (
                      <small>{t("JumpServer 暂不支持")}</small>
                    )}
                  </label>
                ))}
                {visible.length === 0 && (
                  <p className="small muted">{t("没有匹配的主机。")}</p>
                )}
              </div>
            </section>
            <section className="health-scan-section health-scan-override">
              <header>{t("检查设置")}</header>
              <ChoiceField
                label={t("检查设置")}
                hideLabel
                value={target === null ? "" : target}
                options={[
                  { value: "", label: t("任务默认设置") },
                  ...draft.hostIds.map((id) => ({
                    value: id,
                    label: available.get(id)?.name ?? id,
                  })),
                ]}
                onChange={(id) => setTarget(id === "" ? null : id)}
              />
              {target !== null && (
                <div className="health-override-actions">
                  {override === undefined ? (
                    <button
                      type="button"
                      className="button secondary small"
                      onClick={() =>
                        setDraft(
                          replaceHealthChecks(
                            draft,
                            target,
                            structuredClone(draft.checks),
                          ),
                        )
                      }
                    >
                      {t("单独设置")}
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="button secondary small"
                      onClick={() =>
                        setDraft({
                          ...draft,
                          overrides: draft.overrides.filter(
                            (item) => item.hostId !== target,
                          ),
                        })
                      }
                    >
                      {t("跟随任务设置")}
                    </button>
                  )}
                </div>
              )}
            </section>
            {checks !== undefined && (
              <CheckFields
                key={target === null ? "default" : target}
                checks={checks}
                onChange={(next) =>
                  setDraft(replaceHealthChecks(draft, target, next))
                }
              />
            )}
            {target !== null && checks === undefined && (
              <p className="small muted">{t("此主机跟随任务默认检查设置。")}</p>
            )}
          </fieldset>
          {error !== "" && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
        </div>
        <footer className="drawer-actions">
          <button
            className="button secondary"
            type="button"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button className="button primary" type="submit" disabled={busy}>
            <Save size={14} />
            {busy ? t("保存中…") : t("保存任务")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}
