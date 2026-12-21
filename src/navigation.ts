export type HomePage =
  | "hosts"
  | "keys"
  | "snippets"
  | "tunnels"
  | "knownHosts"
  | "logs"
  | "health";
export type Page =
  | HomePage
  | "sessions"
  | "transfer"
  | "vault"
  | "about"
  | "settings";
export type ToolPage = Exclude<Page, HomePage | "sessions">;

export interface Navigation {
  page: Page;
  homePage: HomePage;
  toolTabs: ToolPage[];
  openedHomePages: HomePage[];
}

export type NavigationAction =
  | { type: "navigate"; page: Page | "home" }
  | { type: "closeTool"; tab: ToolPage };

export const initialNavigation: Navigation = {
  page: "hosts",
  homePage: "hosts",
  toolTabs: [],
  openedHomePages: ["hosts"],
};

export function isHomePage(page: Page): page is HomePage {
  return (
    page === "hosts" ||
    page === "keys" ||
    page === "snippets" ||
    page === "tunnels" ||
    page === "knownHosts" ||
    page === "logs" ||
    page === "health"
  );
}

export function navigationReducer(
  state: Navigation,
  action: NavigationAction,
): Navigation {
  if (action.type === "navigate") {
    const page = action.page === "home" ? state.homePage : action.page;
    if (isHomePage(page)) {
      const visited = state.openedHomePages.includes(page);
      if (state.page === page && state.homePage === page && visited)
        return state;
      return {
        ...state,
        page,
        homePage: page,
        openedHomePages: visited
          ? state.openedHomePages
          : [...state.openedHomePages, page],
      };
    }
    if (page === "sessions") {
      return state.page === page ? state : { ...state, page };
    }
    const opened = state.toolTabs.includes(page);
    if (state.page === page && opened) return state;
    return {
      ...state,
      page,
      toolTabs: opened ? state.toolTabs : [...state.toolTabs, page],
    };
  }
  if (!state.toolTabs.includes(action.tab)) return state;
  return {
    ...state,
    page: state.page === action.tab ? state.homePage : state.page,
    toolTabs: state.toolTabs.filter((tab) => tab !== action.tab),
  };
}
