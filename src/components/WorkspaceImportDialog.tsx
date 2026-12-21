import { useMemo, useRef, useState } from "react";
import { ArrowDownToLine } from "lucide-react";
import { useI18n } from "../I18nContext";
import { hostGroupNames } from "../hostGroups";
import {
  mergeWorkspaceImport,
  planWorkspaceImport,
  type ImportChoice,
  type ImportConflict,
} from "../workspaceImport";
import type { Workspace } from "../types";
import type { MessageKey } from "../i18n";
import { Modal } from "./Modal";

interface Props {
  current: Workspace;
  incoming: Workspace;
  source: string;
  warnings: string[];
  onClose(): void;
  onImport(expected: Workspace, next: Workspace): Promise<void>;
  onError(error: unknown): void;
}

const kinds = {
  hosts: "主机",
  snippets: "命令片段",
  tunnels: "端口转发",
  groups: "主机分组",
  localTerminals: "本地终端",
  serialConnections: "串口",
  savedWorkspaces: "分屏工作区",
  healthScans: "健康扫描",
} as const satisfies Record<ImportConflict["field"], MessageKey>;

function description(
  entry: ImportConflict["existing"],
  t: (key: MessageKey) => string,
): string {
  if ("hostname" in entry)
    return `${entry.username}@${entry.hostname}:${entry.port}${entry.proxyJump ? ` → ${entry.proxyJump}` : ""}`;
  if ("command" in entry) return entry.command;
  if ("workingDirectory" in entry) return entry.workingDirectory;
  if ("baudRate" in entry) return `${entry.port} · ${entry.baudRate}`;
  if ("hostId" in entry)
    return `${entry.listenPort} → ${entry.destinationHost}:${entry.destinationPort}`;
  if ("checks" in entry) return `${entry.hostIds.length} ${t("台主机")}`;
  return "group" in entry ? entry.group : (entry.color ?? "");
}

export function WorkspaceImportDialog({
  current,
  incoming,
  source,
  warnings,
  onClose,
  onImport,
  onError,
}: Props) {
  const { t } = useI18n();
  const prepared = useMemo(() => {
    try {
      return { plan: planWorkspaceImport(current, incoming, t), error: "" };
    } catch (error) {
      return { plan: null, error: String(error) };
    }
  }, [current, incoming, t]);
  const [selection, setSelection] = useState({
    current,
    incoming,
    choices: new Map<string, ImportChoice>(),
  });
  const choices =
    selection.current === current && selection.incoming === incoming
      ? selection.choices
      : new Map<string, ImportChoice>();
  const [busy, setBusy] = useState(false);
  const submitting = useRef(false);
  const conflicts = prepared.plan === null ? [] : prepared.plan.conflicts;
  const unresolved = conflicts.filter(
    (conflict) => !choices.has(conflict.key),
  ).length;

  return (
    <Modal onClose={onClose} preventClose={busy} labelledBy="import-title">
      <section className="modal import-review">
        <span className="modal-icon">
          <ArrowDownToLine size={23} />
        </span>
        <h2 id="import-title">{t("确认导入工作空间")}</h2>
        <p className="muted">
          {t("来源：")}
          {source}
        </p>
        <div className="import-counts">
          {(
            [
              [incoming.hosts.length, "台主机"],
              [incoming.snippets.length, "个命令片段"],
              [incoming.tunnels.length, "个转发配置"],
              [hostGroupNames(incoming).length, "个分组"],
              [incoming.localTerminals?.length ?? 0, "个本地终端"],
              [incoming.serialConnections?.length ?? 0, "个串口连接"],
              [incoming.savedWorkspaces?.length ?? 0, "个分屏工作区"],
              [incoming.healthScans?.length ?? 0, "个扫描任务"],
            ] as const
          ).map(([count, label]) => (
            <div key={label}>
              <strong>{count}</strong>
              <span>{t(label)}</span>
            </div>
          ))}
        </div>
        <p>
          {t("新记录将追加到当前工作区；已有配置保留，仅按你的选择处理冲突。")}
        </p>
        {selection.current !== current && (
          <p role="status">{t("工作区已变化，请重新检查冲突。")}</p>
        )}
        {prepared.error && (
          <p className="form-error" role="alert">
            {prepared.error}
          </p>
        )}
        {conflicts.length > 0 && (
          <div className="import-conflicts">
            <p>{t("请逐项选择保留已有配置或使用导入配置。")}</p>
            {conflicts.map((conflict) => (
              <fieldset key={conflict.key} disabled={busy}>
                <legend>
                  {t(kinds[conflict.field])} · {conflict.incoming.name}
                </legend>
                {(["existing", "incoming"] as const).map((choice) => {
                  const entry = conflict[choice];
                  return (
                    <div className="import-conflict-option" key={choice}>
                      <label>
                        <input
                          type="radio"
                          name={conflict.key}
                          checked={choices.get(conflict.key) === choice}
                          onChange={() =>
                            setSelection({
                              current,
                              incoming,
                              choices: new Map(choices).set(
                                conflict.key,
                                choice,
                              ),
                            })
                          }
                        />
                        <span>
                          <strong>
                            {t(
                              choice === "existing"
                                ? "保留已有配置"
                                : "使用导入配置",
                            )}
                          </strong>
                          <span>{entry.name}</span>
                          <small>{description(entry, t)}</small>
                        </span>
                      </label>
                      <details>
                        <summary>{t("查看配置详情")}</summary>
                        <pre>{JSON.stringify(entry, null, 2)}</pre>
                      </details>
                    </div>
                  );
                })}
              </fieldset>
            ))}
          </div>
        )}
        {warnings.length > 0 && (
          <div className="import-warnings">
            <strong>{t("部分配置需要手动处理")}</strong>
            {warnings.map((warning, index) => (
              <p key={index}>{warning}</p>
            ))}
          </div>
        )}
        <p className="footnote">
          {t(
            "导入不包含私钥文件，也不会自动连接任何主机。请检查本机私钥路径。 本地数据按系统设置中选择的方式加密保存。",
          )}
        </p>
        <footer className="modal-actions">
          <button
            className="button secondary"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button
            className="button primary"
            disabled={busy || prepared.plan === null || unresolved > 0}
            onClick={async () => {
              if (submitting.current || prepared.plan === null) return;
              submitting.current = true;
              setBusy(true);
              try {
                await onImport(
                  current,
                  mergeWorkspaceImport(prepared.plan, choices, t),
                );
              } catch (error) {
                onError(error);
              } finally {
                submitting.current = false;
                setBusy(false);
              }
            }}
          >
            {t(busy ? "导入中…" : "确认合并并导入")}
          </button>
        </footer>
      </section>
    </Modal>
  );
}
