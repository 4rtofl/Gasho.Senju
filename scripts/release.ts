// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// Publishes gasho-senju to the GitHub Releases of this repository, as 4rtofl/Gasho.Daemon's scripts/release.ts does for
// gasho-daemon: the workflow .github/workflows/release.yml runs it (started every 15 minutes by the Worker of
// 4rtofl/Gasho.Epic (infra/release-trigger), or by hand). A release is made only from the commit 4rtofl/Gasho.Epic's
// main points this repository to (its gitlink, the submodule Gasho.Senju): a pull request merged into main here is
// released once the pull request of Gasho.Epic that moves the gitlink is merged (4rtofl/Gasho.Epic#232). The gitlink is
// read from the contents API of Gasho.Epic ($GASHO_GITLINK_URL reads another: an http(s) URL answering {"sha": ...}, or
// a file: URL of a file with the sha or that JSON); when it cannot be read, the plan stops. gasho-senju is released when
// what goes into it changed between its last tag (senju-v<version>) and the gitlink, or when the series went up (below).
// When the last tag is not an ancestor of the gitlink (the gitlink is behind it, as while moving to this way of
// releasing), or when the gitlink's commit is from before this way of releasing (the jobs after plan run its scripts,
// whose release.ts would commit the version to main: it is told by its scripts/release.ts not reading
// GASHO_GITLINK_URL), nothing is released, and the run succeeds.
//
// Versions are x.y.z. x.y is the series the apps of Gasho share (4rtofl/Gasho.Epic#6): it is read from versions.json
// of 4rtofl/Gasho.Epic ({"series": "x.y", "issue": <the Gasho.Epic issue that made it so>}; $GASHO_VERSIONS_URL reads
// another, an http(s) or file: URL). Against the x.y of the last tag:
//   - no tag yet: its first release is <series>.0
//   - the series is newer: the next version is <series>.0, released even with no change here (x going up too: 1.3 → 2.0)
//   - the same: z goes up when what goes into it changed (a fix or a feature alike: no label moves y)
//   - older, or the series cannot be read: the plan stops
// The release says which Gasho.Epic issue moved the series, and the pull request of Gasho.Epic that moved the gitlink when
// it can tell. Nothing is committed: the tag goes on the gitlink's commit as it is, and only the tag is pushed. The version
// is written into the source (the version of Cargo.toml's [workspace.package], and of the crates gasho-senju* in
// Cargo.lock: cargo.ts) only to build it; on main, the source keeps an old version (the tag wins).
//
// A release is made as a draft, given all its files, and then published: a version counts as released when its release
// is published (not a draft). A tag pushed without a published release (a run that failed after the push) is published
// by the next run, alone; a draft left by a failed run is deleted and made again.
//
//   node scripts/release.ts plan          what to release, or the tag still to publish (also fine to run by hand)
//   node scripts/release.ts trial         the plan of a trial, in a pull request: the files of a release are built from
//                                         its commit ($GITHUB_SHA, or HEAD) with the version of its source, and nothing
//                                         is tagged nor published (no gitlink, no versions.json, no GitHub API)
//   node scripts/release.ts apply         writes the version to build (new, or of the tag still to publish) into
//                                         Cargo.toml and Cargo.lock
//   node scripts/release.ts pack          builds the files of the release (pack.ts) and checks their version
//   node scripts/release.ts tag           tags the gitlink's commit with the new version and pushes the tag alone
//   node scripts/release.ts publish       makes the release of $TAG with the files in dist/release and publishes it
//   node scripts/release.ts notes <tag>   prints what the release of <tag> says (to look at it by hand)
//
// The steps after plan read the plan from $PLAN. In GitHub Actions, plan and tag write their results to $GITHUB_OUTPUT.
// The program for each machine is built before pack (scripts/native.ts), from the commit the plan chose (ref), with the
// version apply wrote: native.ts and pack.ts hash the source with that version in it, so both run after apply. With
// SENJU_PRERELEASE=true (the Actions variable), the release is a pre-release.
//
// As Gasho.GPUI's, but for what gasho-senju is: a workspace of crates (cargo.ts), Gasho Senju.app of macOS signed with
// Developer ID and notarized (native.ts), and the trial of a pull request (above: release.yml runs on a pull request
// that changes it, since a workflow_dispatch workflow can be started only once it is on the default branch).
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { CARGO_LOCK, CARGO_TOML, ROOT, senjuVersion, writeVersion } from "./cargo.ts";
import { SOURCES as BUILT_FROM } from "./native.ts";
import { OUT, pack, readManifest, releaseFiles } from "./pack.ts";

