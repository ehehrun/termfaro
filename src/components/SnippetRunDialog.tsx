import { useId, useLayoutEffect, useRef, useState } from "react";
import { Play, Search, Server, X } from "lucide-react";
import { useI18n } from "../I18nContext";
import type { Host, Snippet } from "../types";
import { HostIcon } from "./HostIcon";
import { Modal } from "./Modal";
import { SnippetIcon } from "./SnippetIcon";
import "./SnippetRunDialog.css";

interface Props {
  snippet: Snippet;
  hosts: Host[];
  active: boolean;
  busy: boolean;
  onRun(hostId: string): Promise<void>;
  onClose(): void;
}

export function SnippetRunDialog({
  snippet,
  hosts,
  active,
  busy,
  onRun,
  onClose,
}: Props) {
  const { t } = useI18n();
  const id = useId();
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const inFlight = useRef(false);
  const mounted = useRef(false);
  const boundIds = snippet.hostIds;
  const restricted = boundIds !== undefined && boundIds.length > 0;
  const bound = new Set(boundIds);
  const currentIds = new Set(hosts.map((host) => host.id));
  const available = hosts.filter((host) => !restricted || bound.has(host.id));
  const missingIds = restricted
    ? boundIds.filter((hostId) => !currentIds.has(hostId))
    : [];
  const search = query.toLocaleLowerCase();
  const choices = available.filter((host) =>
    host.name.toLocaleLowerCase().includes(search),
  );
  const selected = available.find((host) => host.id === selectedId);
  const running = busy || submitting;

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  async function run() {
    if (!active || busy || inFlight.current) return;
    if (selected === undefined) {
      setError(t("请选择一台有效的主机。"));
      return;
    }
    inFlight.current = true;
    setSubmitting(true);
    setError("");
    try {
      await onRun(selected.id);
      if (mounted.current) onClose();
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      inFlight.current = false;
      if (mounted.current) setSubmitting(false);
    }
  }

  return (
    <Modal
      className="snippet-run-dialog"
      open={active}
      preventClose={running}
      labelledBy={`${id}-title`}
      describedBy={`${id}-snippet ${id}-hint`}
      onClose={onClose}
    >
      <header className="snippet-run-heading">
        <div>
          <SnippetIcon icon={snippet.icon} size={18} />
          <h2 id={`${id}-title`}>{t("运行")}</h2>
        </div>
        <button
          type="button"
          className="icon-button"
          disabled={running}
          onClick={onClose}
          aria-label={t("关闭")}
        >
          <X size={16} />
        </button>
      </header>
      <div className="snippet-run-content">
        <strong id={`${id}-snippet`} className="snippet-run-name">
          {snippet.name}
        </strong>
        <p id={`${id}-hint`} className="small muted">
          {t("选择一台主机运行此片段。")}
        </p>
        <label className="snippet-run-search">
          <Search size={15} aria-hidden="true" />
          <input
            autoFocus
            value={query}
            disabled={running}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("搜索主机名称")}
            aria-label={t("搜索主机名称")}
            autoComplete="off"
          />
        </label>
        <fieldset className="snippet-run-hosts" disabled={running}>
          <legend className="sr-only">{t("选择主机")}</legend>
          {missingIds.map((hostId) => (
            <label className="snippet-run-host is-unavailable" key={hostId}>
              <input
                type="radio"
                name={`${id}-host`}
                disabled
                checked={false}
              />
              <Server size={17} aria-hidden="true" />
              <span>{t("不可用主机 {id}", { id: hostId })}</span>
            </label>
          ))}
          {choices.map((host) => {
            const icon = host.icon ?? host.detectedIcon;
            return (
              <label
                className={`snippet-run-host ${selectedId === host.id ? "is-selected" : ""}`}
                key={host.id}
              >
                <input
                  type="radio"
                  name={`${id}-host`}
                  checked={selectedId === host.id}
                  onChange={() => {
                    if (!active || busy || inFlight.current) return;
                    setSelectedId(host.id);
                    setError("");
                  }}
                />
                {icon === undefined ? (
                  <Server size={17} aria-hidden="true" />
                ) : (
                  <span aria-hidden="true">
                    <HostIcon icon={icon} size={17} />
                  </span>
                )}
                <span>{host.name}</span>
              </label>
            );
          })}
          {choices.length === 0 && (
            <p className="small muted snippet-run-empty">
              {t("没有匹配的主机。")}
            </p>
          )}
        </fieldset>
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
      </div>
      <footer className="snippet-run-actions">
        <span
          className="snippet-run-selection"
          title={selected === undefined ? undefined : selected.name}
        >
          {selected === undefined ? t("选择主机") : selected.name}
        </span>
        <button
          type="button"
          className="button secondary"
          disabled={running}
          onClick={onClose}
        >
          {t("取消")}
        </button>
        <button
          type="button"
          className="button primary"
          disabled={running || selected === undefined}
          aria-label={
            selected === undefined
              ? t("运行")
              : t("在主机 {name} 上运行", { name: selected.name })
          }
          onKeyDown={(event) => {
            if (event.key === "Enter" && event.repeat) event.preventDefault();
          }}
          onClick={(event) => {
            if (event.detail < 2) void run();
          }}
        >
          <Play size={14} />
          {running ? t("发送中…") : t("运行")}
        </button>
      </footer>
    </Modal>
  );
}
