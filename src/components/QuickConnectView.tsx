import { useI18n } from "../I18nContext";
import { ArrowRight, Plus, Server, Terminal } from "lucide-react";
import { sortedConnections } from "../connectionSort";
import type { Host } from "../types";
import "./QuickConnectView.css";
interface Props {
  hosts: Host[];
  value: string;
  onChange(value: string): void;
  onConnect(): void;
  onHost(host: Host): void;
  onLocal(): void;
  onNewHost(): void;
  disabled: boolean;
}
export function QuickConnectView({
  hosts,
  value,
  onChange,
  onConnect,
  onHost,
  onLocal,
  onNewHost,
  disabled,
}: Props) {
  const { t } = useI18n();
  const query = value.trim().toLocaleLowerCase();
  const filteredHosts = sortedConnections(
    hosts.filter((host) =>
      [host.name, host.hostname, host.username, ...host.tags].some((field) =>
        field.toLocaleLowerCase().includes(query),
      ),
    ),
    "lastUsedAt",
    "desc",
  );
  return (
    <section className="quick-connect-body" aria-label={t("快速连接")}>
      <form
        className="quick-connect-form"
        aria-label={t("快速连接")}
        onSubmit={(event) => {
          event.preventDefault();
          if (!disabled && value.trim()) onConnect();
        }}
      >
        <div className="quick-connect-address">
          <Terminal size={16} aria-hidden="true" />
          <input
            type="text"
            value={value}
            onChange={(event) => onChange(event.target.value)}
            placeholder={t("主机名称、user@host:port 或 ssh://user@host")}
            aria-label={t("主机名称或 SSH 连接地址")}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            maxLength={2048}
            disabled={disabled}
          />
        </div>
        <button
          className="button primary quick-connect-submit"
          type="submit"
          disabled={disabled || !value.trim()}
        >
          {t("连接")}
          <ArrowRight size={14} aria-hidden="true" />
        </button>
      </form>

      <div className="quick-connect-toolbar">
        <h2>
          {t("最近访问的主机")}
          <span className="quick-connect-count">{filteredHosts.length}</span>
        </h2>
        <div className="quick-connect-actions">
          <button
            className="button secondary small"
            type="button"
            onClick={onLocal}
            disabled={disabled}
          >
            <Terminal size={14} aria-hidden="true" />
            {t("本地终端")}
          </button>
          <button
            className="button secondary small"
            type="button"
            onClick={onNewHost}
            disabled={disabled}
          >
            <Plus size={14} aria-hidden="true" />
            {t("新建主机")}
          </button>
        </div>
      </div>

      {filteredHosts.length > 0 ? (
        <ul className="quick-connect-hosts" aria-label={t("最近访问的主机")}>
          {filteredHosts.map((host) => {
            const hostname =
              host.hostname.includes(":") && !host.hostname.startsWith("[")
                ? `[${host.hostname}]`
                : host.hostname;
            const address = host.username === ""
              ? `${hostname}:${host.port}`
              : `${host.username}@${hostname}:${host.port}`;
            return (
              <li key={host.id}>
                <button
                  className="quick-connect-host"
                  type="button"
                  onClick={() => onHost(host)}
                  disabled={disabled}
                  aria-label={t("连接 {value0}，{value1}", {
                    value0: host.name,
                    value1: address,
                  })}
                >
                  <span className="quick-connect-host-icon">
                    <Server size={17} aria-hidden="true" />
                  </span>
                  <span className="quick-connect-host-name" title={host.name}>
                    {host.name}
                  </span>
                  <code className="quick-connect-host-address" title={address}>
                    {address}
                  </code>
                  <span className="quick-connect-host-group" title={host.group}>
                    {host.group || t("未分组")}
                  </span>
                  <ArrowRight
                    className="quick-connect-host-arrow"
                    size={14}
                    aria-hidden="true"
                  />
                </button>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="quick-connect-empty">
          {hosts.length === 0
            ? t("尚未保存主机，可直接输入 user@host 连接。")
            : t("没有匹配的已保存主机，可直接输入 user@host 连接。")}
        </p>
      )}
    </section>
  );
}