export const TAG_PREFIX = "senju-v";
/** Where the series is read from, unless $GASHO_VERSIONS_URL says another. */
export const VERSIONS_URL = "https://raw.githubusercontent.com/4rtofl/Gasho.Epic/main/versions.json";
export const EPIC_REPO = "4rtofl/Gasho.Epic";
/** The submodule of Gasho.Epic that points to this repository. */
export const SUBMODULE = "Gasho.Senju";
/** Where the gitlink is read from, unless $GASHO_GITLINK_URL says another. */
export const GITLINK_URL = `https://api.github.com/repos/${EPIC_REPO}/contents/${SUBMODULE}`;
/** What goes into a release: a change under these paths releases it. */
export const SOURCES = [...BUILT_FROM, "scripts/cargo.ts", "scripts/native.ts", "scripts/pack.ts", "scripts/install.sh"];

/** series: x.y up to the series (<series>.0); patch: z up; first: <series>.0 with no tag before it. */
export type Bump = "series" | "patch" | "first";

/** The x.y the apps share, and the 4rtofl/Gasho.Epic issue that made it so. */
export interface Series {
  series: string;
  issue: number;
}

/** The pull request of Gasho.Epic that moved the gitlink, and the Gasho.Epic issue it was for when its title says it. */
export interface EpicPull {
  number: number;
  title: string;
  issue?: number;
}

export interface Plan {
  /** The gitlink: the commit Gasho.Epic's main points to, which the plan was made on. */
  base: string;
  /** What this run builds and publishes from: `base` (with the new version written), or the tag still to publish. */
  ref: string;
  release?: { from: string; version: string; tag: string; bump: Bump; why: string; pulls: number[]; series?: Series; epic?: EpicPull };
  /** A tag without a published release (a run that failed after the tag was pushed): this run publishes only it. */
  pending?: string;
  /** The trial of a pull request: built with the version of its source, never tagged nor published. */
  trial?: { version: string };
}

export function parseVersion(version: string): [number, number, number] {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  if (!m) throw new Error(`not a version of the form x.y.z: ${version}`);
  return [Number(m[1]), Number(m[2]), Number(m[3])];
}

function parseSeriesVersion(series: string): [number, number] {
  const m = /^(\d+)\.(\d+)$/.exec(series);
  if (!m) throw new Error(`not a series of the form x.y: ${series}`);
  return [Number(m[1]), Number(m[2])];
}

/** The series in the text of versions.json: {"series": "x.y", "issue": <number>}. Anything else throws. */
export function parseSeries(text: string): Series {
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch (e) {
    throw new Error(`versions.json is not JSON: ${(e as Error).message}`);
  }
  const { series, issue } = (json ?? {}) as { series?: unknown; issue?: unknown };
  if (typeof series !== "string") throw new Error(`versions.json has no series: ${text.trim()}`);
  parseSeriesVersion(series);
  if (typeof issue !== "number" || !Number.isInteger(issue) || issue <= 0) throw new Error(`versions.json has no issue: ${text.trim()}`);
  return { series, issue };
}

/** Reads the series from `url` (http(s), or file: for a file on this machine). It throws when it cannot. */
export async function readSeries(url: string = process.env.GASHO_VERSIONS_URL || VERSIONS_URL): Promise<Series> {
  let text: string;
  if (url.startsWith("file:")) {
    text = fs.readFileSync(new URL(url), "utf8");
  } else {
    const res = await fetch(url, { signal: AbortSignal.timeout(30_000) });
    if (!res.ok) throw new Error(`${url}: ${res.status} ${res.statusText}`);
    text = await res.text();
  }
  try {
    return parseSeries(text);
  } catch (e) {
    throw new Error(`${url}: ${(e as Error).message}`);
  }
}

