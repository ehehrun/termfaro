import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowDownAZ,
  ArrowUp,
  ArrowUpAZ,
  Check,
  ChevronRight,
  Code2,
  Copy,
  Folder,
  FolderTree,
  History,
  List,
  ListX,
  Palette,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { useI18n } from "../I18nContext";
import type { CustomTheme, ThemeId } from "../appTheme";
import type { Session } from "../sessionTypes";
import type { Snippet } from "../types";
import { snippetAppliesToHost, visibleSnippets } from "../snippets";
import { isImeKeyEvent } from "../terminalKeyboard";
import { ThemeSettings } from "./ThemeSettings";
import { SnippetIcon } from "./SnippetIcon";
import "./TerminalSidebar.css";

export type TerminalSidebarTab = "search" | "snippets" | "history" | "theme";

interface Props {
  session: Session | null;
  grouped: boolean;
  snippets: Snippet[];
  snippetHostId: string | null;
  snippetsAvailable: boolean;
  history: string[];
  historySupported: boolean;
  theme: ThemeId;
  systemDark: boolean;
  customThemes?: readonly CustomTheme[];
  tab?: TerminalSidebarTab;
  onTabChange?(tab: TerminalSidebarTab): void;
  searchHistory: readonly string[];
  onDeleteSearchHistory(terms: readonly string[]): void;
  onSearch(query: string, previous: boolean, remember?: boolean): boolean;
  onClearSearch(): void;
  onInsert(command: string): Promise<void>;
  onInsertSnippet(id: string, execute: boolean): Promise<void>;
  onNewSnippet(group: string): void;
  onClearHistory(): void;
  onTheme(theme: ThemeId | undefined): void;
  onClose(): void;
}

const tabs = [
  { id: "search", label: "搜索", icon: Search },
  { id: "snippets", label: "命令片段", icon: Code2 },
  { id: "history", label: "历史", icon: History },
  { id: "theme", label: "主题", icon: Palette },
] as const;

