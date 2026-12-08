#!/usr/bin/env node
// The release post in release/news/ (see .cursor/rules/release-notes.mdc). news.md and news.jpg are
// English; a language's own files are named by its translation of "news.md" and "news.jpg" in
// src/i18n/<lang>.ts, the same entries the app's t() reads. Used by telegram-release.mjs, the release
// workflow and demo/telegram.mjs.
//
//   node scripts/news.mjs [--tag 2.13.0]   checks that every language has its files, all for one version

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
export const newsDir = join(root, "release", "news");
export const LANGS = ["en", "uk"];

/** The file name a language uses for an English one, from src/i18n/<lang>.ts. */
function translated(lang, name) {
  if (lang === "en") return name;
  const src = readFileSync(join(root, "src", "i18n", `${lang}.ts`), "utf8");
  const esc = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const hit = src.match(new RegExp(`^\\s*"${esc}"\\s*:\\s*"([^"]+)"`, "m"))?.[1];
  if (!hit) throw new Error(`src/i18n/${lang}.ts has no entry for "${name}"`);
  return hit;
}

/** Absolute paths of a language's post text and picture. */
export function newsFiles(lang) {
  return { md: join(newsDir, translated(lang, "news.md")), jpg: join(newsDir, translated(lang, "news.jpg")) };
}

/** The version in the post's heading. */
export function newsVersion(md) {
  return md.match(/^#+ .*?(\d+\.\d+\.\d+)/m)?.[1];
}

const rel = (path) => relative(root, path).replace(/\\/g, "/");

/** Problems with the post for every language; empty when all is ready for `tag` (or one version). */
export function checkNews(tag) {
  const problems = [];
  const versions = new Set();
  for (const lang of LANGS) {
    let files;
    try {
      files = newsFiles(lang);
    } catch (err) {
      problems.push(err.message);
      continue;
    }
    for (const path of [files.md, files.jpg]) {
      if (!existsSync(path)) problems.push(`${lang}: ${rel(path)} is missing`);
    }
    if (!existsSync(files.md)) continue;
    const version = newsVersion(readFileSync(files.md, "utf8"));
    if (!version) problems.push(`${lang}: ${rel(files.md)} has no version in its heading`);
    else versions.add(version);
    if (tag && version && version !== tag) problems.push(`${lang}: ${rel(files.md)} is for ${version}, not ${tag}`);
  }
  if (!tag && versions.size > 1) problems.push(`the posts are for different versions: ${[...versions].join(", ")}`);
  return problems;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const i = process.argv.indexOf("--tag");
  const tag = i > 0 ? process.argv[i + 1]?.replace(/^v/, "") : undefined;
  const problems = checkNews(tag);
  for (const p of problems) console.error(`news: ${p}`);
  if (problems.length) process.exit(1);
  console.log(`news: ${LANGS.join(", ")} ready${tag ? ` for ${tag}` : ""}`);
}