/** The sha in what the gitlink URL answers: the JSON of the contents API ({"sha": ...}), or the sha alone. */
export function parseGitlink(text: string): string {
  const trimmed = text.trim();
  let sha: unknown = trimmed;
  if (trimmed.startsWith("{")) {
    try {
      sha = (JSON.parse(trimmed) as { sha?: unknown }).sha;
    } catch (e) {
      throw new Error(`not JSON: ${(e as Error).message}`);
    }
  }
  if (typeof sha !== "string" || !/^[0-9a-f]{40}$/.test(sha)) throw new Error(`no sha of a commit: ${trimmed.slice(0, 200)}`);
  return sha;
}

/**
 * Reads the gitlink from `url` (http(s), with $GH_TOKEN or $GITHUB_TOKEN when set, or file: for a file on this machine).
 * It throws when it cannot.
 */
export async function readGitlink(url: string = process.env.GASHO_GITLINK_URL || GITLINK_URL): Promise<string> {
  let text: string;
  if (url.startsWith("file:")) {
    text = fs.readFileSync(new URL(url), "utf8");
  } else {
    const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN;
    const headers: Record<string, string> = { accept: "application/vnd.github+json", "user-agent": "gasho-senju-release" };
    if (token) headers.authorization = `Bearer ${token}`;
    const res = await fetch(url, { headers, signal: AbortSignal.timeout(30_000) });
    if (!res.ok) throw new Error(`${url}: ${res.status} ${res.statusText}`);
    text = await res.text();
  }
  try {
    return parseGitlink(text);
  } catch (e) {
    throw new Error(`${url}: ${(e as Error).message}`);
  }
}

