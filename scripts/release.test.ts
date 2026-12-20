// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// How release.ts decides the next version from the gitlink of 4rtofl/Gasho.Epic's main and the series of its
// versions.json, in a git repository of its own with both in file: URLs, and what the release says:
// node --test scripts/*.test.ts
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { after, test } from "node:test";
import {
  buildVersion,
  epicIssue,
  makePlan,
  nextVersion,
  parseGitlink,
  parseSeries,
  type PlanOptions,
  planOutputs,
  readGitlink,
  readSeries,
  releaseNotes,
  reuseTag,
  seriesFromMessage,
  tagMessage,
  tagRelease,
  trialPlan,
} from "./release.ts";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "senju-release-"));
after(() => fs.rmSync(dir, { recursive: true, force: true }));

let repos = 0;

/** A repository with one commit of a gasho-senju at 0.1.0 (a workspace, as this one), and the tags `tags` on it. */
function repo(tags: string[] = []): { root: string; git: (...args: string[]) => string; change: (file: string) => void } {
  const root = path.join(dir, `repo-${repos++}`);
  fs.mkdirSync(path.join(root, "senju/src"), { recursive: true });
  fs.mkdirSync(path.join(root, "wayland/tests"), { recursive: true });
  fs.writeFileSync(path.join(root, "Cargo.toml"), '[workspace]\nmembers = ["senju"]\n\n[workspace.package]\nversion = "0.1.0"\n');
  fs.writeFileSync(path.join(root, "senju/src/main.rs"), "fn main() {}\n");
  fs.writeFileSync(path.join(root, "wayland/tests/Dockerfile"), "FROM debian\n");
  fs.writeFileSync(path.join(root, "README.md"), "# Gasho.Senju\n");
  // A release.ts that releases from the gitlink (one from before it does not read GASHO_GITLINK_URL).
  fs.mkdirSync(path.join(root, "scripts"));
  fs.writeFileSync(path.join(root, "scripts/release.ts"), "process.env.GASHO_GITLINK_URL;\n");
  const git = (...args: string[]) =>
    execFileSync("git", ["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", ...args], {
      cwd: root,
      encoding: "utf8",
      env: { ...process.env, GIT_CONFIG_GLOBAL: os.devNull, GIT_CONFIG_NOSYSTEM: "1" },
    }).trim();
  git("init", "-q", "-b", "main");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  for (const t of tags) git("tag", t);
  const change = (file: string) => {
    fs.appendFileSync(path.join(root, file), "// changed\n");
    git("commit", "-q", "-am", `change ${file}`);
  };
  return { root, git, change };
}

function versionsUrl(text: string): string {
  const file = path.join(dir, `versions-${repos++}.json`);
  fs.writeFileSync(file, text);
  return pathToFileURL(file).href;
}

const series = (s: string, issue = 110) => versionsUrl(JSON.stringify({ series: s, issue }));
const noPulls = () => [];
const noEpic = () => undefined;

/** The gitlink in a file: URL, as the contents API answers it. */
function gitlinkUrl(sha: string): string {
  const file = path.join(dir, `gitlink-${repos++}.json`);
  fs.writeFileSync(file, JSON.stringify({ type: "submodule", name: "Gasho.Senju", sha }));
  return pathToFileURL(file).href;
}

/** makePlan of the repository at `root`, with the gitlink at its HEAD unless `options` say another. */
function planOf(root: string, options: PlanOptions) {
  const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim();
  return makePlan({ root, gitlinkUrl: gitlinkUrl(head), pulls: noPulls, epicPull: noEpic, ...options });
}

test("the first release, with no senju-v tag yet, is <series>.0", async () => {
  const { root } = repo(["daemon-v1.8.0"]);
  const plan = await planOf(root, { published: [], versionsUrl: series("1.8") });
  assert.equal(plan.release?.version, "1.8.0");
  assert.equal(plan.release?.tag, "senju-v1.8.0");
  assert.equal(plan.release?.bump, "first");
  assert.equal(planOutputs(plan).todo, "true");
});

test("the first release stops without a series", async () => {
  const { root } = repo();
  await assert.rejects(planOf(root, { published: [], versionsUrl: versionsUrl("not json") }), /cannot read the series/);
  await assert.rejects(planOf(root, { published: [], versionsUrl: pathToFileURL(path.join(dir, "missing.json")).href }), /cannot read the series/);
});

