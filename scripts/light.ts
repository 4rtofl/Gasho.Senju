// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// Whether a pull request touches nothing of the program, so that CI can leave out the heavy steps: the builds, the
// lints and the tests of ci.yml and build.yml (4rtofl/Gasho.Epic#2221; CONTRIBUTING.md「重い手順を省く変更」).
//
// The job `changes` of both workflows runs it on a pull request into main, at the merge commit actions/checkout leaves,
// with the merge commit's parents there (fetch-depth: 2). It compares the merge commit with its first parent, main's
// side, which is what the merge changes. It writes `light=true` to GITHUB_OUTPUT only when every changed file is in the
// list below; anything else, a failure too, leaves the output empty, and every step runs.
//
// The workflows run main's copy of this file (`git show HEAD^1:scripts/light.ts`), so that a pull request that
// rewrites it is judged by the one before. So it stays in one file, and imports nothing but Node's own modules.
//
// Environment: HEAD_SHA (the pull request's head, the merge commit's second parent), GITHUB_OUTPUT, GITHUB_STEP_SUMMARY.
import { execFileSync } from "node:child_process";
import fs from "node:fs";

/**
 * The files neither the program's build nor a step left out reads; a name that ends with "/" is the whole folder. Put
 * a file here only after checking that: include_str! and the like, what the tests and the scripts open, the workflows.
 * What a light check reads may be here, as that check always runs (REUSE.toml: fmt; infra/: install-worker). Never
 * scripts/, nor a workflow that checks pull requests (ci.yml, build.yml, release.yml).
 */
export const LIST = [
  ".github/ISSUE_TEMPLATE/",
  ".github/chusai.json",
  ".github/workflows/chusai.yml",
  ".github/workflows/sub-pr-auto-merge.yml",
  "LICENSES/",
  "REUSE.toml",
  "docs/",
  "infra/",
];

/** Whether the file is in the list, or a *.md at the repository's top. */
export function skippable(file: string): boolean {
  return /^[^/]+\.md$/.test(file) || LIST.some((l) => (l.endsWith("/") ? file.startsWith(l) : file === l));
}

export interface Judgement {
  light: boolean;
  /** Why, in a line for the log. */
  reason: string;
  /** What changed, when light. */
  files: string[];
}

/** `raw`: what `git diff-tree -r -z --raw --no-renames` says of the two commits (a renamed file comes as two). */
export function judge(raw: string): Judgement {
  const full = (reason: string): Judgement => ({ light: false, reason, files: [] });
  const fields = raw.split("\0");
  // Every field ends with a NUL, and a file has two: how it changed, and its name.
  if (raw === "" || fields.pop() !== "" || fields.length % 2) return full("cannot read what changed");
  const files: string[] = [];
  for (let i = 0; i < fields.length; i += 2) {
    const file = fields[i + 1];
    const modes = /^:(\d{6}) (\d{6}) [0-9a-f]{40,64} [0-9a-f]{40,64} [A-Z]\d*$/.exec(fields[i])?.slice(1);
    if (!modes || !file) return full("cannot read what changed");
    if (!modes.every((m) => ["000000", "100644", "100755"].includes(m))) return full(`not a plain file: ${JSON.stringify(file)}`);
    if (!skippable(file)) return full(`not in the list of scripts/light.ts: ${JSON.stringify(file)}`);
    files.push(file);
  }
  return { light: true, reason: "only files the program and its tests do not use changed", files };
}

function main(): void {
  const git = (...args: string[]) => execFileSync("git", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  const [, ...parents] = git("rev-list", "--parents", "-n", "1", "HEAD").trim().split(" ");
  const j: Judgement =
    parents.length === 2 && parents[1] === process.env.HEAD_SHA
      ? judge(git("diff-tree", "-r", "-z", "--raw", "--no-renames", "--no-abbrev", "--ignore-submodules=none", parents[0], "HEAD"))
      : { light: false, reason: "not the merge commit of the pull request's head", files: [] };
  if (!j.light) return console.log(`every step runs: ${j.reason}`);
  const text = `The heavy steps (builds, clippy, cargo test) are left out: ${j.reason}.`;
  console.log(text);
  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${text}\n\n${j.files.map((f) => `- \`${f}\``).join("\n")}\n`);
  }
  if (process.env.GITHUB_OUTPUT) fs.appendFileSync(process.env.GITHUB_OUTPUT, "light=true\n");
}

if (import.meta.main) main();
