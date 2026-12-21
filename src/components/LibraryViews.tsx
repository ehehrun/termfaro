import { useI18n } from "../I18nContext";
import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import {
  ArrowRight,
  Cable,
  Code2,
  Copy,
  Network,
  Pencil,
  Play,
  Plus,
  Send,
  Trash2,
} from "lucide-react";
import type { Snippet, Tunnel, Workspace } from "../types";
import type { SessionRequest } from "./TerminalPane";
import { ChoiceField } from "./ChoiceField";
import { RightDrawer } from "./RightDrawer";
import { Modal } from "./Modal";
import { SnippetEditor } from "./SnippetEditor";
import { SnippetIcon } from "./SnippetIcon";
import "./LibraryViews.css";
import "./SessionTabMenu.css";
interface SaveProps {
  active: boolean;
  workspace: Workspace;
  onSave(workspace: Workspace): Promise<void>;
}
export function SnippetsView({
  active,
  workspace,
  onSave,
  onRun,
  canRun,
  onSend,
}: SaveProps & {
  onRun(id: string): Promise<void>;
  canRun: boolean;
  onSend?(id: string): void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<Snippet | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState<
    "save" | "run" | "copy" | "delete" | null
  >(null);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(
    null,
  );
  const [menuPosition, setMenuPosition] = useState({ x: 0, y: 0 });
  const menuElement = useRef<HTMLDivElement>(null);
  const menuTrigger = useRef<HTMLButtonElement | null>(null);
  const restoreMenuFocus = useRef(false);
  const actionInFlight = useRef(false);
  const editingExisting = useRef(false);
  const deleteHeadingId = useId();
  const busy = pending !== null;
  const menuSnippet =
    menu === null
      ? undefined
      : workspace.snippets.find((item) => item.id === menu.id);
  const deletingSnippet =
    deleting === null
      ? undefined
      : workspace.snippets.find((item) => item.id === deleting);

  function closeMenu(restoreFocus = true) {
    restoreMenuFocus.current = restoreFocus;
    setMenu(null);
  }

  useLayoutEffect(() => {
    if (menu === null) return;
    if (!active || menuSnippet === undefined) {
      restoreMenuFocus.current = false;
      setMenu(null);
      return;
    }
    const element = menuElement.current!;
    const bounds = element.getBoundingClientRect();
    setMenuPosition({
      x: Math.max(8, Math.min(menu.x, window.innerWidth - bounds.width - 8)),
      y: Math.max(8, Math.min(menu.y, window.innerHeight - bounds.height - 8)),
    });
    element.querySelector<HTMLButtonElement>("button:not(:disabled)")!.focus();
    const dismiss = () => closeMenu(false);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
      const trigger = menuTrigger.current;
      if (
        restoreMenuFocus.current &&
        element.contains(document.activeElement) &&
        trigger !== null &&
        trigger.isConnected
      )
        trigger.focus({ preventScroll: true });
    };
  }, [active, menu, menuSnippet === undefined, canRun]);

  useLayoutEffect(() => {
    if (deleting !== null && deletingSnippet === undefined) setDeleting(null);
  }, [deleting, deletingSnippet === undefined]);

  function openMenu(
    snippet: Snippet,
    x: number,
    y: number,
    trigger: HTMLButtonElement,
  ) {
    if (!active || actionInFlight.current) return;
    menuTrigger.current = trigger;
    restoreMenuFocus.current = false;
    setMenuPosition({ x, y });
    setMenu({ id: snippet.id, x, y });
    setError("");
  }

  function edit(snippet: Snippet) {
    if (!active || actionInFlight.current) return;
    closeMenu(false);
    setDeleting(null);
    editingExisting.current = workspace.snippets.some(
      (item) => item.id === snippet.id,
    );
    setDraft({ ...snippet });
    setError("");
  }
  async function saveSnippet(snippet: Snippet) {
    if (!active || actionInFlight.current)
      throw new Error(t("正在保存上一项修改，请稍后再试。"));
    if (
      editingExisting.current &&
      !workspace.snippets.some((item) => item.id === snippet.id)
    )
      throw new Error(t("这个片段已被删除，请关闭抽屉后重新创建。"));
    actionInFlight.current = true;
    setPending("save");
    setError("");
    try {
      const snippets = workspace.snippets.some((item) => item.id === snippet.id)
        ? workspace.snippets.map((item) =>
            item.id === snippet.id ? snippet : item,
          )
        : [...workspace.snippets, snippet];
      await onSave({ ...workspace, snippets });
    } finally {
      actionInFlight.current = false;
      setPending(null);
    }
  }
  async function remove(id: string) {
    if (!active || actionInFlight.current) return;
    if (!workspace.snippets.some((item) => item.id === id)) {
      setError(t("这个片段已被删除。"));
      return;
    }
    actionInFlight.current = true;
    setPending("delete");
    setError("");
    try {
      await onSave({
        ...workspace,
        snippets: workspace.snippets.filter((item) => item.id !== id),
      });
      setDraft((current) => (current?.id === id ? null : current));
      setDeleting(null);
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setPending(null);
    }
  }

  async function runSnippet() {
    if (!active || !canRun || menu === null || actionInFlight.current) return;
    const snippet = workspace.snippets.find((item) => item.id === menu.id);
    closeMenu();
    if (snippet === undefined) {
      setError(t("这个片段已被删除。"));
      return;
    }
    actionInFlight.current = true;
    setPending("run");
    setError("");
    try {
      await onRun(snippet.id);
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setPending(null);
    }
  }

  async function copySnippet() {
    if (!active || menu === null || actionInFlight.current) return;
    const snippet = workspace.snippets.find((item) => item.id === menu.id);
    closeMenu();
    if (snippet === undefined) {
      setError(t("这个片段已被删除。"));
      return;
    }
    actionInFlight.current = true;
    setPending("copy");
    setError("");
    try {
      await navigator.clipboard.writeText(snippet.command);
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setPending(null);
    }
  }
  return (
    <div className="library-workspace">
      <div
        className="library-content"
        onScroll={() => menu !== null && closeMenu(false)}
      >
        <div className="library-page">
          <div className="page-intro">
            <h2 className="library-heading">
              {t("命令片段")}
              <span>{workspace.snippets.length}</span>
            </h2>
            <button
              className="button primary"
              disabled={busy}
              onClick={() =>
                edit({
                  id: crypto.randomUUID(),
                  name: "",
                  command: "",
                  group: "",
                })
              }
            >
              <Plus size={16} />
              {t("新建片段")}
            </button>
          </div>
          {error && draft === null && deleting === null && (
            <p className="lv-error" role="alert">
              {error}
            </p>
          )}
          {workspace.snippets.length === 0 ? (
            <div className="empty-state">
              <div className="tile-icon">
                <Code2 size={26} />
              </div>
              <h2>{t("尚无命令片段")}</h2>
              <p>{t("保存检查磁盘、查看日志或部署时常用的命令。")}</p>
              <button
                className="button secondary"
                disabled={busy}
                onClick={() =>
                  edit({
                    id: crypto.randomUUID(),
                    name: "",
                    command: "",
                    group: "",
                  })
                }
              >
                <Plus size={16} />
                {t("新建片段")}
              </button>
            </div>
          ) : (
            <div className="lv-snippet-grid">
              {workspace.snippets.map((snippet) => (
                <button
                  type="button"
                  className={`panel lv-snippet-card ${draft?.id === snippet.id ? "is-editing" : ""}`}
                  key={snippet.id}
                  aria-disabled={busy}
                  onClick={() => edit(snippet)}
                  aria-label={t("编辑 {value0}", { value0: snippet.name })}
                  aria-haspopup="menu"
                  aria-expanded={menu?.id === snippet.id}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    openMenu(
                      snippet,
                      event.clientX,
                      event.clientY,
                      event.currentTarget,
                    );
                  }}
                  onKeyDown={(event) => {
                    if (
                      event.key !== "ContextMenu" &&
                      !(event.shiftKey && event.key === "F10")
                    )
                      return;
                    event.preventDefault();
                    const bounds = event.currentTarget.getBoundingClientRect();
                    openMenu(
                      snippet,
                      bounds.left,
                      bounds.bottom + 4,
                      event.currentTarget,
                    );
                  }}
                >
                  <span className="lv-snippet-icon">
                    <SnippetIcon icon={snippet.icon} size={19} />
                  </span>
                  <span className="lv-snippet-copy">
                    <strong>{snippet.name}</strong>
                    <code className="lv-snippet-command">
                      {snippet.command}
                    </code>
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
      {draft !== null && (
        <SnippetEditor
          key={draft.id}
          active={active}
          snippet={draft}
          editing={editingExisting.current}
          hosts={workspace.hosts.filter((host) => (host.protocol ?? "ssh") === "ssh")}
          groups={[
            ...new Set(workspace.snippets.map((snippet) => snippet.group)),
          ].filter((group) => group !== "")}
          onSave={saveSnippet}
          onClose={() => setDraft(null)}
        />
      )}
      {menu !== null && active && menuSnippet !== undefined && (
        <>
          <div
            className="session-menu-dismiss"
            onPointerDown={() => closeMenu()}
            onContextMenu={(event) => {
              event.preventDefault();
              closeMenu();
            }}
          />
          <div
            ref={menuElement}
            className="session-tab-menu lv-snippet-menu"
            role="menu"
            aria-label={t("{name} 更多操作", { name: menuSnippet.name })}
            style={{ left: menuPosition.x, top: menuPosition.y }}
            onKeyDown={(event) => {
              event.stopPropagation();
              if (event.key === "Escape" || event.key === "Tab") {
                event.preventDefault();
                closeMenu();
                return;
              }
              if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key))
                return;
              event.preventDefault();
              const items = [
                ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
                  "button:not(:disabled)",
                ),
              ];
              if (items.length === 0) return;
              const current = items.indexOf(
                document.activeElement as HTMLButtonElement,
              );
              const next =
                event.key === "Home"
                  ? 0
                  : event.key === "End"
                    ? items.length - 1
                    : (current +
                        (event.key === "ArrowDown" ? 1 : -1) +
                        items.length) %
                      items.length;
              items[next].focus();
            }}
          >
            <button
              type="button"
              role="menuitem"
              disabled={!canRun || busy}
              onClick={() => void runSnippet()}
            >
              <Play size={14} />
              {t("运行")}
            </button>
            <button
              type="button"
              role="menuitem"
              disabled={busy}
              onClick={() => void copySnippet()}
            >
              <Copy size={14} />
              {t("复制")}
            </button>
            {onSend !== undefined && (
              <button
                type="button"
                role="menuitem"
                disabled={busy}
                onClick={() => {
                  closeMenu(false);
                  onSend(menuSnippet.id);
                }}
              >
                <Send size={14} />
                {t("发送到用户空间")}
              </button>
            )}
            <button
              type="button"
              role="menuitem"
              className="danger-text"
              disabled={busy}
              onClick={() => {
                if (actionInFlight.current) return;
                closeMenu(false);
                setError("");
                setDeleting(menuSnippet.id);
              }}
            >
              <Trash2 size={14} />
              {t("删除")}
            </button>
          </div>
        </>
      )}
      {deletingSnippet !== undefined && (
        <Modal
          open={active}
          labelledBy={deleteHeadingId}
          onClose={() => setDeleting(null)}
          preventClose={busy}
        >
          <div className="modal compact-modal lv-snippet-delete-modal">
            <h2 id={deleteHeadingId}>{t("删除这个片段？")}</h2>
            <p className="muted">{deletingSnippet.name}</p>
            {error !== "" && (
              <p className="lv-error" role="alert">
                {error}
              </p>
            )}
            <div className="modal-actions">
              <button
                type="button"
                className="button secondary"
                disabled={busy}
                onClick={() => setDeleting(null)}
              >
                {t("取消")}
              </button>
              <button
                type="button"
                className="button danger"
                disabled={busy}
                onClick={() => void remove(deletingSnippet.id)}
              >
                {t("删除")}
              </button>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
const tunnelLabels = {
  local: "本地转发",
  remote: "远程转发",
  dynamic: "SOCKS 代理",
} as const satisfies Record<Tunnel["kind"], string>;
export function TunnelsView({
  active,
  workspace,
  onSave,
  onStart,
}: SaveProps & {
  onStart(request: SessionRequest, title: string): void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<Tunnel | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const editingExisting = useRef(false);
  const sshHosts = workspace.hosts.filter((host) => (host.protocol ?? "ssh") === "ssh");
  function create() {
    editingExisting.current = false;
    setDraft({
      id: crypto.randomUUID(),
      name: "",
      hostId: sshHosts[0]?.id ?? "",
      kind: "local",
      listenPort: 8080,
      destinationHost: "127.0.0.1",
      destinationPort: 80,
    });
    setError("");
  }
  async function save(event: FormEvent) {
    event.preventDefault();
    if (!draft) return;
    if (
      editingExisting.current &&
      !workspace.tunnels.some((item) => item.id === draft.id)
    ) {
      setError(t("这个转发配置已被删除，请关闭抽屉后重新创建。"));
      return;
    }
    if (!sshHosts.some((host) => host.id === draft.hostId)) {
      setError(t("请选择一台有效的主机。"));
      return;
    }
    if (!draft.name.trim()) {
      setError(t("请填写转发名称。"));
      return;
    }
    setSaving(true);
    setError("");
    try {
      const tunnels = workspace.tunnels.some((item) => item.id === draft.id)
        ? workspace.tunnels.map((item) => (item.id === draft.id ? draft : item))
        : [...workspace.tunnels, draft];
      await onSave({ ...workspace, tunnels });
      setDraft((current) => (current?.id === draft.id ? null : current));
    } catch (cause) {
      setError(String(cause));
    } finally {
      setSaving(false);
    }
  }
  async function remove(id: string) {
    try {
      await onSave({
        ...workspace,
        tunnels: workspace.tunnels.filter((item) => item.id !== id),
      });
      setDraft((current) => (current?.id === id ? null : current));
      setDeleting(null);
    } catch (cause) {
      setError(String(cause));
    }
  }
  function start(tunnel: Tunnel) {
    const host = sshHosts.find((item) => item.id === tunnel.hostId);
    if (!host) {
      setError(t("对应主机已不存在，请编辑转发配置。"));
      return;
    }
    onStart(
      { kind: "tunnel", host, tunnel },
      t("转发 · {value0}", { value0: tunnel.name }),
    );
  }
  return (
    <div className="library-workspace">
      <div className="library-content">
        <div className="library-page">
          <div className="page-intro">
            <h2 className="library-heading">
              {t("端口转发")}
              <span>{workspace.tunnels.length}</span>
            </h2>
            <button
              className="button primary"
              disabled={saving || sshHosts.length === 0}
              onClick={create}
            >
              <Plus size={16} />
              {t("新建转发")}
            </button>
          </div>
          {error && !draft && (
            <p className="lv-error" role="alert">
              {error}
            </p>
          )}
          {workspace.tunnels.length === 0 ? (
            <div className="empty-state">
              <div className="tile-icon">
                <Network size={26} />
              </div>
              <h2>{t("尚无端口转发")}</h2>
              <p>
                {sshHosts.length
                  ? t("连接数据库、访问内网服务，或创建本地 SOCKS 代理。")
                  : t("先添加一台主机，然后配置 SSH 端口转发。")}
              </p>
              <button
                className="button secondary"
                disabled={saving || sshHosts.length === 0}
                onClick={create}
              >
                <Plus size={16} />
                {t("新建转发")}
              </button>
            </div>
          ) : (
            <div className="lv-tunnel-list">
              {workspace.tunnels.map((tunnel) => {
                const host = sshHosts.find(
                  (item) => item.id === tunnel.hostId,
                );
                return (
                  <article
                    className={`panel lv-tunnel-card ${draft?.id === tunnel.id ? "is-editing" : ""}`}
                    key={tunnel.id}
                  >
                    <div className="tile-icon">
                      <Cable size={21} />
                    </div>
                    <div className="lv-tunnel-details">
                      <div className="lv-tunnel-name">
                        <h2>{tunnel.name}</h2>
                        <span className="tag">
                          {t(tunnelLabels[tunnel.kind])}
                        </span>
                      </div>
                      <p className="small muted">
                        {host
                          ? `${host.name} · ${host.username}@${host.hostname}`
                          : t("主机已移除")}
                      </p>
                      <code>
                        {tunnel.kind === "remote" ? t("远程") : t("本地")}{" "}
                        127.0.0.1:
                        {tunnel.listenPort}
                        <ArrowRight size={13} />
                        {tunnel.kind === "dynamic"
                          ? "SOCKS5"
                          : `${tunnel.destinationHost}:${tunnel.destinationPort}`}
                      </code>
                    </div>
                    <div className="lv-card-actions">
                      {deleting === tunnel.id ? (
                        <div className="lv-delete-confirm">
                          <span>{t("删除配置？")}</span>
                          <button
                            className="button danger"
                            disabled={saving}
                            onClick={() => void remove(tunnel.id)}
                          >
                            {t("删除")}
                          </button>
                          <button
                            className="button secondary"
                            disabled={saving}
                            onClick={() => setDeleting(null)}
                          >
                            {t("取消")}
                          </button>
                        </div>
                      ) : (
                        <>
                          <button
                            className="lv-icon-button"
                            disabled={saving}
                            aria-label={t("编辑 {value0}", {
                              value0: tunnel.name,
                            })}
                            onClick={() => {
                              editingExisting.current = true;
                              setDraft({ ...tunnel });
                              setError("");
                            }}
                          >
                            <Pencil size={15} />
                          </button>
                          <button
                            className="lv-icon-button"
                            disabled={saving}
                            aria-label={t("删除 {value0}", {
                              value0: tunnel.name,
                            })}
                            onClick={() => setDeleting(tunnel.id)}
                          >
                            <Trash2 size={15} />
                          </button>
                          <button
                            className="button secondary"
                            disabled={!host}
                            onClick={() => start(tunnel)}
                          >
                            <Play size={13} />
                            {t("启动")}
                          </button>
                        </>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </div>
      </div>
      {draft && (
        <RightDrawer
          active={active}
          key={draft.id}
          onClose={() => setDraft(null)}
          preventClose={saving}
          title={editingExisting.current ? t("编辑转发") : t("新建转发")}
        >
          <form className="drawer-form" onSubmit={(e) => void save(e)}>
            <div className="drawer-fields">
              <fieldset className="drawer-fieldset" disabled={saving}>
                <label>
                  {t("名称")}
                  <input
                    autoFocus
                    value={draft.name}
                    onChange={(e) =>
                      setDraft({ ...draft, name: e.target.value })
                    }
                    required
                    placeholder={t("例如：生产数据库")}
                    maxLength={160}
                  />
                </label>
                <ChoiceField<Tunnel["kind"]>
                  label={t("类型")}
                  value={draft.kind}
                  options={[
                    { value: "local", label: t("本地转发 (-L)") },
                    { value: "remote", label: t("远程转发 (-R)") },
                    { value: "dynamic", label: t("SOCKS 代理 (-D)") },
                  ]}
                  onChange={(kind) => setDraft({ ...draft, kind })}
                />
                <ChoiceField
                  label={t("SSH 主机")}
                  placeholder={t("选择主机")}
                  required
                  value={draft.hostId}
                  options={sshHosts.map((host) => ({
                    value: host.id,
                    label: host.name,
                  }))}
                  onChange={(hostId) => setDraft({ ...draft, hostId })}
                />
                <label>
                  {draft.kind === "remote"
                    ? t("远程监听端口")
                    : t("本地监听端口")}
                  <input
                    type="number"
                    min={1}
                    max={65535}
                    required
                    value={draft.listenPort}
                    onChange={(e) =>
                      setDraft({ ...draft, listenPort: Number(e.target.value) })
                    }
                  />
                </label>
                {draft.kind !== "dynamic" && (
                  <div className="form-row">
                    <label>
                      {t("目标地址")}
                      <input
                        required
                        value={draft.destinationHost}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            destinationHost: e.target.value,
                          })
                        }
                        placeholder="127.0.0.1"
                      />
                    </label>
                    <label>
                      {t("目标端口")}
                      <input
                        type="number"
                        min={1}
                        max={65535}
                        required
                        value={draft.destinationPort}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            destinationPort: Number(e.target.value),
                          })
                        }
                      />
                    </label>
                  </div>
                )}
                <p className="small muted">
                  {draft.kind === "local"
                    ? t(
                        "目标地址相对于远程主机解析。通过本地监听端口访问远程服务。",
                      )
                    : draft.kind === "remote"
                      ? t(
                          "目标地址相对于你的设备解析。请求远端监听回环端口，实际绑定受服务端 GatewayPorts 配置控制。",
                        )
                      : t(
                          "在浏览器或其他应用中配置 SOCKS5 代理 127.0.0.1 和上面的端口。",
                        )}
                </p>
                {error && (
                  <p className="lv-error" role="alert">
                    {error}
                  </p>
                )}
              </fieldset>
            </div>
            <footer className="drawer-actions">
              <button
                className="button secondary"
                type="button"
                disabled={saving}
                onClick={() => setDraft(null)}
              >
                {t("取消")}
              </button>
              <button
                className="button primary"
                type="submit"
                disabled={saving}
              >
                {saving ? t("保存中…") : t("保存转发")}
              </button>
            </footer>
          </form>
        </RightDrawer>
      )}
    </div>
  );
}