test("a newer series makes <series>.0, even with no change", async () => {
  const { root } = repo(["senju-v1.7.3"]);
  const plan = await planOf(root, { published: ["1.7.3"], versionsUrl: series("1.8", 107) });
  assert.equal(plan.release?.version, "1.8.0");
  assert.equal(plan.release?.bump, "series");
  assert.deepEqual(plan.release?.series, { series: "1.8", issue: 107 });
  assert.equal(planOutputs(plan).todo, "true");
});

test("the same series raises z when the sources changed", async () => {
  const { root, change } = repo(["senju-v1.8.0"]);
  change("senju/src/main.rs");
  const plan = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), pulls: () => [{ number: 30, title: "直す" }] });
  assert.equal(plan.release?.version, "1.8.1");
  assert.equal(plan.release?.bump, "patch");
  assert.deepEqual(plan.release?.pulls, [30]);
});

test("a change of install.sh raises z too: the release carries it", async () => {
  const { root, git } = repo(["senju-v1.8.0"]);
  fs.writeFileSync(path.join(root, "scripts/install.sh"), "#!/bin/sh\n");
  git("add", ".");
  git("commit", "-q", "-m", "install.sh");
  const plan = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), pulls: () => [] });
  assert.equal(plan.release?.version, "1.8.1");
  assert.equal(plan.release?.bump, "patch");
});

test("the same series with no change in the sources releases nothing", async () => {
  const { root, change } = repo(["senju-v1.8.0"]);
  change("README.md");
  // The tests' desktops are not in the program.
  change("wayland/tests/Dockerfile");
  const plan = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8") });
  assert.equal(plan.release, undefined);
  assert.equal(planOutputs(plan).todo, "false");
  assert.equal(planOutputs(plan).release, "false");
});

test("a series older than the last tag stops the plan", async () => {
  const { root, change } = repo(["senju-v1.8.2"]);
  change("senju/src/main.rs");
  await assert.rejects(planOf(root, { published: ["1.8.2"], versionsUrl: series("1.7") }), /older/);
});

test("versions.json that cannot be read, or is not {series, issue}, stops the plan", async () => {
  const { root } = repo(["senju-v1.8.0"]);
  for (const url of [pathToFileURL(path.join(dir, "missing.json")).href, versionsUrl("<html>"), versionsUrl('{"series": "1.8"}'), versionsUrl('{"series": "1.8.0", "issue": 1}')]) {
    await assert.rejects(planOf(root, { published: ["1.8.0"], versionsUrl: url }), /cannot read the series/, url);
  }
});

test("a tag without a published release is published alone", async () => {
  const { root, change } = repo(["senju-v1.8.0"]);
  change("senju/src/main.rs");
  const plan = await planOf(root, { published: [], versionsUrl: series("1.8") });
  assert.equal(plan.pending, "senju-v1.8.0");
  assert.equal(plan.ref, "senju-v1.8.0");
  assert.equal(plan.release, undefined);
  assert.equal(planOutputs(plan).todo, "true");
});

test("nextVersion follows the series", () => {
  assert.deepEqual(nextVersion("1.0.14", "1.3", false), { version: "1.3.0", bump: "series" });
  assert.deepEqual(nextVersion("1.3.2", "2.0", false), { version: "2.0.0", bump: "series" });
  assert.deepEqual(nextVersion("1.3.9", "1.3", true), { version: "1.3.10", bump: "patch" });
  assert.equal(nextVersion("1.3.0", "1.3", false), undefined);
  assert.throws(() => nextVersion("2.0.0", "1.9", true), /older/);
});

test("versions.json is {series, issue}; anything else is refused", () => {
  assert.deepEqual(parseSeries('{"series": "1.8", "issue": 107}\n'), { series: "1.8", issue: 107 });
  for (const bad of ["", "not json", "{}", '{"series": "1.3"}', '{"series": 1.3, "issue": 6}', '{"series": "1.3.0", "issue": 6}', '{"series": "1.3", "issue": "6"}', '{"series": "1.3", "issue": 0}', "null"]) {
    assert.throws(() => parseSeries(bad), Error, bad);
  }
});

