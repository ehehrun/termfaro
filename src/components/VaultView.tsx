import { useI18n } from "../I18nContext";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Cloud,
  LockKeyhole,
  ArrowDownToLine,
  ArrowUpFromLine,
  ShieldCheck,
  Eye,
  EyeOff,
  Check,
  AlertCircle,
} from "lucide-react";
import { emptyVaultConfig } from "../types";
import type { VaultConfig, Workspace } from "../types";
import { hostGroupNames } from "../hostGroups";
import "./VaultView.css";
interface Props {
  workspace: Workspace;
  desktop: boolean;
  available: boolean;
  expectedDirectory: string;
  isActive(): boolean;
  onSaveConfig(config: VaultConfig, expectedDirectory: string): Promise<void>;
  onImport(workspace: Workspace, source: string, onAccepted?: () => void): void;
  notify(message: string): void;
}
export function VaultView({
  workspace,
  desktop,
  available,
  expectedDirectory,
  isActive,
  onSaveConfig,
  onImport,
  notify,
}: Props) {
  const { t } = useI18n();
  const [config, setConfig] = useState<VaultConfig>(emptyVaultConfig);
  const [token, setToken] = useState("");
  const [password, setPassword] = useState("");
  const [visible, setVisible] = useState(false);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [version, setVersion] = useState<number | null>(null);
  const [saved, setSaved] = useState(false);
  const [loading, setLoading] = useState(desktop && available);
  const current = useRef({ desktop, available, expectedDirectory, isActive });
  current.current = { desktop, available, expectedDirectory, isActive };
  const mounted = useRef(true);
  const revision = useRef(0);
  const acting = useRef(false);
  function isCurrent(expectedRevision: number) {
    return mounted.current && revision.current === expectedRevision &&
      current.current.desktop && current.current.available &&
      current.current.expectedDirectory === expectedDirectory && current.current.isActive();
  }
  useLayoutEffect(() => {
    revision.current++;
    setToken("");
    setPassword("");
  }, [desktop, available, expectedDirectory]);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      revision.current++;
    };
  }, []);
  useEffect(() => {
    if (!desktop || !available || !isActive()) {
      setLoading(false);
      return;
    }
    let active = true;
    const expectedRevision = revision.current;
    setLoading(true);
    setError("");
    invoke<VaultConfig>("load_vault_config", { expectedDirectory })
      .then((config) => {
        if (!active || !isCurrent(expectedRevision)) return;
        setConfig(config);
        setVersion(null);
        setSaved(false);
      })
      .catch((error) => {
        if (active && isCurrent(expectedRevision)) setError(String(error));
      })
      .finally(() => {
        if (active && isCurrent(expectedRevision)) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [desktop, available, expectedDirectory]);
  async function act(name: string, action: (expectedRevision: number) => Promise<void>) {
    const expectedRevision = revision.current;
    if (!isCurrent(expectedRevision) || acting.current || loading) return;
    acting.current = true;
    setBusy(name);
    setError("");
    try {
      await action(expectedRevision);
    } catch (error) {
      if (isCurrent(expectedRevision)) setError(String(error));
    } finally {
      acting.current = false;
      if (isCurrent(expectedRevision)) setBusy("");
    }
  }
  function update(key: keyof VaultConfig, value: string) {
    setConfig({ ...config, [key]: value });
    setVersion(null);
    setSaved(false);
  }
  async function migratePath(expectedRevision: number): Promise<VaultConfig | null> {
    const result = await invoke<{
      workspace: Workspace;
      version: number;
    } | null>("vault_migrate_path", { config, token, password, expectedDirectory });
    if (!isCurrent(expectedRevision)) return null;
    const effectiveConfig = config.path === "termato/workspace"
      ? { ...config, path: "termfaro/workspace" }
      : config;
    if (effectiveConfig !== config) {
      setConfig(effectiveConfig);
      setSaved(true);
      setVersion(null);
    }
    if (result === null) return effectiveConfig;
    notify(t("Vault 默认 Secret 路径已迁移，请确认远程工作区。"));
    onImport(
      result.workspace,
      t("OpenBao · 版本 {value0}", { value0: result.version }),
      () => {
        if (isCurrent(expectedRevision)) setVersion(result.version);
      },
    );
    return null;
  }
  const ready =
    desktop &&
    available &&
    !busy &&
    !loading &&
    !!config.url &&
    !!token &&
    password.length >= 12;
  return (
    <div className="vault-page">
      <div className="page-intro vault-intro">
        <p>{t("通过自己的 OpenBao 手动同步加密工作空间。")}</p>
        <span className="tag outline">
          <LockKeyhole size={13} />
          {t("手动同步")}
        </span>
      </div>
      <fieldset className="vault-fields" disabled={!!busy || loading}>
        <div className="vault-settings-grid">
          <section
            className="vault-section"
            aria-labelledby="vault-server-title"
          >
            <div className="vault-section-header">
              <Cloud size={16} />
              <div>
                <h2 id="vault-server-title">{t("服务器连接")}</h2>
                <p>{t("使用 OpenBao KV v2 挂载点。")}</p>
              </div>
            </div>
            <div className="vault-form">
              <label>
                {t("服务地址")}
                <input
                  type="url"
                  disabled={!available}
                  placeholder="https://bao.example.com"
                  value={config.url}
                  onChange={(e) => update("url", e.target.value)}
                  spellCheck={false}
                />
              </label>
              <div className="form-row">
                <label>
                  {t("KV 挂载点")}
                  <input
                    disabled={!available}
                    value={config.mount}
                    onChange={(e) => update("mount", e.target.value)}
                    placeholder="secret"
                    spellCheck={false}
                  />
                </label>
                <label>
                  {t("命名空间")}
                  <span className="field-hint">{t("可选")}</span>
                  <input
                    disabled={!available}
                    value={config.namespace}
                    onChange={(e) => update("namespace", e.target.value)}
                    placeholder={t("留空")}
                    spellCheck={false}
                  />
                </label>
              </div>
              <label>
                {t("Secret 路径")}
                <input
                  disabled={!available}
                  value={config.path}
                  onChange={(e) => update("path", e.target.value)}
                  placeholder="termfaro/workspace"
                  spellCheck={false}
                />
              </label>
            </div>
            <div className="vault-config-footer">
              <span>
                {t("地址配置在本机加密保存")}
                <br />
                {t("使用系统设置中选择的保护方式")}
              </span>
              <button
                className="button secondary"
                disabled={!desktop || !available || !!busy || !config.url}
                onClick={() => {
                  void act("save", async (expectedRevision) => {
                    await onSaveConfig(config, expectedDirectory);
                    if (!isCurrent(expectedRevision)) return;
                    setSaved(true);
                    notify(t("Vault 地址配置已在本机加密保存"));
                  });
                }}
              >
                {saved ? (
                  <>
                    <Check size={14} />
                    {t("已保存")}
                  </>
                ) : busy === "save" ? (
                  t("保存中…")
                ) : (
                  t("保存配置")
                )}
              </button>
            </div>
          </section>
          <section className="vault-section" aria-labelledby="vault-auth-title">
            <div className="vault-section-header">
              <LockKeyhole size={16} />
              <div>
                <h2 id="vault-auth-title">{t("身份与加密")}</h2>
                <p>
                  {t("令牌和口令仅保留在当前 Vault 标签的内存中，不写入配置。")}
                </p>
              </div>
            </div>
            <div className="vault-form">
              <label>
                {t("访问令牌")}
                <input
                  type="password"
                  value={token}
                  onChange={(e) => setToken(e.target.value)}
                  placeholder="OpenBao Token"
                  autoComplete="off"
                  spellCheck={false}
                />
              </label>
              <label>
                {t("加密口令")}
                <div className="input-with-button">
                  <input
                    type={visible ? "text" : "password"}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={t("至少 12 个字符")}
                    minLength={12}
                    autoComplete="off"
                  />
                  <button
                    className="icon-button"
                    onClick={() => setVisible(!visible)}
                    aria-label={visible ? t("隐藏口令") : t("显示口令")}
                  >
                    {visible ? <EyeOff size={15} /> : <Eye size={15} />}
                  </button>
                </div>
              </label>
              <p className="vault-field-help">
                {t("其他设备使用同一加密口令读取快照。请自行保管口令。")}
              </p>
            </div>
            <div className="vault-policy-note">
              <ShieldCheck size={15} />
              <span>
                Argon2id + AES-256-GCM
                <br />
                {t("工作空间在上传前完成加密。")}
              </span>
            </div>
          </section>
        </div>
        <section
          className="vault-section vault-sync-section"
          aria-labelledby="vault-sync-title"
        >
          <div className="vault-sync-head">
            <div>
              <h2 id="vault-sync-title">{t("工作空间快照")}</h2>
              <p>
                {t(
                  "同步主机、分组、本地终端、串口连接、命令片段和转发配置，凭据内容暂不参与同步。",
                )}
              </p>
            </div>
            <span className="vault-version">
              {version === null
                ? t("尚未读取远程版本")
                : t("远程版本 {value0}", { value0: version })}
            </span>
          </div>
          <dl className="vault-sync-stats">
            <div>
              <dt>{t("主机")}</dt>
              <dd>{workspace.hosts.length}</dd>
            </div>
            <div>
              <dt>{t("命令片段")}</dt>
              <dd>{workspace.snippets.length}</dd>
            </div>
            <div>
              <dt>{t("转发配置")}</dt>
              <dd>{workspace.tunnels.length}</dd>
            </div>
            <div>
              <dt>{t("主机分组")}</dt>
              <dd>{hostGroupNames(workspace).length}</dd>
            </div>
            <div>
              <dt>{t("本地终端")}</dt>
              <dd>{(workspace.localTerminals ?? []).length}</dd>
            </div>
            <div>
              <dt>{t("串口")}</dt>
              <dd>{(workspace.serialConnections ?? []).length}</dd>
            </div>
            <div>
              <dt>{t("分屏工作区")}</dt>
              <dd>{(workspace.savedWorkspaces ?? []).length}</dd>
            </div>
          </dl>
          {error && (
            <div className="form-error" role="alert">
              <AlertCircle size={15} />
              {error}
            </div>
          )}
          <div className="vault-sync-footer">
            <p>
              {version === null
                ? t("已有远程数据时，请先下载并确认。首次上传只创建新 Secret。")
                : t("上传将基于版本 {value0}。远程版本变化时会停止写入。", {
                    value0: version,
                  })}
            </p>
            <div className="vault-actions">
              <button
                className="button secondary"
                disabled={!ready}
                onClick={() =>
                  act("pull", async (expectedRevision) => {
                    const effectiveConfig = await migratePath(expectedRevision);
                    if (effectiveConfig === null) return;
                    const result = await invoke<{
                      workspace: Workspace;
                      version: number;
                    }>("vault_pull", { config: effectiveConfig, token, password, expectedDirectory });
                    if (!isCurrent(expectedRevision)) return;
                    onImport(
                      result.workspace,
                      t("OpenBao · 版本 {value0}", {
                        value0: result.version,
                      }),
                      () => {
                        if (isCurrent(expectedRevision)) setVersion(result.version);
                      },
                    );
                  })
                }
              >
                <ArrowDownToLine size={14} />
                {busy === "pull" ? t("下载中…") : t("下载并预览")}
              </button>
              <button
                className="button primary"
                disabled={!ready}
                onClick={() =>
                  act("push", async (expectedRevision) => {
                    const effectiveConfig = await migratePath(expectedRevision);
                    if (effectiveConfig === null) return;
                    const remoteVersion = await invoke<number>("vault_push", {
                      config: effectiveConfig,
                      token,
                      password,
                      workspace,
                      expectedVersion: effectiveConfig.path === config.path ? version : null,
                      expectedDirectory,
                    });
                    if (!isCurrent(expectedRevision)) return;
                    setVersion(remoteVersion);
                    notify(
                      t("已上传加密快照 · Vault 版本 {value0}", {
                        value0: remoteVersion,
                      }),
                    );
                  })
                }
              >
                <ArrowUpFromLine size={14} />
                {busy === "push" ? t("加密上传中…") : t("上传快照")}
              </button>
            </div>
          </div>
        </section>
      </fieldset>
      <p className="vault-footnote">
        {t(
          "在新设备恢复后，需重新选择对应的本地私钥路径。Vault 不会自动连接主机或执行命令。",
        )}
      </p>
    </div>
  );
}