/** The Gasho.Epic issue in the title of its pull request that moved the gitlink: `…（#68）`. */
export function epicIssue(title: string): number | undefined {
  const m = /[（(]#(\d+)[）)]\s*$/.exec(title);
  return m ? Number(m[1]) : undefined;
}

/**
 * The next version after `last` with the series `series`, when what goes into it `changed` or not: <series>.0 when the
 * series is newer than the x.y of `last` (changed or not), z up when it is the same and something changed, none when
 * nothing did. A series older than `last` throws.
 */
export function nextVersion(last: string, series: string, changed: boolean): { version: string; bump: Bump } | undefined {
  const [x, y, z] = parseVersion(last);
  const [sx, sy] = parseSeriesVersion(series);
  const order = sx - x || sy - y;
  if (order < 0) throw new Error(`the series ${series} is older than the last version ${last}`);
  if (order > 0) return { version: `${series}.0`, bump: "series" };
  return changed ? { version: `${x}.${y}.${z + 1}`, bump: "patch" } : undefined;
}

/** Why the version went up, as a release and its commit say it. */
export function why(bump: Bump, series?: Series): string {
  if (bump === "first") return "最初の公開";
  if (bump === "patch") return "修正";
  return series ? `系列 ${series.series} に上げる。${EPIC_REPO}#${series.issue}` : "系列を上げる";
}

export function compareVersions(a: string, b: string): number {
  const va = parseVersion(a);
  const vb = parseVersion(b);
  return va[0] - vb[0] || va[1] - vb[1] || va[2] - vb[2];
}

/** The newest of the tags `<prefix><x.y.z>`, older than `below` when given; other tags with the prefix are ignored. */
export function latestTag(tags: string[], prefix: string, below?: string): string | undefined {
  const versions = tags
    .filter((t) => t.startsWith(prefix) && /^\d+\.\d+\.\d+$/.test(t.slice(prefix.length)))
    .map((t) => t.slice(prefix.length))
    .filter((v) => below === undefined || compareVersions(v, below) < 0);
  versions.sort(compareVersions);
  const last = versions.at(-1);
  return last === undefined ? undefined : prefix + last;
}

export interface Pull {
  number: number;
  title: string;
}

/** Whether `to` has another x.y than `from`: the series went up between them. */
export function seriesUp(from: string, to: string): boolean {
  const [fx, fy] = parseVersion(from);
  const [tx, ty] = parseVersion(to);
  return fx !== tx || fy !== ty;
}

/**
 * What a release says: how the version went up (for a newer series, with the Gasho.Epic issue of `series` when it is
 * the series of `version`), and the pull requests merged since the tag before it.
 */
export function releaseNotes(version: string, from: string | undefined, pulls: Pull[], series?: Series, epic?: EpicPull): string {
  const source = epic ? `\n## 元にした ${EPIC_REPO} の PR\n\n- ${EPIC_REPO}#${epic.number} ${epic.title}${epic.issue ? `（${EPIC_REPO}#${epic.issue}）` : ""}\n` : "";
  if (from === undefined) return `gasho-senju ${version}（${why("first")}）\n${source}`;
  const up = seriesUp(from, version);
  const matching = series && `${series.series}.0` === version ? series : undefined;
  const reason = up ? why("series", matching) : why("patch");
  const none = up ? "なし" : "なし（main に直接入った変更）";
  const list = pulls.length ? pulls.map((p) => `- #${p.number} ${p.title}`).join("\n") : none;
  return `gasho-senju ${from} → ${version}（${reason}）\n\n## マージした PR\n\n${list}\n${source}`;
}

/** What makePlan reads outside the repository; the defaults ask GitHub (gh), Gasho.Epic and versions.json. */
export interface PlanOptions {
  root?: string;
  /** The versions with a published release. */
  published?: string[];
  versionsUrl?: string;
  gitlinkUrl?: string;
  /** The merged pull requests of the commits in a range. */
  pulls?: (range: string) => Pull[];
  /** The pull request of Gasho.Epic that moved the gitlink to a commit, when it can be told. */
  epicPull?: (sha: string) => EpicPull | undefined;
}

/** Reads the series, or stops: a version is never made from a guess. */
async function seriesOrFail(url: string | undefined): Promise<Series> {
  try {
    return await readSeries(url);
  } catch (e) {
    fail(`gasho-senju: cannot read the series, so nothing is released: ${(e as Error).message}`);
  }
}

/** Reads the gitlink, or stops: nothing is released from a commit Gasho.Epic's main does not point to. */
async function gitlinkOrFail(url: string | undefined): Promise<string> {
  try {
    return await readGitlink(url);
  } catch (e) {
    fail(`gasho-senju: cannot read the gitlink of ${EPIC_REPO}'s main, so nothing is released: ${(e as Error).message}`);
  }
}

/** Makes sure `sha` is in the repository at `root`, fetching it from origin when not; stops when it cannot. */
function haveCommit(root: string, sha: string): void {
  const has = () => spawnSync("git", ["cat-file", "-e", `${sha}^{commit}`], { cwd: root }).status === 0;
  if (has()) return;
  spawnSync("git", ["fetch", "--quiet", "origin", sha], { cwd: root, stdio: ["ignore", "ignore", "inherit"] });
  if (!has()) fail(`gasho-senju: the gitlink ${sha} is not a commit of this repository: nothing is released`);
}

/**
 * Whether the release.ts of `sha` releases from the gitlink: the jobs after plan run the scripts of the commit they build,
 * and one from before 4rtofl/Gasho.Epic#232 would commit the version to main.
 */
export function releasesFromGitlink(root: string, sha: string): boolean {
  const r = spawnSync("git", ["cat-file", "-p", `${sha}:scripts/release.ts`], { cwd: root, encoding: "utf8", maxBuffer: 64 << 20 });
  return r.status === 0 && r.stdout.includes("GASHO_GITLINK_URL");
}

function isAncestor(root: string, ancestor: string, of: string): boolean {
  return spawnSync("git", ["merge-base", "--is-ancestor", ancestor, of], { cwd: root }).status === 0;
}

/** The plan of a trial: the commit of the pull request (as checkout has it), with the version its source says. */
export function trialPlan(root = ROOT, sha = process.env.GITHUB_SHA || git(root, "rev-parse", "HEAD")): Plan {
  const version = senjuVersion(root);
  console.log(`gasho-senju: a trial of ${sha.slice(0, 7)} with the version of its source, ${version}: nothing is tagged nor published`);
  return { base: sha, ref: sha, trial: { version } };
}

export async function makePlan(options: PlanOptions = {}): Promise<Plan> {
  const root = options.root ?? ROOT;
  const base = await gitlinkOrFail(options.gitlinkUrl);
  haveCommit(root, base);
  const short = base.slice(0, 7);
  if (!releasesFromGitlink(root, base)) {
    console.log(`::notice::gasho-senju: the gitlink ${short} of ${EPIC_REPO}'s main is from before releasing from the gitlink (its scripts/release.ts does not read GASHO_GITLINK_URL); nothing is released until the gitlink passes it`);
    return { base, ref: base };
  }
  const epic = () => (options.epicPull ?? epicPullOf)(base);
  const tags = git(root, "tag", "--list", `${TAG_PREFIX}*`).split("\n").filter(Boolean);
  const tag = latestTag(tags, TAG_PREFIX);
  const published = options.published ?? publishedVersions(root);
  if (!tag) {
    // Its first release: <series>.0 (nothing to compare with).
    const series = await seriesOrFail(options.versionsUrl);
    const version = `${series.series}.0`;
    if (published.includes(version)) fail(`${TAG_PREFIX}${version} has a release already (made by hand?), but no tag`);
    const newest = [...published].sort(compareVersions).at(-1);
    if (newest && compareVersions(version, newest) < 0) fail(`${version} is older than the release ${TAG_PREFIX}${newest}`);
    console.log(`gasho-senju: no tag yet; first release ${version} from ${short} (series ${series.series} from ${EPIC_REPO}#${series.issue})`);
    const e = epic();
    return { base, ref: base, release: { from: "", version, tag: TAG_PREFIX + version, bump: "first", why: why("first"), pulls: [], series, ...(e ? { epic: e } : {}) } };
  }
  const from = tag.slice(TAG_PREFIX.length);
  // The programs carry the version: one run builds them from one commit. A tag left unpublished goes first, alone.
  if (!published.includes(from)) {
    console.log(`${tag}: tagged but its release is not published yet; publishing it, and what is new in the next run`);
    return { base, ref: tag, pending: tag };
  }
  if (!isAncestor(root, tag, base)) {
    console.log(`::notice::gasho-senju: ${tag} is not an ancestor of the gitlink ${short} of ${EPIC_REPO}'s main; nothing is released until the gitlink passes it`);
    return { base, ref: base };
  }
  const series = await seriesOrFail(options.versionsUrl);
  const changed = git(root, "diff", "--name-only", tag, base, "--", ...SOURCES).split("\n").filter(Boolean);
  let next: ReturnType<typeof nextVersion>;
  try {
    next = nextVersion(from, series.series, changed.length > 0);
  } catch (e) {
    fail(`gasho-senju: ${(e as Error).message} (${TAG_PREFIX}${from}): nothing is released`);
  }
  if (!next) {
    console.log(`gasho-senju: no change between ${tag} and the gitlink ${short} (series ${series.series})`);
    return { base, ref: base };
  }
  const { version, bump } = next;
  const pulls = (options.pulls ?? ((range) => pullRequests(root, range)))(`${tag}..${base}`);
  const e = epic();
  console.log(`gasho-senju: ${from} → ${version} from ${short} (${bump}; series ${series.series} from ${EPIC_REPO}#${series.issue}; ${changed.length} files changed; pull requests ${pulls.map((p) => `#${p.number}`).join(", ") || "none"}${e ? `; ${EPIC_REPO}#${e.number}` : ""})`);
  return {
    base,
    ref: base,
    release: {
      from,
      version,
      tag: TAG_PREFIX + version,
      bump,
      why: why(bump, series),
      pulls: pulls.map((p) => p.number),
      ...(bump === "series" ? { series } : {}),
      ...(e ? { epic: e } : {}),
    },
  };
}

/**
 * The pull request of Gasho.Epic whose merge last moved the gitlink, when the gitlink is still `sha` there; nothing (and a
 * warning) when it cannot be told: the release says it only when known.
 */
function epicPullOf(sha: string): EpicPull | undefined {
  const gh = (args: string[]) => {
    const r = spawnSync("gh", ["api", ...args], { encoding: "utf8" });
    if (r.status !== 0) throw new Error(r.stderr || r.error?.message);
    return r.stdout.trim();
  };
  try {
    const commit = gh([`repos/${EPIC_REPO}/commits?sha=main&path=${SUBMODULE}&per_page=1`, "--jq", ".[0].sha"]);
    if (!commit) return undefined;
    if (gh([`repos/${EPIC_REPO}/contents/${SUBMODULE}?ref=${commit}`, "--jq", ".sha"]) !== sha) return undefined;
    const pulls = JSON.parse(gh([`repos/${EPIC_REPO}/commits/${commit}/pulls`, "--jq", "[.[] | select(.merged_at != null) | {number, title}]"])) as Pull[];
    const pull = pulls[0];
    if (!pull) return undefined;
    const issue = epicIssue(pull.title);
    return { number: pull.number, title: pull.title, ...(issue ? { issue } : {}) };
  } catch (e) {
    console.log(`::warning::cannot tell the pull request of ${EPIC_REPO} that moved the gitlink: ${(e as Error).message}`);
    return undefined;
  }
}

/** What plan writes to $GITHUB_OUTPUT: the jobs after it run when `todo` is true. */
export function planOutputs(plan: Plan): Record<string, string> {
  return {
    plan: JSON.stringify(plan),
    release: String(plan.release !== undefined),
    todo: String(plan.release !== undefined || plan.pending !== undefined || plan.trial !== undefined),
    pending: plan.pending ?? "",
    ref: plan.ref,
    base: plan.base,
  };
}

/** The merged pull requests of the commits in `range` that touch the sources. A commit pushed to main directly has none. */
function pullRequests(root: string, range: string): Pull[] {
  const shas = git(root, "log", "--format=%H", range, "--", ...SOURCES).split("\n").filter(Boolean);
  const pulls = new Map<number, Pull>();
  for (const sha of shas) {
    const args = ["api", `repos/{owner}/{repo}/commits/${sha}/pulls`, "--jq", "[.[] | select(.merged_at != null) | {number, title}]"];
    const gh = spawnSync("gh", args, { cwd: root, encoding: "utf8" });
    if (gh.status !== 0) {
      if (/No commit found/.test(gh.stderr)) {
        console.log(`::warning::${sha.slice(0, 7)} is not on GitHub; it counts as a fix`);
        continue;
      }
      fail(`gh ${args.join(" ")} failed: ${gh.stderr || gh.error?.message}`);
    }
    for (const p of JSON.parse(gh.stdout) as Pull[]) pulls.set(p.number, p);
  }
  return [...pulls.values()].sort((a, b) => a.number - b.number);
}

interface Release {
  tagName: string;
  isDraft: boolean;
}

function releases(root: string): Release[] {
  const out = run(root, "gh", ["release", "list", "--limit", "1000", "--json", "tagName,isDraft"]);
  return (JSON.parse(out) as Release[]).filter((r) => r.tagName.startsWith(TAG_PREFIX));
}

/** The versions with a published release (not a draft). */
function publishedVersions(root: string): string[] {
  return releases(root)
    .filter((r) => !r.isDraft)
    .map((r) => r.tagName.slice(TAG_PREFIX.length))
    .filter((v) => /^\d+\.\d+\.\d+$/.test(v));
}

function build(version: string): void {
  const manifest = pack();
  if (manifest.version !== version) fail(`built gasho-senju ${manifest.version}, not ${version}`);
}

/**
 * Whether `tag` is there already, pushed by an earlier try of this run (Re-run failed jobs reuses the plan) on `base`: then
 * this run publishes it. A tag on another commit stops the release.
 */
export function reuseTag(root: string, tag: string, base: string): boolean {
  const exists = spawnSync("git", ["rev-parse", "--verify", "--quiet", `refs/tags/${tag}^{commit}`], { cwd: root, encoding: "utf8" });
  if (exists.status !== 0) return false;
  if (exists.stdout.trim() !== base) fail(`${tag} is there already, on another commit than ${base.slice(0, 7)}: nothing is released`);
  console.log(`::notice::${tag} is there already (an earlier try of this run pushed it); publishing it`);
  return true;
}

/** What the tag of a new version says: the same line as the release, which notesOf reads the series back from. */
export function tagMessage(r: NonNullable<Plan["release"]>): string {
  const pulls = r.pulls.length ? `：${r.pulls.map((n) => `#${n}`).join(" ")}` : "";
  const line = r.bump === "first" ? `gasho-senju ${r.version}（${r.why}）` : `gasho-senju ${r.from} → ${r.version}（${r.why}）${pulls}`;
  return `gasho-senju ${r.version}\n\n${line}\n`;
}

/**
 * Tags the gitlink's commit (the checkout) with the new version and pushes the tag alone: nothing is committed, and main
 * is not pushed to. Only the version may be written into the checkout (apply).
 */
export function tagRelease(plan: Plan, root = ROOT): { tag: string; made: boolean } {
  const r = plan.release;
  if (!r) return { tag: "", made: false };
  if (git(root, "rev-parse", "HEAD") !== plan.base) fail("HEAD is not the commit the plan was made on");
  const versionFiles = [CARGO_TOML, CARGO_LOCK];
  const others = git(root, "diff", "--name-only", "HEAD").split("\n").filter((f) => f && !versionFiles.includes(f));
  if (others.length) fail(`files other than the version changed: ${others.join(", ")}`);
  if (reuseTag(root, r.tag, plan.base)) return { tag: r.tag, made: false };
  git(root, "-c", "user.name=github-actions[bot]", "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com",
    "tag", "-a", r.tag, "-m", tagMessage(r), plan.base);
  return { tag: r.tag, made: true };
}

function pushTag(tag: string): void {
  try {
    run(ROOT, "git", ["push", "origin", `refs/tags/${tag}`], "inherit");
  } catch (e) {
    git(ROOT, "tag", "-d", tag);
    throw e;
  }
  console.log(`pushed ${tag} on ${git(ROOT, "rev-parse", "--short", `${tag}^{commit}`)}`);
}

/**
 * The version a run builds: the new one, or that of the tag still to publish (its source says an older one), or for a
 * trial that of its source.
 */
export function buildVersion(plan: Plan): string | undefined {
  return plan.release?.version ?? plan.pending?.slice(TAG_PREFIX.length) ?? plan.trial?.version;
}

/**
 * The series the tag of the version says it went up to (tag writes `系列 x.y に上げる。4rtofl/Gasho.Epic#n` into it; a
 * release before 4rtofl/Gasho.Epic#232 wrote it into the commit of the version), when it is the x.y of `version`.
 */
export function seriesFromMessage(message: string, version: string): Series | undefined {
  const m = new RegExp(`系列 (\\d+\\.\\d+) に上げる。${EPIC_REPO.replace(/\./g, "\\.")}#(\\d+)`).exec(message);
  if (!m) return undefined;
  const [x, y] = parseVersion(version);
  return m[1] === `${x}.${y}` ? { series: m[1], issue: Number(m[2]) } : undefined;
}

/**
 * What the release of `tag` says, from the tag before it (the newest older one in its history). When the series went up,
 * its Gasho.Epic issue comes from `series` (the plan's), or else from versions.json while it still has that series, or
 * else from the commit of the tag.
 */
async function notesOf(tag: string, series?: Series, epic?: EpicPull): Promise<string> {
  const version = tag.slice(TAG_PREFIX.length);
  const tags = git(ROOT, "tag", "--list", "--merged", tag).split("\n").filter(Boolean);
  const previous = latestTag(tags, TAG_PREFIX, version)?.slice(TAG_PREFIX.length);
  if (previous !== undefined && seriesUp(previous, version) && series === undefined) {
    let why = "";
    try {
      const read = await readSeries();
      if (`${read.series}.0` === version) series = read;
      else why = `the series is ${read.series} now, not that of ${tag}`;
    } catch (e) {
      why = (e as Error).message;
    }
    // An annotated tag's message, or the message of its commit for a lightweight one.
    series ??= seriesFromMessage(git(ROOT, "for-each-ref", "--format=%(contents)", `refs/tags/${tag}`), version);
    if (!series) console.log(`::warning::the release of ${tag} does not say its Gasho.Epic issue: ${why}`);
  }
  return releaseNotes(version, previous, previous ? pullRequests(ROOT, `${TAG_PREFIX}${previous}..${tag}`) : [], series, epic);
}

/**
 * Makes the release of `tag` with the files pack.ts built in dist/release, from the tag's commit (the checkout: a tag of an
 * earlier run is published by a run of its own), as a draft, and publishes it once all its files are there.
 */
async function publish(tag: string, series?: Series, epic?: EpicPull): Promise<void> {
  const version = tag.slice(TAG_PREFIX.length);
  const existing = releases(ROOT).find((r) => r.tagName === tag);
  if (existing && !existing.isDraft) {
    console.log(`${tag} is already published`);
    return;
  }
  if (git(ROOT, "rev-parse", "HEAD") !== git(ROOT, "rev-parse", `${tag}^{commit}`)) fail(`the files were built from ${git(ROOT, "rev-parse", "--short", "HEAD")}, not from ${tag}`);
  const manifest = readManifest();
  if (manifest.version !== version) fail(`dist/release is of ${manifest.version}, not ${version}`);
  if (existing) {
    console.log(`${tag}: deleting the draft a failed run left`);
    run(ROOT, "gh", ["release", "delete", tag, "--yes"], "inherit");
  }
  const notes = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "gasho-senju-notes-")), "notes.md");
  fs.writeFileSync(notes, await notesOf(tag, series, epic));
  const prerelease = process.env.SENJU_PRERELEASE === "true";
  const files = releaseFiles(manifest).map((f) => path.join(OUT, f));
  run(ROOT, "gh", ["release", "create", tag, "--draft", "--verify-tag", "--title", `gasho-senju ${version}`, "--notes-file", notes, ...(prerelease ? ["--prerelease"] : []), ...files], "inherit");
  run(ROOT, "gh", ["release", "edit", tag, "--draft=false"], "inherit");
  console.log(`published ${tag}${prerelease ? " (pre-release)" : ""}: ${releaseFiles(manifest).join(", ")}`);
}