test("the series is read over http too", async () => {
  const server = http.createServer((req, res) => {
    if (req.url === "/versions.json") res.end('{"series": "2.0", "issue": 12}');
    else res.writeHead(404).end("Not Found");
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const { port } = server.address() as { port: number };
    assert.deepEqual(await readSeries(`http://127.0.0.1:${port}/versions.json`), { series: "2.0", issue: 12 });
    await assert.rejects(readSeries(`http://127.0.0.1:${port}/missing.json`), /404/);
  } finally {
    server.close();
  }
});

test("the release says the Gasho.Epic issue that moved the series", () => {
  const s = { series: "1.8", issue: 107 };
  const pulls = [{ number: 30, title: "直す" }];
  assert.equal(releaseNotes("1.8.0", "1.7.3", [], s), "gasho-senju 1.7.3 → 1.8.0（系列 1.8 に上げる。4rtofl/Gasho.Epic#107）\n\n## マージした PR\n\nなし\n");
  assert.equal(releaseNotes("1.8.1", "1.8.0", pulls, s), "gasho-senju 1.8.0 → 1.8.1（修正）\n\n## マージした PR\n\n- #30 直す\n");
  assert.equal(releaseNotes("1.8.0", undefined, []), "gasho-senju 1.8.0（最初の公開）\n");
});

test("a re-run whose tag was pushed already publishes it, and a tag on another commit stops it", () => {
  const { root, git, change } = repo();
  const base = git("rev-parse", "HEAD");
  assert.equal(reuseTag(root, "senju-v1.8.0", base), false);
  git("tag", "senju-v1.8.0");
  assert.equal(reuseTag(root, "senju-v1.8.0", base), true);
  change("senju/src/main.rs");
  assert.throws(() => reuseTag(root, "senju-v1.8.0", git("rev-parse", "HEAD")), /another commit/);
});

test("the tag goes on the gitlink's commit as it is, with the version written only in the checkout", () => {
  const { root, git } = repo(["senju-v1.8.0"]);
  fs.appendFileSync(path.join(root, "senju/src/main.rs"), "// fixed\n");
  git("commit", "-q", "-am", "fix");
  const base = git("rev-parse", "HEAD");
  const release = { from: "1.8.0", version: "1.8.1", tag: "senju-v1.8.1", bump: "patch" as const, why: "修正", pulls: [30] };
  fs.writeFileSync(path.join(root, "Cargo.toml"), '[workspace]\nmembers = ["senju"]\n\n[workspace.package]\nversion = "1.8.1"\n');
  assert.deepEqual(tagRelease({ base, ref: base, release }, root), { tag: "senju-v1.8.1", made: true });
  assert.equal(git("rev-parse", "senju-v1.8.1^{commit}"), base);
  assert.equal(git("rev-parse", "HEAD"), base, "no commit of the version");
  assert.equal(git("for-each-ref", "--format=%(contents)", "refs/tags/senju-v1.8.1"), "gasho-senju 1.8.1\n\ngasho-senju 1.8.0 → 1.8.1（修正）：#30");
  // A re-run finds it.
  assert.deepEqual(tagRelease({ base, ref: base, release }, root), { tag: "senju-v1.8.1", made: false });

  fs.writeFileSync(path.join(root, "README.md"), "changed\n");
  assert.throws(() => tagRelease({ base, ref: base, release: { ...release, tag: "senju-v1.8.2" } }, root), /other than the version/);
  assert.throws(() => tagRelease({ base: "0".repeat(40), ref: base, release }, root), /not the commit the plan/);
});

test("the plan is made on the gitlink, not on the head of main", async () => {
  const { root, git, change } = repo(["senju-v1.8.0"]);
  change("senju/src/main.rs");
  const gitlink = git("rev-parse", "HEAD");
  change("senju/src/main.rs");
  change("senju/src/main.rs");
  const seen: string[] = [];
  const p = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), gitlinkUrl: gitlinkUrl(gitlink), pulls: (range) => (seen.push(range), []) });
  assert.equal(p.base, gitlink);
  assert.equal(p.ref, gitlink);
  assert.equal(p.release?.version, "1.8.1");
  assert.deepEqual(seen, [`senju-v1.8.0..${gitlink}`]);
});

test("a pull request merged into main but not into the gitlink releases nothing", async () => {
  const { root, git, change } = repo(["senju-v1.8.0"]);
  const gitlink = git("rev-parse", "HEAD");
  change("senju/src/main.rs");
  const p = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), gitlinkUrl: gitlinkUrl(gitlink) });
  assert.equal(p.release, undefined);
  assert.equal(planOutputs(p).todo, "false");
});

