import "./WhatsNew.css";
import { Fragment, useState, type ReactNode } from "react";
import { useT } from "../i18n/i18n";
import { FloatWindow } from "./FloatWindow";
import { SupportNote } from "./SupportNote";

/**
 * "What's new" after an update: the release post in release/news/ (see release-notes.mdc), once per
 * version. news.md and news.jpg are English; t("news.md") and t("news.jpg") name the file of the UI
 * language, as in src/i18n/uk.ts. A translation for another version than news.md is not shown.
 */

const byName = (files: Record<string, string>) =>
  Object.fromEntries(Object.entries(files).map(([path, value]) => [path.slice(path.lastIndexOf("/") + 1), value]));
const TEXTS = byName(import.meta.glob<string>("../../release/news/*.md", { eager: true, query: "?raw", import: "default" }));
const PICTURES = byName(import.meta.glob<string>("../../release/news/*.jpg", { eager: true, query: "?url", import: "default" }));

type Post = { version: string; title: string; lead: string[]; points: { name: string; text: string }[] };

function parse(md: string): Post | null {
  const lines = md.replace(/\r\n/g, "\n").trim().split("\n");
  const head = lines.find((l) => /^#+\s/.test(l));
  const version = head?.match(/(\d+\.\d+\.\d+)/)?.[1];
  if (!head || !version) return null;
  const lead: string[] = [];
  const points: Post["points"] = [];
  for (const line of lines) {
    if (line === head || !line.trim()) continue;
    const li = line.match(/^[-*]\s+(?:\*\*(.+?)\*\*\s*[—–-]\s*)?(.*)$/);
    if (li) points.push({ name: li[1] ?? "", text: li[2] });
    else lead.push(line.trim());
  }
  return { version, title: head.replace(/^#+\s+/, ""), lead, points };
}

const ENGLISH = TEXTS["news.md"] ? parse(TEXTS["news.md"]) : null;
const VERSION = ENGLISH?.version ?? "";

/** The post and picture for the UI language; English while the translation is missing or for another version. */
function postFor(t: (key: string) => string): { post: Post; picture: string | undefined } | null {
  if (!ENGLISH) return null;
  const text = TEXTS[t("news.md")];
  const own = text ? parse(text) : null;
  if (own && own.version === VERSION) return { post: own, picture: PICTURES[t("news.jpg")] ?? PICTURES["news.jpg"] };
  return { post: ENGLISH, picture: PICTURES["news.jpg"] };
}

const SEEN = "arduloops.whatsNewSeen";

/** Read once at start, before any effect writes a key: a first run has no arduloops.* keys yet. */
function firstShow(): boolean {
  try {
    const seen = localStorage.getItem(SEEN);
    if (seen === VERSION || !VERSION) return false;
    if (seen) return true;
    let used = false;
    for (let i = 0; i < localStorage.length; i++) {
      if (localStorage.key(i)?.startsWith("arduloops.")) used = true;
    }
    // A new install gets no "what's new": remember this version and stay quiet.
    if (!used) localStorage.setItem(SEEN, VERSION);
    return used;
  } catch {
    return false;
  }
}

const SHOW_AT_START = firstShow();

/** **bold** spans inside a line. */
function inline(text: string): ReactNode {
  return text.split(/\*\*(.+?)\*\*/g).map((part, i) => (i % 2 ? <b key={i}>{part}</b> : <Fragment key={i}>{part}</Fragment>));
}

export function WhatsNew(): ReactNode {
  const t = useT();
  const [open, setOpen] = useState(SHOW_AT_START);
  const shown = postFor(t);
  if (!open || !shown) return null;
  const { post, picture } = shown;

  function close() {
    try {
      localStorage.setItem(SEEN, VERSION);
    } catch {
      /* ignore */
    }
    setOpen(false);
  }

  return (
    <FloatWindow title={post.title} onClose={close} className="whats-new" backdrop>
      <div className="whats-new-body">
        {picture ? <img className="whats-new-pic" src={picture} alt="" /> : null}
        <div className="whats-new-text">
          {post.lead.map((line, i) => (
            <p key={i}>{inline(line)}</p>
          ))}
          <ul>
            {post.points.map((p, i) => (
              <li key={i}>
                {p.name ? <b>{p.name}</b> : null}
                {p.name ? " — " : null}
                {inline(p.text)}
              </li>
            ))}
          </ul>
        </div>
      </div>
      <SupportNote />
    </FloatWindow>
  );
}