function git(root: string, ...args: string[]): string {
  return run(root, "git", args).trim();
}

function run(root: string, cmd: string, args: string[], stdio: "pipe" | "inherit" = "pipe"): string {
  return execFileSync(cmd, args, { cwd: root, encoding: "utf8", stdio: stdio === "inherit" ? "inherit" : ["ignore", "pipe", "inherit"], maxBuffer: 64 << 20 }) ?? "";
}

function fail(message: string): never {
  throw new Error(message);
}

function output(values: Record<string, string>): void {
  const file = process.env.GITHUB_OUTPUT;
  if (!file) return;
  fs.appendFileSync(file, Object.entries(values).map(([k, v]) => `${k}=${v}\n`).join(""));
}

function planFromEnv(): Plan {
  const text = process.env.PLAN;
  if (!text) fail("PLAN is not set: give it what plan wrote");
  return JSON.parse(text) as Plan;
}

if (import.meta.main) {
  const step = process.argv[2];
  if (step === "plan" || step === "trial") {
    const plan = step === "plan" ? await makePlan() : trialPlan();
    console.log(JSON.stringify(plan, null, 2));
    output(planOutputs(plan));
  } else if (step === "apply") {
    const version = buildVersion(planFromEnv());
    if (version) {
      writeVersion(version);
      console.log(`gasho-senju: wrote ${version} into ${CARGO_TOML} and ${CARGO_LOCK}`);
    }
  } else if (step === "pack") {
    const version = buildVersion(planFromEnv());
    if (version) build(version);
  } else if (step === "tag") {
    if (planFromEnv().trial) fail("a trial is never tagged");
    // The checkout has every tag of origin (fetch-depth: 0): a tag there already was pushed by an earlier try.
    const { tag, made } = tagRelease(planFromEnv());
    if (made) pushTag(tag);
    output({ tag });
  } else if (step === "publish") {
    const tag = process.env.TAG;
    if (!tag) fail("TAG is not set: give it the tag to publish");
    if (process.env.PLAN && planFromEnv().trial) fail("a trial is never published");
    // The plan of this run knows the series of the version it made; a tag of an earlier run reads it again.
    const r = process.env.PLAN ? planFromEnv().release : undefined;
    await publish(tag, r?.tag === tag ? r.series : undefined, r?.tag === tag ? r.epic : undefined);
  } else if (step === "notes" && process.argv[3]) {
    process.stdout.write(await notesOf(process.argv[3]));
  } else {
    console.error("usage: node scripts/release.ts plan | trial | apply | pack | tag | publish | notes <tag>");
    process.exit(2);
  }
}
