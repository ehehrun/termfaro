import { useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Fingerprint,
  LayoutGrid,
  List,
  RefreshCw,
  Search,
  Trash2,
} from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import "./LibraryViews.css";
import "./KnownHostsView.css";

interface KnownHost {
  line: number;
  hosts: string;
  keyType: string;
  fingerprint: string;
  marker?: string;
}

interface KnownHostsFile {
  path: string;
  revision: string;
  entries: KnownHost[];
}

export function KnownHostsView({
  active,
  desktop,
}: {
  active: boolean;
  desktop: boolean;
}) {
  const { t } = useI18n();
  const [files, setFiles] = useState<KnownHostsFile[] | null>(null);
  const [query, setQuery] = useState("");
  const [view, setView] = useState<"grid" | "list">("list");
  const [pending, setPending] = useState<"read" | "delete" | null>(null);
  const [error, setError] = useState("");
  const [deleting, setDeleting] = useState<{
    file: KnownHostsFile;
    entry: KnownHost;
  } | null>(null);
  const generation = useRef(0);
  const inFlight = useRef(false);
  const queue = useRef<Promise<void>>(Promise.resolve());
  const busy = pending !== null;
  const search = query.toLocaleLowerCase();

  function matches(entry: KnownHost) {
    return (
      entry.hosts.toLocaleLowerCase().includes(search) ||
      entry.keyType.toLocaleLowerCase().includes(search) ||
      entry.fingerprint.toLocaleLowerCase().includes(search)
    );
  }

  function read() {
    if (!active || !desktop) return;
    const current = ++generation.current;
    inFlight.current = true;
    setPending("read");
    setError("");
    setDeleting(null);
    // A revisit must read after an already-started trust-file deletion commits.
    queue.current = queue.current.then(async () => {
      if (current !== generation.current) return;
      try {
        const records = await invoke<KnownHostsFile[]>("list_known_hosts");
        if (current === generation.current) setFiles(records);
      } catch (cause) {
        if (current === generation.current)
          setError(t("读取已知主机失败：{error}", { error: String(cause) }));
      } finally {
        if (current === generation.current) {
          inFlight.current = false;
          setPending(null);
        }
      }
    });
  }

  function remove() {
    if (!active || !desktop || inFlight.current || deleting === null) return;
    const { file, entry } = deleting;
    const current = ++generation.current;
    inFlight.current = true;
    setPending("delete");
    setError("");
    queue.current = queue.current.then(async () => {
      if (current !== generation.current) return;
      try {
        const records = await invoke<KnownHostsFile[]>("delete_known_host", {
          path: file.path,
          revision: file.revision,
          line: entry.line,
        });
        if (current === generation.current) {
          setFiles(records);
          setDeleting(null);
        }
      } catch (cause) {
        if (current === generation.current)
          setError(t("删除已知主机失败：{error}", { error: String(cause) }));
      } finally {
        if (current === generation.current) {
          inFlight.current = false;
          setPending(null);
        }
      }
    });
  }

  useLayoutEffect(() => {
    if (active && desktop) read();
    return () => {
      generation.current++;
    };
  }, [active, desktop]);

  const hasEntries =
    files !== null && files.some((file) => file.entries.length > 0);
  const hasMatches =
    files !== null && files.some((file) => file.entries.some(matches));

  return (
    <div className="library-workspace known-hosts-view">
      <div className="library-content">
        <div className="library-page">
          <div className="page-intro known-hosts-toolbar">
            <h2 className="library-heading">
              {t("已知主机")}
              {files !== null && (
                <span>
                  {files.reduce(
                    (count, file) => count + file.entries.length,
                    0,
                  )}
                </span>
              )}
            </h2>
            <div className="known-hosts-search">
              <Search size={15} aria-hidden="true" />
              <input
                type="search"
                value={query}
                placeholder={t("搜索主机、密钥类型或指纹")}
                aria-label={t("搜索主机、密钥类型或指纹")}
                disabled={!active || !desktop}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) => setQuery(event.target.value)}
              />
            </div>
            <button
              type="button"
              className="button secondary small"
              disabled={!active || !desktop || busy}
              onClick={read}
            >
              {busy ? <LighthouseLoader size={14} /> : <RefreshCw size={14} />}
              {t("刷新")}
            </button>
            <div
              className="view-switch"
              role="group"
              aria-label={t("{value0}视图", { value0: t("已知主机") })}
            >
              <button
                type="button"
                aria-label={t("宫格视图")}
                title={t("宫格视图")}
                aria-pressed={view === "grid"}
                disabled={!active || !desktop}
                onClick={() => setView("grid")}
              >
                <LayoutGrid size={16} />
              </button>
              <button
                type="button"
                aria-label={t("列表视图")}
                title={t("列表视图")}
                aria-pressed={view === "list"}
                disabled={!active || !desktop}
                onClick={() => setView("list")}
              >
                <List size={18} />
              </button>
            </div>
          </div>
          {!desktop ? (
            <p className="small muted">
              {t("请在 Termfaro 桌面应用中管理已知主机。")}
            </p>
          ) : (
            <>
              {error !== "" && (
                <p className="lv-error" role="alert">
                  {error}
                </p>
              )}
              {pending === "read" && (
                <p className="known-hosts-status small muted" role="status">
                  {t("正在读取已知主机…")}
                </p>
              )}
              {files !== null && !hasEntries ? (
                <div className="known-hosts-empty">
                  <Fingerprint size={24} aria-hidden="true" />
                  <h2>{t("尚无已知主机")}</h2>
                  <p>{t("首次连接并信任主机后，会在这里显示其指纹。")}</p>
                </div>
              ) : files !== null && !hasMatches ? (
                <p className="small muted">{t("没有匹配的已知主机。")}</p>
              ) : (
                <div className="known-hosts-files" aria-busy={busy}>
                  {files !== null &&
                    files.map((file) => {
                      const entries = file.entries.filter(matches);
                      if (entries.length === 0) return null;
                      return (
                        <section className="known-hosts-file" key={file.path}>
                          <h2 className="known-hosts-path" title={file.path}>
                            <code>{file.path}</code>
                          </h2>
                          <table
                            className={`known-hosts-table ${view}`}
                            role="table"
                          >
                            <thead
                              className={view === "grid" ? "sr-only" : ""}
                              role="rowgroup"
                            >
                              <tr role="row">
                                <th scope="col" role="columnheader">
                                  {t("主机")}
                                </th>
                                <th scope="col" role="columnheader">
                                  {t("密钥类型")}
                                </th>
                                <th scope="col" role="columnheader">
                                  {t("指纹")}
                                </th>
                                <th scope="col" role="columnheader">
                                  <span className="sr-only">{t("删除")}</span>
                                </th>
                              </tr>
                            </thead>
                            {entries.map((entry) => (
                              <tbody key={entry.line} role="rowgroup">
                                <tr role="row">
                                  <td role="cell">
                                    <code>{entry.hosts}</code>
                                    {entry.marker !== undefined && (
                                      <span className="tag">
                                        {entry.marker}
                                      </span>
                                    )}
                                  </td>
                                  <td role="cell">
                                    <code>{entry.keyType}</code>
                                  </td>
                                  <td role="cell">
                                    <code>{entry.fingerprint}</code>
                                  </td>
                                  <td role="cell">
                                    <button
                                      type="button"
                                      className="lv-icon-button"
                                      aria-label={t("删除 {value0}", {
                                        value0: entry.hosts,
                                      })}
                                      title={t("删除 {value0}", {
                                        value0: entry.hosts,
                                      })}
                                      disabled={!active || busy}
                                      onClick={() => {
                                        setDeleting({ file, entry });
                                        setError("");
                                      }}
                                    >
                                      <Trash2 size={14} />
                                    </button>
                                  </td>
                                </tr>
                                {deleting !== null &&
                                  deleting.file.path === file.path &&
                                  deleting.entry.line === entry.line && (
                                    <tr role="row">
                                      <td colSpan={4} role="cell">
                                        <div className="known-hosts-delete lv-delete-confirm">
                                          <span>
                                            {t("删除此主机指纹？")}
                                            <small>
                                              {t("下次连接将重新验证此主机。")}
                                            </small>
                                          </span>
                                          <button
                                            type="button"
                                            className="button danger small"
                                            disabled={!active || busy}
                                            onClick={remove}
                                          >
                                            {t("删除")}
                                          </button>
                                          <button
                                            type="button"
                                            className="button secondary small"
                                            disabled={!active || busy}
                                            onClick={() => setDeleting(null)}
                                          >
                                            {t("取消")}
                                          </button>
                                        </div>
                                      </td>
                                    </tr>
                                  )}
                              </tbody>
                            ))}
                          </table>
                        </section>
                      );
                    })}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
