import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LockKeyhole, Plus, Send, UsersRound, X } from "lucide-react";
import { useI18n } from "../I18nContext";
import { ChoiceField } from "./ChoiceField";
import { Modal } from "./Modal";
import "./ProfileDialogs.css";

export interface Profile {
  id: string;
  name: string;
}

export interface ProfileCatalog {
  activeId: string;
  profiles: Profile[];
}

export interface ProfileInboxItem {
  id: string;
  from: string;
  hosts: number;
  snippets: number;
  credentials: number;
}

export interface ProfileSelection {
  hostIds: readonly string[];
  snippetIds: readonly string[];
}

export interface ProfileSendRequest extends ProfileSelection {
  id: string;
  includeCredentials: boolean;
}

interface ManagerProps {
  catalog: ProfileCatalog;
  locked: boolean;
  onClose(): void;
  onCreate(name: string, password: string): Promise<void>;
  onSwitch(id: string): Promise<void>;
  onAccept(item: ProfileInboxItem): Promise<void>;
  onDiscard(id: string): Promise<void>;
}

export function ProfileManagerDialog({
  catalog,
  locked,
  onClose,
  onCreate,
  onSwitch,
  onAccept,
  onDiscard,
}: ManagerProps) {
  const { t } = useI18n();
  const titleId = useId();
  const [creating, setCreating] = useState(false);
  const [target, setTarget] = useState<Profile | null>(null);
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [inbox, setInbox] = useState<ProfileInboxItem[] | null>(null);
  const [inboxError, setInboxError] = useState("");
  const [inboxRevision, setInboxRevision] = useState(0);
  const [error, setError] = useState("");
  const [actionBusy, setActionBusy] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const busy = actionBusy || restarting;
  const actionInFlight = useRef(false);
  const canReadInbox = !locked && catalog.activeId !== "default";

  useEffect(() => {
    if (!canReadInbox) return;
    let active = true;
    setInboxError("");
    setInbox(null);
    void invoke<ProfileInboxItem[]>("list_profile_inbox")
      .then((items) => {
        if (active) setInbox(items);
      })
      .catch((cause) => {
        if (active) setInboxError(String(cause));
      });
    return () => {
      active = false;
    };
  }, [canReadInbox, inboxRevision]);

  function profileName(profile: Profile) {
    return profile.id === "default" ? t("默认空间") : profile.name;
  }

  function resetForm() {
    setCreating(false);
    setTarget(null);
    setName("");
    setPassword("");
    setConfirmation("");
    setError("");
  }

  async function run(action: () => Promise<void>) {
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setActionBusy(true);
    setError("");
    try {
      await action();
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setActionBusy(false);
    }
  }

  function create(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if ([...password].length < 6) {
      setError(t("空间密码至少需要 6 个字符。"));
      return;
    }
    if (new TextEncoder().encode(password).length > 1024) {
      setError(t("密码太长，请缩短后重试。"));
      return;
    }
    if (password !== confirmation) {
      setError(t("两次输入的空间密码不一致。"));
      return;
    }
    void run(async () => {
      await onCreate(name.trim(), password);
      resetForm();
    });
  }

  return (
    <Modal labelledBy={titleId} onClose={onClose} preventClose={busy}>
      <section className="modal compact-modal profile-dialog" aria-busy={busy}>
        <div className="modal-heading">
          <span className="modal-icon">
            <UsersRound size={22} aria-hidden />
          </span>
          <button
            type="button"
            className="icon-button"
            aria-label={t("关闭")}
            disabled={busy}
            onClick={onClose}
          >
            <X size={17} aria-hidden />
          </button>
        </div>
        <h2 id={titleId}>{t("用户空间")}</h2>
        {target !== null ? (
          <>
            <p className="muted">
              {t(
                "切换到「{name}」会重新启动 Termfaro，并关闭现有会话与后台任务。",
                {
                  name: profileName(target),
                },
              )}
            </p>
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            <footer className="modal-actions">
              <button
                type="button"
                className="button secondary"
                disabled={busy}
                onClick={resetForm}
              >
                {t("取消")}
              </button>
              <button
                type="button"
                className="button primary"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await onSwitch(target.id);
                    setRestarting(true);
                  })
                }
              >
                {t("切换空间")}
              </button>
            </footer>
          </>
        ) : creating ? (
          <form onSubmit={create}>
            <label>
              {t("空间名称")}
              <input
                type="text"
                autoFocus
                required
                maxLength={160}
                disabled={busy}
                value={name}
                onChange={(event) => setName(event.currentTarget.value)}
              />
            </label>
            <label>
              {t("空间密码")}
              <input
                type="password"
                required
                autoComplete="new-password"
                placeholder={t("至少 6 个字符")}
                disabled={busy}
                value={password}
                onChange={(event) => setPassword(event.currentTarget.value)}
              />
            </label>
            <label>
              {t("确认空间密码")}
              <input
                type="password"
                required
                autoComplete="new-password"
                disabled={busy}
                value={confirmation}
                onChange={(event) => setConfirmation(event.currentTarget.value)}
              />
            </label>
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            <footer className="modal-actions">
              <button
                type="button"
                className="button secondary"
                disabled={busy}
                onClick={resetForm}
              >
                {t("取消")}
              </button>
              <button
                type="submit"
                className="button primary"
                disabled={
                  busy ||
                  name.trim() === "" ||
                  password === "" ||
                  confirmation === ""
                }
              >
                {t("创建空间")}
              </button>
            </footer>
          </form>
        ) : (
          <>
            <ul className="profile-list" role="list">
              {catalog.profiles.map((profile) => (
                <li key={profile.id}>
                  <span title={profileName(profile)}>
                    {profileName(profile)}
                  </span>
                  {profile.id === catalog.activeId ? (
                    <span className="tag">{t("当前空间")}</span>
                  ) : (
                    <button
                      type="button"
                      className="button secondary small"
                      disabled={busy}
                      aria-label={t("切换到「{name}」", {
                        name: profileName(profile),
                      })}
                      onClick={() => setTarget(profile)}
                    >
                      {t("切换空间")}
                    </button>
                  )}
                </li>
              ))}
            </ul>
            {canReadInbox && (
              <section className="profile-inbox" aria-label={t("空间收件箱")}>
                <h3>{t("空间收件箱")}</h3>
                {inboxError !== "" ? (
                  <>
                    <p className="form-error" role="alert">
                      {inboxError}
                    </p>
                    <button
                      type="button"
                      className="button secondary small"
                      onClick={() => setInboxRevision((current) => current + 1)}
                    >
                      {t("重试")}
                    </button>
                  </>
                ) : inbox === null ? (
                  <p className="muted" role="status">
                    {t("正在读取空间收件箱…")}
                  </p>
                ) : inbox.length === 0 ? (
                  <p className="muted">{t("没有待接收的内容。")}</p>
                ) : (
                  <ul className="profile-list" role="list">
                    {inbox.map((item) => (
                      <li key={item.id}>
                        <div className="profile-inbox-copy">
                          <strong>
                            {t("来自「{name}」", {
                              name:
                                item.from === "默认空间"
                                  ? t("默认空间")
                                  : item.from,
                            })}
                          </strong>
                          <span className="muted">
                            {t(
                              "{hosts} 台主机、{snippets} 个片段、{credentials} 项凭据",
                              {
                                hosts: item.hosts,
                                snippets: item.snippets,
                                credentials: item.credentials,
                              },
                            )}
                          </span>
                        </div>
                        <button
                          type="button"
                          className="button secondary small"
                          disabled={busy}
                          onClick={() =>
                            void run(async () => {
                              await onDiscard(item.id);
                              setInbox((current) =>
                                current === null
                                  ? null
                                  : current.filter(
                                      (entry) => entry.id !== item.id,
                                    ),
                              );
                            })
                          }
                        >
                          {t("丢弃")}
                        </button>
                        <button
                          type="button"
                          className="button primary small"
                          disabled={busy}
                          onClick={() =>
                            void run(async () => {
                              await onAccept(item);
                              setInbox((current) =>
                                current === null
                                  ? null
                                  : current.filter(
                                      (entry) => entry.id !== item.id,
                                    ),
                              );
                            })
                          }
                        >
                          {t("接收")}
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </section>
            )}
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            {!locked && (
              <footer className="modal-actions">
                <button
                  type="button"
                  className="button primary"
                  disabled={busy}
                  onClick={() => {
                    setError("");
                    setCreating(true);
                  }}
                >
                  <Plus size={15} aria-hidden />
                  {t("创建空间")}
                </button>
              </footer>
            )}
          </>
        )}
      </section>
    </Modal>
  );
}

interface SendProps {
  destinations: readonly Profile[];
  selection: ProfileSelection;
  onClose(): void;
  onSend(request: ProfileSendRequest): Promise<void>;
}

export function ProfileSendDialog({
  destinations,
  selection,
  onClose,
  onSend,
}: SendProps) {
  const { t } = useI18n();
  const titleId = useId();
  const [targetId, setTargetId] = useState(destinations[0].id);
  const [includeCredentials, setIncludeCredentials] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const actionInFlight = useRef(false);
  const includesHosts = selection.hostIds.length !== 0;

  async function send(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setBusy(true);
    setError("");
    try {
      await onSend({ id: targetId, ...selection, includeCredentials });
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setBusy(false);
    }
  }

  return (
    <Modal labelledBy={titleId} onClose={onClose} preventClose={busy}>
      <form
        className="modal compact-modal profile-dialog"
        aria-busy={busy}
        onSubmit={(event) => void send(event)}
      >
        <span className="modal-icon">
          <Send size={22} aria-hidden />
        </span>
        <h2 id={titleId}>{t("发送到用户空间")}</h2>
        {includesHosts && (
          <p className="muted">
            {t(
              "随主机发送关联分组、端口转发、绑定片段和完整关联配置。本地私钥文件路径会留在当前空间。",
            )}
          </p>
        )}
        <ChoiceField
          label={t("目标空间")}
          value={targetId}
          disabled={busy}
          options={destinations.map((profile) => ({
            value: profile.id,
            label: profile.name,
          }))}
          onChange={setTargetId}
        />
        {includesHosts && (
          <label className="profile-share-credentials">
            <input
              type="checkbox"
              checked={includeCredentials}
              disabled={busy}
              onChange={(event) =>
                setIncludeCredentials(event.currentTarget.checked)
              }
            />
            <LockKeyhole size={14} aria-hidden />
            {t("包含关联的密码和私钥凭据")}
          </label>
        )}
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          <button
            type="button"
            className="button secondary"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button type="submit" className="button primary" disabled={busy}>
            {t("发送")}
          </button>
        </footer>
      </form>
    </Modal>
  );
}
