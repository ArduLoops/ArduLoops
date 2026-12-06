import { APP_HTTP } from "../mav/link";
import { openAppLink } from "./nav";

export function externalPage(href: string): boolean {
  try {
    const url = new URL(href, window.location.href);
    if (url.protocol !== "https:" && url.protocol !== "http:") return false;
    if (url.hostname === "127.0.0.1" || url.hostname === "localhost") return false;
    return true;
  } catch {
    return false;
  }
}

export function openExternal(url: string) {
  // In normal browser mode, open directly via window.open synchronously to avoid popup blockers
  if (typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window)) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }

  void fetch(`${APP_HTTP}/open`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ url }),
  }).then((res) => {
    if (!res.ok) window.open(url, "_blank", "noopener");
  }).catch(() => {
    window.open(url, "_blank", "noopener");
  });
}

/**
 * A plain left click on a link: an app link moves this window, a web page opens in the system browser (the desktop
 * webview opens no new windows of its own). Anything else is left to the browser.
 */
export function followLinkClick(ev: MouseEvent): void {
  if (ev.defaultPrevented || ev.button !== 0 || ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey) return;
  const node = ev.target;
  if (!(node instanceof Element)) return;
  const link = node.closest("a");
  if (!link) return;
  const raw = link.getAttribute("href") || "";
  if (raw && openAppLink(raw)) {
    ev.preventDefault();
    return;
  }
  const href = link.href || "";
  if (!externalPage(href)) return;
  ev.preventDefault();
  openExternal(href);
}
