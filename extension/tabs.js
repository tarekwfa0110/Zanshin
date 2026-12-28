export const MAX_REPORTED_TABS = 80;
export const MAX_REPORTED_TAB_BYTES = 700_000;
export const MAX_TAB_TITLE_LENGTH = 300;
export const MAX_TAB_ICON_LENGTH = 16_000;

export function isReportableUrl(value) {
  if (typeof value !== "string") return false;
  try {
    const url = new URL(value);
    return url.protocol === "http:" || url.protocol === "https:";
  } catch {
    return false;
  }
}

/** Only the origin is reported; tab paths and query strings stay in the browser. */
export function tabReportUrl(value) {
  if (!isReportableUrl(value)) return null;
  return new URL(value).origin;
}

/**
 * Picks open http(s) tabs to report to the desktop app. Incognito tabs are
 * never included, and the focused window's active tab sorts first.
 */
export function selectOpenTabs(tabs, focusedWindowId, maxTabs = MAX_REPORTED_TABS) {
  if (!Array.isArray(tabs)) return [];
  const ranked = [];
  for (const [index, tab] of tabs.entries()) {
    if (!tab || tab.incognito || !isReportableUrl(tab.url)) continue;
    const focused = focusedWindowId === undefined || focusedWindowId === null;
    const active = Boolean(tab.active && (focused || tab.windowId === focusedWindowId));
    const activeRank = active ? 2 : tab.active ? 1 : 0;
    ranked.push({
      index,
      activeRank,
      tab: {
        url: tab.url,
        title:
          typeof tab.title === "string"
            ? tab.title.trim().slice(0, MAX_TAB_TITLE_LENGTH)
            : "",
        active,
        favIconUrl: typeof tab.favIconUrl === "string" ? tab.favIconUrl : "",
      },
    });
  }
  ranked.sort((first, second) => second.activeRank - first.activeRank || first.index - second.index);
  return ranked.slice(0, maxTabs).map(({ tab }) => tab);
}

/** Drops icons (then trailing tabs) until the UTF-8 report fits maxBytes. */
export function trimReportedTabs(tabs, maxBytes = MAX_REPORTED_TAB_BYTES) {
  const encoder = new TextEncoder();
  const result = tabs.map((tab) => ({ ...tab }));
  const fits = () => encoder.encode(JSON.stringify(result)).byteLength <= maxBytes;
  for (let index = result.length - 1; index >= 0 && !fits(); index -= 1) {
    if (result[index].icon) delete result[index].icon;
  }
  while (result.length > 0 && !fits()) result.pop();
  return result;
}
