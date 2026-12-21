import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { FileClock, Info, Plug, RefreshCw, Search } from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import type { MessageKey } from "../i18n";
import type { ConnectionLog, Host } from "../types";
import {
  connectionLogAddress,
  connectionLogDurationMs,
  connectionLogIsActive,
  formatConnectionDuration,
  matchesConnectionLog,
  sortedConnectionLogs,
} from "../connectionLogs";
import { RightDrawer } from "./RightDrawer";
import { CardMenu } from "./CardMenu";
import { ChoiceField } from "./ChoiceField";
import "./LibraryViews.css";
import "./ConnectionLogsView.css";

const statusLabels = {
  connecting: "连接中",
  connected: "已连接",
  closed: "已断开",
  failed: "连接失败",
  interrupted: "记录中断",
} as const satisfies Record<ConnectionLog["status"], MessageKey>;

function Duration({
  record,
  active,
  observedAt,
}: {
  record: ConnectionLog;
  active: boolean;
  observedAt: number;
}) {
  const { t } = useI18n();
  const [elapsed, setElapsed] = useState(0);
  useLayoutEffect(() => {
    setElapsed(0);
    if (!active || !connectionLogIsActive(record)) return;
    const timer = setInterval(
      () => setElapsed(performance.now() - observedAt),
      1000,
    );
    return () => clearInterval(timer);
  }, [record, active, observedAt]);
  return (
    <span className="connection-log-duration">
      {record.status === "interrupted"
        ? record.connectedAt === null
          ? "—"
          : t("至少 {duration}", {
              duration: formatConnectionDuration(record.activeDurationMs),
            })
        : formatConnectionDuration(connectionLogDurationMs(record, elapsed))}
    </span>
  );
}