export function TerminalSidebar(props: Props) {
  const { t, language } = useI18n();
  const id = useId();
  const [selectedTab, setSelectedTab] = useState<TerminalSidebarTab>("search");
  const [query, setQuery] = useState("");
  const [matched, setMatched] = useState<boolean | null>(null);
  const [selectedSearchTerms, setSelectedSearchTerms] = useState<string[]>([]);
  const [snippetQuery, setSnippetQuery] = useState("");
  const [snippetView, setSnippetView] = useState<"groups" | "list">("groups");
  const [collapsedGroups, setCollapsedGroups] = useState(
    () => new Set<string>(),
  );
  const [collapsedSearchGroups, setCollapsedSearchGroups] = useState(
    () => new Set<string>(),
  );
  const [snippetDirection, setSnippetDirection] = useState<"asc" | "desc">(
    "asc",
  );
  const [historyQuery, setHistoryQuery] = useState("");
  const [inserting, setInserting] = useState(false);
  const [copyingSnippet, setCopyingSnippet] = useState<string | null>(null);
  const [copiedSnippet, setCopiedSnippet] = useState<string | null>(null);
  const [error, setError] = useState("");
  const insertInFlight = useRef(false);
  const copyInFlight = useRef(false);
  const currentProps = useRef(props);
  currentProps.current = props;
  const tabList = useRef<HTMLDivElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const searchComposing = useRef(false);
  const keyboardTabFocus = useRef(false);
  const tab = props.tab === undefined ? selectedTab : props.tab;
  const previousTab = useRef(tab);
  const canInsert =
    props.session !== null &&
    !props.session.locked &&
    props.session.status === "running" &&
    (props.session.request.kind === "ssh" ||
      props.session.request.kind === "local");
  const canSearch = props.session !== null && !props.session.locked;
  const canCopy = props.snippetsAvailable && canSearch;
  const canInsertNow = useRef(canInsert);
  canInsertNow.current = canInsert;
  const sessionKey = props.session === null ? null : props.session.key;
  const searchingSnippets = snippetQuery !== "";
  const hiddenGroups = searchingSnippets
    ? collapsedSearchGroups
    : collapsedGroups;
  const snippets = useMemo(
    () =>
      props.snippetsAvailable
        ? visibleSnippets(
            props.snippets,
            props.snippetHostId,
            snippetQuery,
            snippetDirection,
            language,
          )
        : [],
    [
      props.snippets,
      props.snippetHostId,
      props.snippetsAvailable,
      snippetQuery,
      snippetDirection,
      language,
    ],
  );
  const snippetGroups = useMemo(() => {
    const groups = new Map<string, Snippet[]>();
    for (const snippet of snippets) {
      const group = groups.get(snippet.group);
      if (group === undefined) groups.set(snippet.group, [snippet]);
      else group.push(snippet);
    }
    const collator = new Intl.Collator(language, {
      numeric: true,
      sensitivity: "base",
    });
    return [...groups].sort(([first], [second]) => {
      if (first === "") return -1;
      if (second === "") return 1;
      return (
        collator.compare(first, second) * (snippetDirection === "asc" ? 1 : -1)
      );
    });
  }, [snippets, language, snippetDirection]);
  const historyFilter = historyQuery.trim().toLocaleLowerCase();
  const history = [...props.history]
    .reverse()
    .filter((command) => command.toLocaleLowerCase().includes(historyFilter));

  useLayoutEffect(() => {
    setHistoryQuery("");
    setSelectedSearchTerms([]);
  }, [sessionKey]);

  useLayoutEffect(() => {
    setSnippetQuery("");
    setCollapsedGroups(new Set());
    setCollapsedSearchGroups(new Set());
    setError("");
  }, [sessionKey, props.snippetHostId, props.snippetsAvailable]);

  useLayoutEffect(() => {
    setCopiedSnippet(null);
  }, [sessionKey, props.snippetHostId, props.snippetsAvailable, props.snippets]);

  useLayoutEffect(() => {
    setSelectedSearchTerms((current) => {
      const remaining = current.filter((term) =>
        props.searchHistory.includes(term),
      );
      return remaining.length === current.length ? current : remaining;
    });
  }, [props.searchHistory]);

  useLayoutEffect(() => {
    if (previousTab.current !== tab) {
      searchComposing.current = false;
      props.onClearSearch();
      setMatched(null);
      if (tab === "search" && !keyboardTabFocus.current)
        searchInput.current?.focus();
    }
    previousTab.current = tab;
    keyboardTabFocus.current = false;
  }, [tab]);

  useLayoutEffect(() => {
    if (!canSearch) {
      searchComposing.current = false;
      props.onClearSearch();
      setMatched(null);
    }
  }, [canSearch]);

  function changeTab(next: TerminalSidebarTab) {
    setSelectedTab(next);
    props.onTabChange?.(next);
    setError("");
  }

  function find(term: string, previous = false) {
    if (term !== "" && canSearch && !searchComposing.current)
      setMatched(props.onSearch(term, previous, true));
  }

  function deleteSearchHistory(terms: readonly string[]) {
    props.onDeleteSearchHistory(terms);
    searchInput.current?.focus();
  }

  function toggleSnippetGroup(name: string) {
    const setCollapsed = searchingSnippets
      ? setCollapsedSearchGroups
      : setCollapsedGroups;
    setCollapsed((current) => {
      const next = new Set(current);
      if (!next.delete(name)) next.add(name);
      return next;
    });
  }

  async function insert(action: () => Promise<void>) {
    if (!canInsertNow.current || insertInFlight.current) return;
    insertInFlight.current = true;
    setInserting(true);
    setError("");
    try {
      await action();
    } catch (cause) {
      setError(String(cause));
    } finally {
      insertInFlight.current = false;
      setInserting(false);
    }
  }

  function pasteSnippet(id: string, execute: boolean) {
    if (!currentProps.current.snippetsAvailable) return;
    return insert(() => currentProps.current.onInsertSnippet(id, execute));
  }

  async function copySnippet(id: string) {
    const origin = currentProps.current;
    const session = origin.session;
    if (
      !origin.snippetsAvailable || session === null ||
      session.locked || copyInFlight.current
    )
      return;
    const snippet = origin.snippets.find((item) => item.id === id);
    if (
      snippet === undefined ||
      !snippetAppliesToHost(snippet, origin.snippetHostId)
    )
      return;
    const stillCurrent = () => {
      const latest = currentProps.current;
      return (
        latest.snippetsAvailable && latest.session !== null &&
        latest.session.key === session.key && !latest.session.locked &&
        latest.snippetHostId === origin.snippetHostId
      );
    };
    copyInFlight.current = true;
    setCopyingSnippet(id);
    setCopiedSnippet(null);
    setError("");
    try {
      await navigator.clipboard.writeText(snippet.command);
      if (
        stillCurrent() &&
        currentProps.current.snippets.find((item) => item.id === id)?.command === snippet.command
      )
        setCopiedSnippet(id);
    } catch (cause) {
      if (stillCurrent()) setError(String(cause));
    } finally {
      copyInFlight.current = false;
      setCopyingSnippet(null);
    }
  }

  function renderSnippet(snippet: Snippet) {
    return (
      <div key={snippet.id} className="terminal-sidebar-snippet-row">
        <button
          type="button"
          className="terminal-sidebar-command"
          disabled={!canInsert || inserting}
          aria-label={t("填入片段 {name}", { name: snippet.name })}
          onClick={(event) => {
            if (event.detail === 0) void pasteSnippet(snippet.id, false);
          }}
          onDoubleClick={() => void pasteSnippet(snippet.id, false)}
        >
          <span className="terminal-sidebar-command-title">
            <span className="terminal-sidebar-command-name">
              <SnippetIcon icon={snippet.icon} size={15} />
              <strong>{snippet.name}</strong>
            </span>
            {snippetView === "list" && snippet.group !== "" && (
              <span>{snippet.group}</span>
            )}
          </span>
          <code>{snippet.command}</code>
        </button>
        <div className="terminal-sidebar-snippet-actions">
          <button
            type="button"
            className="button primary terminal-sidebar-snippet-run"
            disabled={!canInsert || inserting || !props.snippetsAvailable}
            onClick={(event) => {
              event.stopPropagation();
              if (event.detail <= 1) void pasteSnippet(snippet.id, true);
            }}
            onDoubleClick={(event) => event.stopPropagation()}
          >
            {t("粘贴并执行")}
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={!canCopy || copyingSnippet !== null}
            aria-label={t(copiedSnippet === snippet.id ? "命令已复制" : "复制命令")}
            title={t(copiedSnippet === snippet.id ? "命令已复制" : "复制命令")}
            onClick={(event) => {
              event.stopPropagation();
              if (event.detail <= 1) void copySnippet(snippet.id);
            }}
            onDoubleClick={(event) => event.stopPropagation()}
          >
            {copiedSnippet === snippet.id
              ? <Check size={14} aria-hidden />
              : <Copy size={14} aria-hidden />}
          </button>
        </div>
      </div>
    );
  }

  return (
    <aside
      className="terminal-sidebar"
      data-terminal-sidebar
      aria-label={t("终端工具")}
      onKeyDown={(event) => {
        if (event.key === "Escape" && !isImeKeyEvent(event.nativeEvent)) {
          event.preventDefault();
          event.stopPropagation();
          props.onClearSearch();
          props.onClose();
        }
      }}
    >
      <header className="terminal-sidebar-toolbar" data-tauri-drag-region>
        <div
          ref={tabList}
          className="terminal-sidebar-tabs"
          role="tablist"
          aria-label={t("终端工具")}
          onKeyDown={(event) => {
            if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key))
              return;
            event.preventDefault();
            const current = tabs.findIndex((item) => item.id === tab);
            const next =
              event.key === "Home"
                ? 0
                : event.key === "End"
                  ? tabs.length - 1
                  : (current +
                      (event.key === "ArrowRight" ? 1 : -1) +
                      tabs.length) %
                    tabs.length;
            keyboardTabFocus.current = true;
            changeTab(tabs[next].id);
            tabList
              .current!.querySelectorAll<HTMLButtonElement>("button")
              [next].focus();
          }}
        >
          {tabs.map(({ id: value, label, icon: Icon }) => (
            <button
              key={value}
              type="button"
              role="tab"
              id={`${id}-tab-${value}`}
              aria-label={t(label)}
              title={t(label)}
              aria-controls={`${id}-panel-${value}`}
              aria-selected={tab === value}
              tabIndex={tab === value ? 0 : -1}
              onClick={() => changeTab(value)}
            >
              <Icon size={16} aria-hidden />
            </button>
          ))}
        </div>
        <button
          type="button"
          className="icon-button"
          aria-label={t("关闭终端侧栏")}
          title={t("关闭终端侧栏")}
          onClick={() => {
            props.onClearSearch();
            props.onClose();
          }}
        >
          <X size={15} aria-hidden />
        </button>
      </header>
      <div
        className="terminal-sidebar-content"
        role="tabpanel"
        id={`${id}-panel-${tab}`}
        aria-labelledby={`${id}-tab-${tab}`}
      >
        {tab === "search" && (
          <div className="terminal-sidebar-section">
            <div className="terminal-sidebar-filter">
              <Search size={14} aria-hidden />
              <input
                ref={searchInput}
                data-terminal-search
                type="search"
                value={query}
                disabled={!canSearch}
                aria-label={t("搜索终端内容")}
                placeholder={props.grouped ? t("在当前分屏组中搜索") : t("在当前终端中搜索")}
                onChange={(event) => {
                  const next = event.target.value;
                  setQuery(next);
                  props.onClearSearch();
                  setMatched(null);
                }}
                onCompositionStart={() => {
                  searchComposing.current = true;
                }}
                onCompositionEnd={() => {
                  searchComposing.current = false;
                }}
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    !searchComposing.current &&
                    !isImeKeyEvent(event.nativeEvent)
                  ) {
                    event.preventDefault();
                    find(query, event.shiftKey);
                  }
                }}
              />
              <button
                type="button"
                className="icon-button terminal-sidebar-search-submit"
                disabled={query === "" || !canSearch}
                onClick={() => find(query)}
                aria-label={t("搜索")}
                title={`${t("搜索")} (Enter)`}
              >
                <Check size={14} aria-hidden />
              </button>
            </div>
            <div className="terminal-sidebar-actions">
              <button
                type="button"
                className="icon-button"
                disabled={matched === null || !canSearch}
                onClick={() => find(query, true)}
                aria-label={t("上一个匹配")}
                title={`${t("上一个匹配")} (Shift+Enter)`}
              >
                <ArrowUp size={14} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={matched === null || !canSearch}
                onClick={() => find(query)}
                aria-label={t("下一个匹配")}
                title={`${t("下一个匹配")} (Enter)`}
              >
                <ArrowDown size={14} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={!canSearch || selectedSearchTerms.length === 0}
                aria-label={t("删除选中的搜索历史")}
                title={t("删除选中的搜索历史")}
                onClick={() => deleteSearchHistory(selectedSearchTerms)}
              >
                <Trash2 size={14} aria-hidden />
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={!canSearch || props.searchHistory.length === 0}
                aria-label={t("清空搜索历史")}
                title={t("清空搜索历史")}
                onClick={() => deleteSearchHistory(props.searchHistory)}
              >
                <ListX size={14} aria-hidden />
              </button>
            </div>
            {props.session === null ? (
              <p className="terminal-sidebar-note">
                {t("先选择一个终端会话。")}
              </p>
            ) : (
              query !== "" &&
              matched === false && (
                <p className="terminal-sidebar-note" role="status">
                  {t("未找到匹配内容。")}
                </p>
              )
            )}
            {props.searchHistory.length > 0 && (
              <section
                className="terminal-sidebar-search-history"
                aria-labelledby={`${id}-search-history`}
              >
                <h3 id={`${id}-search-history`}>{t("搜索历史")}</h3>
                <ul className="terminal-sidebar-list" role="list">
                  {props.searchHistory.map((term) => (
                    <li key={term}>
                      <input
                        type="checkbox"
                        checked={selectedSearchTerms.includes(term)}
                        disabled={!canSearch}
                        aria-label={t("选中搜索历史 {term}", { term })}
                        onChange={(event) => {
                          const checked = event.currentTarget.checked;
                          setSelectedSearchTerms((current) =>
                            checked
                              ? [...current, term]
                              : current.filter((selected) => selected !== term),
                          );
                        }}
                      />
                      <button
                        type="button"
                        className="terminal-sidebar-command"
                        disabled={!canSearch}
                        title={term}
                        onClick={() => {
                          setQuery(term);
                          props.onClearSearch();
                          setMatched(null);
                          searchInput.current?.focus();
                        }}
                      >
                        <code>{term}</code>
                      </button>
                      <button
                        type="button"
                        className="icon-button"
                        disabled={!canSearch}
                        aria-label={t("删除搜索历史 {term}", { term })}
                        title={t("删除")}
                        onClick={() => deleteSearchHistory([term])}
                      >
                        <X size={14} aria-hidden />
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        )}
        {tab === "snippets" && (
          <div className="terminal-sidebar-section terminal-sidebar-snippets">
            <div className="terminal-sidebar-snippet-tools">
              <button
                type="button"
                className="button secondary terminal-sidebar-snippet-create"
                disabled={!props.snippetsAvailable || inserting}
                onClick={() => {
                  if (props.snippetsAvailable && !insertInFlight.current)
                    props.onNewSnippet("");
                }}
              >
                <Plus size={14} />
                {t("新建片段")}
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={!props.snippetsAvailable}
                title={
                  snippetDirection === "asc"
                    ? t("名称：A → Z")
                    : t("名称：Z → A")
                }
                aria-label={
                  snippetDirection === "asc"
                    ? t("名称：A → Z")
                    : t("名称：Z → A")
                }
                onClick={() =>
                  setSnippetDirection((current) =>
                    current === "asc" ? "desc" : "asc",
                  )
                }
              >
                {snippetDirection === "asc" ? (
                  <ArrowDownAZ size={15} />
                ) : (
                  <ArrowUpAZ size={15} />
                )}
              </button>
              <button
                type="button"
                className="icon-button"
                disabled={!props.snippetsAvailable}
                title={snippetView === "groups" ? t("列表视图") : t("分组视图")}
                aria-label={
                  snippetView === "groups" ? t("列表视图") : t("分组视图")
                }
                aria-pressed={snippetView === "list"}
                onClick={() => {
                  setSnippetView((current) =>
                    current === "groups" ? "list" : "groups",
                  );
                }}
              >
                {snippetView === "groups" ? (
                  <List size={15} />
                ) : (
                  <FolderTree size={15} />
                )}
              </button>
            </div>
            <label className="terminal-sidebar-filter">
              <Search size={14} aria-hidden />
              <input
                type="search"
                value={snippetQuery}
                disabled={!props.snippetsAvailable}
                onChange={(event) => {
                  setSnippetQuery(event.target.value);
                  if (collapsedSearchGroups.size !== 0)
                    setCollapsedSearchGroups(new Set());
                }}
                aria-label={t("筛选命令片段")}
                placeholder={t("筛选命令片段")}
              />
            </label>
            <p className="terminal-sidebar-note">
              {t("双击填入命令，不自动执行。")}
            </p>
            <div className="terminal-sidebar-list">
              {snippetView === "list"
                ? snippets.map(renderSnippet)
                : snippetGroups.map(([name, group], index) => {
                    if (name === "") return group.map(renderSnippet);
                    const expanded = !hiddenGroups.has(name);
                    const childrenId = `${id}-snippet-group-${index}`;
                    return (
                      <section
                        className="terminal-sidebar-snippet-group"
                        key={name}
                        aria-label={name}
                      >
                        <h3 className="terminal-sidebar-snippet-heading">
                          <button
                            className="terminal-sidebar-snippet-group-title"
                            type="button"
                            title={name}
                            aria-expanded={expanded}
                            aria-controls={childrenId}
                            onClick={() => toggleSnippetGroup(name)}
                          >
                            <Folder size={16} aria-hidden="true" />
                            <span className="truncate">{name}</span>
                            <span className="terminal-sidebar-snippet-count">
                              {group.length}
                            </span>
                            <ChevronRight
                              size={14}
                              className="snippet-group-chevron"
                              aria-hidden="true"
                            />
                          </button>
                        </h3>
                        <div
                          className="terminal-sidebar-snippet-children"
                          id={childrenId}
                          hidden={!expanded}
                        >
                          {expanded && group.map(renderSnippet)}
                        </div>
                      </section>
                    );
                  })}
              {!props.snippetsAvailable ? (
                <p className="terminal-sidebar-note">
                  {t("当前会话属于其他数据目录，无法访问命令片段。")}
                </p>
              ) : (
                snippets.length === 0 && (
                  <p className="terminal-sidebar-note">
                    {snippetQuery === ""
                      ? t("尚无命令片段")
                      : t("没有匹配的命令片段。")}
                  </p>
                )
              )}
            </div>
          </div>
        )}
        {tab === "history" && (
          <div className="terminal-sidebar-section">
            <div className="terminal-sidebar-history-tools">
              <label className="terminal-sidebar-filter">
                <Search size={14} aria-hidden />
                <input
                  type="search"
                  value={historyQuery}
                  onChange={(event) => setHistoryQuery(event.target.value)}
                  aria-label={t("筛选命令历史")}
                  placeholder={t("筛选命令历史")}
                />
              </label>
              <button
                type="button"
                className="icon-button"
                disabled={props.history.length === 0}
                onClick={props.onClearHistory}
                aria-label={t("清空命令历史")}
                title={t("清空命令历史")}
              >
                <Trash2 size={14} />
              </button>
            </div>
            <p className="terminal-sidebar-note">
              {t("仅保留当前会话，关闭后清除。")}
            </p>
            {!props.historySupported && (
              <p className="terminal-sidebar-note">
                {t("此会话暂未提供命令历史。")}
              </p>
            )}
            <div className="terminal-sidebar-list">
              {history.map((command, index) => (
                <button
                  type="button"
                  key={index}
                  className="terminal-sidebar-command"
                  disabled={!canInsert || inserting}
                  aria-label={t("填入历史命令")}
                  title={command}
                  onClick={() => void insert(() => props.onInsert(command))}
                >
                  <code>{command}</code>
                </button>
              ))}
              {history.length === 0 &&
                (props.historySupported || props.history.length > 0) && (
                  <p className="terminal-sidebar-note">
                    {props.history.length === 0
                      ? t("此会话还没有命令历史。")
                      : t("没有匹配的历史命令。")}
                  </p>
                )}
            </div>
          </div>
        )}
        {tab === "theme" && (
          <div className="terminal-sidebar-section">
            {props.session !== null && (
              <>
                <p className="terminal-sidebar-note">
                  {t("当前会话的主题，关闭后失效。")}
                </p>
                <button
                  type="button"
                  className="button secondary terminal-sidebar-inherit"
                  disabled={props.session.theme === undefined}
                  onClick={() => props.onTheme(undefined)}
                >
                  {t("跟随配置或默认终端主题")}
                </button>
              </>
            )}
            <ThemeSettings
              customThemes={props.customThemes}
              scope={props.session === null ? "terminal" : "session"}
              inherited={
                props.session !== null && props.session.theme === undefined
              }
              theme={props.theme}
              systemDark={props.systemDark}
              onThemeChange={props.onTheme}
            />
          </div>
        )}
      </div>
      {error !== "" && (
        <p className="terminal-sidebar-error" role="alert">
          {error}
        </p>
      )}
    </aside>
  );
}