test("a last tag that is not an ancestor of the gitlink releases nothing, and the run succeeds", async () => {
  const { root, git, change } = repo();
  const gitlink = git("rev-parse", "HEAD");
  change("senju/src/main.rs");
  git("tag", "senju-v1.8.0");
  // Even with a newer series: nothing until the gitlink passes the tag.
  const p = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.9"), gitlinkUrl: gitlinkUrl(gitlink) });
  assert.equal(p.base, gitlink);
  assert.equal(p.release, undefined);
  assert.equal(p.pending, undefined);
  assert.equal(planOutputs(p).todo, "false");

  // A branch beside the tag, too.
  git("checkout", "-q", "-b", "side", gitlink);
  change("README.md");
  const p2 = await planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8") });
  assert.equal(planOutputs(p2).todo, "false");
});

test("a gitlink from before releasing from the gitlink releases nothing, and the run succeeds", async () => {
  const { root, git, change } = repo();
  // The scripts of the gitlink's commit would commit the version to main: with no release.ts, or an old one.
  git("rm", "-q", "scripts/release.ts");
  git("commit", "-q", "-m", "no release.ts");
  const none = git("rev-parse", "HEAD");
  fs.mkdirSync(path.join(root, "scripts"));
  fs.writeFileSync(path.join(root, "scripts/release.ts"), "// commits the version to main\n");
  git("add", ".");
  git("commit", "-q", "-m", "old release.ts");
  const old = git("rev-parse", "HEAD");
  for (const gitlink of [none, old]) {
    for (const published of [[], ["1.8.0"]]) {
      if (published.length) git("tag", "-f", "senju-v1.8.0", none);
      const p = await planOf(root, { published, versionsUrl: series("1.9"), gitlinkUrl: gitlinkUrl(gitlink) });
      assert.equal(p.base, gitlink);
      assert.equal(p.release, undefined);
      assert.equal(p.pending, undefined);
      assert.equal(planOutputs(p).todo, "false");
    }
    git("tag", "-d", "senju-v1.8.0");
  }
  // Once the gitlink has the new release.ts, it releases.
  fs.writeFileSync(path.join(root, "scripts/release.ts"), "process.env.GASHO_GITLINK_URL;\n");
  change("senju/src/main.rs");
  const p = await planOf(root, { published: [], versionsUrl: series("1.9") });
  assert.equal(p.release?.version, "1.9.0");
});

test("a gitlink that cannot be read, or is not a commit here, stops the plan", async () => {
  const { root } = repo(["senju-v1.8.0"]);
  const missing = pathToFileURL(path.join(dir, "missing-gitlink.json")).href;
  for (const url of [missing, versionsUrl("<html>"), versionsUrl('{"type": "dir"}'), versionsUrl('{"sha": "abc"}')]) {
    await assert.rejects(planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), gitlinkUrl: url }), /cannot read the gitlink/, url);
  }
  // No origin to fetch it from.
  await assert.rejects(planOf(root, { published: ["1.8.0"], versionsUrl: series("1.8"), gitlinkUrl: gitlinkUrl("f".repeat(40)) }), /not a commit of this repository/);
  // The first release too.
  const fresh = repo();
  await assert.rejects(planOf(fresh.root, { published: [], versionsUrl: series("1.8"), gitlinkUrl: missing }), /cannot read the gitlink/);
});

test("the gitlink is the sha of the contents API, or the sha alone; $GASHO_GITLINK_URL reads another", async () => {
  const sha = "796be8ada6f0c3fd671cf6e03bbe5b0b775dc7da";
  assert.equal(parseGitlink(JSON.stringify({ type: "submodule", sha })), sha);
  assert.equal(parseGitlink(`${sha}\n`), sha);
  for (const bad of ["", "{}", "not json", '{"sha": 1}', sha.slice(1), `{"sha": "${sha.toUpperCase()}"}`]) assert.throws(() => parseGitlink(bad), Error, bad);

  const before = process.env.GASHO_GITLINK_URL;
  process.env.GASHO_GITLINK_URL = versionsUrl(sha);
  try {
    assert.equal(await readGitlink(), sha);
  } finally {
    if (before === undefined) delete process.env.GASHO_GITLINK_URL;
    else process.env.GASHO_GITLINK_URL = before;
  }
});