export function ConnectionLogsView({
  active,
  desktop,
  hosts: savedHosts,
  canConnect,
  onConnect,
}: {
  active: boolean;
  desktop: boolean;
  hosts: readonly Host[];
  canConnect: boolean;
  onConnect(hostId: string): void;
}) {
  const { t, language } = useI18n();
  const [records, setRecords] = useState<ConnectionLog[] | null>(null);
  const [query, setQuery] = useState("");
  const [hostId, setHostId] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [visibleCount, setVisibleCount] = useState(100);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [listenerError, setListenerError] = useState("");
  const [observedAt, setObservedAt] = useState(0);
  const [menuId, setMenuId] = useState<string | null>(null);
  const menuTrigger = useRef<HTMLButtonElement | null>(null);
  const menuIdAttribute = useId();
  const generation = useRef(0);
  const inFlight = useRef(false);
  const reread = useRef(false);
  const requestRead = useRef<() => void>(() => {});

  function read() {
    if (!active || !desktop) return;
    if (inFlight.current) {
      reread.current = true;
      return;
    }
    const scope = generation.current;
    inFlight.current = true;
    setPending(true);
    setError("");
    void (async () => {
      try {
        do {
          reread.current = false;
          const next = await invoke<ConnectionLog[]>("list_connection_logs");
          if (scope !== generation.current) return;
          setObservedAt(performance.now());
          setRecords(next);
        } while (reread.current);
      } catch (cause) {
        if (scope === generation.current)
          setError(t("读取连接记录失败：{error}", { error: String(cause) }));
      } finally {
        if (scope === generation.current) {
          inFlight.current = false;
          setPending(false);
        }
      }
    })();
  }
  requestRead.current = read;

  function openDetails(id: string) {
    setMenuId(null);
    setSelectedId(id);
    read();
  }

  useLayoutEffect(() => {
    if (!active || !desktop) return;
    const scope = ++generation.current;
    setPending(false);
    setListenerError("");
    let detach: (() => void) | undefined;
    void listen("connection-logs-changed", () => {
      if (scope === generation.current) requestRead.current();
    })
      .then((unlisten) => {
        if (scope !== generation.current) {
          unlisten();
          return;
        }
        detach = unlisten;
        requestRead.current();
      })
      .catch((cause) => {
        if (scope === generation.current)
          setListenerError(
            t("连接日志监听失败：{error}", { error: String(cause) }),
          );
      });
    return () => {
      generation.current++;
      inFlight.current = false;
      reread.current = false;
      detach?.();
    };
  }, [active, desktop]);

  const sorted = useMemo(
    () => (records === null ? [] : sortedConnectionLogs(records)),
    [records],
  );
  const hosts = useMemo(() => {
    const byId = new Map<string, ConnectionLog>();
    for (const record of sorted)
      if (!byId.has(record.hostId)) byId.set(record.hostId, record);
    return [...byId.values()];
  }, [sorted]);
  const filtered = useMemo(
    () =>
      sorted.filter(
        (record) =>
          (hostId === "" || record.hostId === hostId) &&
          matchesConnectionLog(record, query),
      ),
    [sorted, hostId, query],
  );
  const selected = sorted.find((record) => record.id === selectedId);
  const menuRecord = filtered
    .slice(0, visibleCount)
    .find((record) => record.id === menuId);
  const menuHost =
    menuRecord === undefined
      ? undefined
      : savedHosts.find((host) => host.id === menuRecord.hostId);
  useLayoutEffect(() => {
    if (!active || !desktop || menuRecord === undefined) setMenuId(null);
  }, [active, desktop, menuRecord]);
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
  const clockActive =
    active && desktop && !pending && error === "" && listenerError === "";

  function credentialLabel(record: ConnectionLog) {
    if (record.credentialName !== null) return record.credentialName;
    return t(
      record.status === "connected" || record.status === "closed"
        ? "未绑定凭据"
        : "未记录凭据名称",
    );
  }

  return (
    <div className="library-workspace connection-logs-view">
      <div className="library-content">
        <div className="library-page">
          <div className="page-intro connection-logs-toolbar">
            <h2 className="library-heading">
              {t("日志")}
              {records !== null && (
                <span title={t("仅保留最近 1000 条连接记录")}>
                  {filtered.length}
                </span>
              )}
            </h2>
            <ChoiceField
              className="connection-logs-host-filter"
              label={t("主机")}
              hideLabel
              value={hostId}
              disabled={!active || !desktop}
              options={[
                { value: "", label: t("全部主机") },
                ...(hostId !== "" &&
                !hosts.some((record) => record.hostId === hostId)
                  ? [{ value: hostId, label: t("所选主机暂无记录") }]
                  : []),
                ...hosts.map((record) => ({
                  value: record.hostId,
                  label: `${record.name} · ${record.hostname}`,
                })),
              ]}
              onChange={(id) => {
                setHostId(id);
                setVisibleCount(100);
              }}
            />
            <div className="connection-logs-search">
              <Search size={15} aria-hidden="true" />
              <input
                type="search"
                value={query}
                placeholder={t("搜索主机、地址或凭据")}
                aria-label={t("搜索主机、地址或凭据")}
                disabled={!active || !desktop}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setVisibleCount(100);
                }}
              />
            </div>
            <button
              type="button"
              className="button secondary small"
              disabled={!active || !desktop || pending}
              onClick={read}
            >
              {pending ? <LighthouseLoader size={14} /> : <RefreshCw size={14} />}
              {t("刷新")}
            </button>
          </div>

          {!desktop ? (
            <p className="small muted">
              {t("请在 Termfaro 桌面应用中查看连接日志。")}
            </p>
          ) : (
            <>
              {error !== "" && (
                <p className="lv-error" role="alert">
                  {error}
                </p>
              )}
              {listenerError !== "" && (
                <p className="lv-error" role="alert">
                  {listenerError}
                </p>
              )}
              {pending && (
                <p className="connection-logs-status small muted" role="status">
                  {t("正在读取连接记录…")}
                </p>
              )}
              {records !== null && records.length === 0 ? (
                <div className="connection-logs-empty">
                  <FileClock size={24} aria-hidden="true" />
                  <h2>{t("尚无连接记录")}</h2>
                  <p>{t("连接主机后，记录会显示在这里。")}</p>
                </div>
              ) : records !== null && filtered.length === 0 ? (
                <p className="small muted">{t("没有匹配的连接记录。")}</p>
              ) : records !== null ? (
                <div className="connection-logs-table-wrap" aria-busy={pending}>
                  <table className="connection-logs-table">
                    <thead>
                      <tr>
                        <th scope="col">{t("连接时间")}</th>
                        <th scope="col">{t("主机")}</th>
                        <th scope="col">{t("凭据名称")}</th>
                        <th scope="col">{t("活跃时长")}</th>
                        <th scope="col">{t("状态")}</th>
                        <th scope="col">
                          <span className="sr-only">{t("连接详情")}</span>
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {filtered.slice(0, visibleCount).map((record) => (
                        <tr key={record.id}>
                          <td>
                            <time
                              dateTime={new Date(
                                record.startedAt,
                              ).toISOString()}
                            >
                              {formatter.format(record.startedAt)}
                            </time>
                          </td>
                          <td>
                            <button
                              className="connection-log-host"
                              type="button"
                              onClick={() => openDetails(record.id)}
                              onContextMenu={(event) => {
                                event.preventDefault();
                                event.stopPropagation();
                                if (!active || !desktop) return;
                                menuTrigger.current = event.currentTarget;
                                setMenuId(record.id);
                              }}
                            >
                              <strong title={record.name}>{record.name}</strong>
                              <code title={connectionLogAddress(record)}>
                                {connectionLogAddress(record)}
                              </code>
                            </button>
                          </td>
                          <td>
                            <span
                              className="connection-log-credential"
                              title={credentialLabel(record)}
                            >
                              {credentialLabel(record)}
                            </span>
                          </td>
                          <td>
                            <Duration
                              record={record}
                              active={clockActive}
                              observedAt={observedAt}
                            />
                          </td>
                          <td>
                            <span
                              className={`connection-log-state ${record.status}`}
                            >
                              {t(statusLabels[record.status])}
                            </span>
                          </td>
                          <td>
                            <button
                              className="icon-button"
                              type="button"
                              aria-label={t("查看 {name} 的连接记录", {
                                name: record.name,
                              })}
                              onClick={() => openDetails(record.id)}
                            >
                              <Info size={15} />
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  {filtered.length > visibleCount && (
                    <button
                      type="button"
                      className="button secondary small connection-logs-more"
                      onClick={() => setVisibleCount((count) => count + 100)}
                    >
                      {t("加载更多")}
                    </button>
                  )}
                </div>
              ) : null}
            </>
          )}
        </div>
      </div>

      {menuRecord !== undefined && active && desktop && (
        <CardMenu
          key={menuRecord.id}
          anchor={menuTrigger}
          id={menuIdAttribute}
          label={t("{name} 更多操作", { name: menuRecord.name })}
          onClose={() => setMenuId(null)}
        >
          <button
            type="button"
            role="menuitem"
            disabled={!canConnect || menuHost === undefined}
            title={
              menuHost === undefined
                ? t("主机已被删除，请重新选择。")
                : undefined
            }
            onClick={() => {
              setMenuId(null);
              onConnect(menuRecord.hostId);
            }}
          >
            <Plug size={14} />
            {t("连接")}
          </button>
        </CardMenu>
      )}

      {selected !== undefined && (
        <RightDrawer
          title={t("连接详情")}
          active={active && desktop}
          onClose={() => setSelectedId(null)}
        >
          <div className="drawer-fields connection-log-details">
            <dl>
              <div>
                <dt>{t("主机")}</dt>
                <dd>{selected.name}</dd>
              </div>
              <div>
                <dt>{t("主机地址")}</dt>
                <dd>
                  <code>{connectionLogAddress(selected)}</code>
                </dd>
              </div>
              <div>
                <dt>{t("凭据名称")}</dt>
                <dd>{credentialLabel(selected)}</dd>
              </div>
              <div>
                <dt>{t("状态")}</dt>
                <dd>{t(statusLabels[selected.status])}</dd>
              </div>
              <div>
                <dt>{t("连接时间")}</dt>
                <dd>{formatter.format(selected.startedAt)}</dd>
              </div>
              <div>
                <dt>{t("登录成功时间")}</dt>
                <dd>
                  {selected.connectedAt === null
                    ? t(
                        selected.status === "interrupted"
                          ? "未记录登录成功时间"
                          : "尚未连接成功",
                      )
                    : formatter.format(selected.connectedAt)}
                </dd>
              </div>
              <div>
                <dt>{t("结束时间")}</dt>
                <dd>
                  {selected.endedAt === null
                    ? selected.status === "interrupted"
                      ? t("结束时间未知")
                      : t("尚未结束")
                    : formatter.format(selected.endedAt)}
                </dd>
              </div>
              <div>
                <dt>{t("活跃时长")}</dt>
                <dd>
                  <Duration
                    record={selected}
                    active={clockActive}
                    observedAt={observedAt}
                  />
                </dd>
              </div>
              {selected.exitCode !== null && (
                <div>
                  <dt>{t("退出码")}</dt>
                  <dd>{selected.exitCode}</dd>
                </div>
              )}
            </dl>
            {selected.status === "interrupted" && (
              <p className="small muted">{t("记录中断，结束时间未知。")}</p>
            )}
            <section className="connection-log-info">
              <h3>{t("连接成功后的信息")}</h3>
              {selected.info === "" ? (
                <p className="small muted">
                  {t(
                    selected.connectedAt === null &&
                      selected.status !== "interrupted"
                      ? "尚未连接成功"
                      : "暂无登录信息",
                  )}
                </p>
              ) : (
                <pre>{selected.info}</pre>
              )}
            </section>
          </div>
        </RightDrawer>
      )}
    </div>
  );
}