test("the gitlink is read over http too, with the token", async () => {
  const sha = "796be8ada6f0c3fd671cf6e03bbe5b0b775dc7da";
  let auth: string | undefined;
  const server = http.createServer((req, res) => {
    auth = req.headers.authorization;
    if (req.url === "/contents/Gasho.Senju") res.end(JSON.stringify({ type: "submodule", sha }));
    else res.writeHead(404).end("Not Found");
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const before = process.env.GH_TOKEN;
  process.env.GH_TOKEN = "t0ken";
  try {
    const { port } = server.address() as { port: number };
    assert.equal(await readGitlink(`http://127.0.0.1:${port}/contents/Gasho.Senju`), sha);
    assert.equal(auth, "Bearer t0ken");
    await assert.rejects(readGitlink(`http://127.0.0.1:${port}/contents/missing`), /404/);
  } finally {
    if (before === undefined) delete process.env.GH_TOKEN;
    else process.env.GH_TOKEN = before;
    server.close();
  }
});

test("the release says the pull request of Gasho.Epic that moved the gitlink", async () => {
  const { root } = repo();
  const epic = { number: 217, title: "submodule を更新する: Gasho.Senju（#68）", issue: 68 };
  const p = await planOf(root, { published: [], versionsUrl: series("1.8"), epicPull: () => epic });
  assert.deepEqual(p.release?.epic, epic);
  assert.equal(epicIssue(epic.title), 68);
  assert.equal(epicIssue("submodule を更新する"), undefined);
  assert.equal(
    releaseNotes("1.8.1", "1.8.0", [], undefined, epic),
    "gasho-senju 1.8.0 → 1.8.1（修正）\n\n## マージした PR\n\nなし（main に直接入った変更）\n\n## 元にした 4rtofl/Gasho.Epic の PR\n\n- 4rtofl/Gasho.Epic#217 submodule を更新する: Gasho.Senju（#68）（4rtofl/Gasho.Epic#68）\n",
  );
});

test("a run builds the new version, or that of the tag still to publish", () => {
  const base = "0".repeat(40);
  assert.equal(buildVersion({ base, ref: base, release: { from: "1.8.0", version: "1.8.1", tag: "senju-v1.8.1", bump: "patch", why: "修正", pulls: [] } }), "1.8.1");
  assert.equal(buildVersion({ base, ref: "senju-v1.8.1", pending: "senju-v1.8.1" }), "1.8.1");
  assert.equal(buildVersion({ base, ref: base }), undefined);
  assert.equal(buildVersion({ base, ref: base, trial: { version: "0.1.0" } }), "0.1.0");
});

test("a trial builds the commit of the pull request with the version of its source, and is never tagged", () => {
  const { root, git } = repo(["senju-v1.8.0"]);
  const head = git("rev-parse", "HEAD");
  const plan = trialPlan(root, head);
  assert.deepEqual(plan, { base: head, ref: head, trial: { version: "0.1.0" } });
  const out = planOutputs(plan);
  assert.equal(out.todo, "true");
  assert.equal(out.release, "false");
  assert.equal(out.pending, "");
  assert.deepEqual(tagRelease(plan, root), { tag: "", made: false });
  assert.equal(git("tag", "--list"), "senju-v1.8.0");
});

test("the series and its Gasho.Epic issue are read back from the tag of the version", () => {
  assert.deepEqual(seriesFromMessage(tagMessage({ from: "1.7.3", version: "1.8.0", tag: "senju-v1.8.0", bump: "series", why: "系列 1.8 に上げる。4rtofl/Gasho.Epic#107", pulls: [30] }), "1.8.0"), { series: "1.8", issue: 107 });
  const message = "gasho-senju 1.8.0 を公開する\n\ngasho-senju 1.7.3 → 1.8.0（系列 1.8 に上げる。4rtofl/Gasho.Epic#107）：#30\n";
  assert.deepEqual(seriesFromMessage(message, "1.8.0"), { series: "1.8", issue: 107 });
  assert.equal(seriesFromMessage(message, "1.9.0"), undefined);
  assert.equal(seriesFromMessage("gasho-senju 1.8.1 を公開する\n\ngasho-senju 1.8.0 → 1.8.1（修正）\n", "1.8.1"), undefined);
  assert.equal(seriesFromMessage("系列 1.8 に上げる。4rtofl/GashoXEpic#107", "1.8.0"), undefined);
});
