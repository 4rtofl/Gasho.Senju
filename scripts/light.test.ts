// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// What CI leaves out for a pull request that touches nothing of the program (4rtofl/Gasho.Epic#2221): the judgement
// (light.ts), the step that runs it, on git repositories made here, and the jobs of ci.yml and build.yml that go by it:
// node --test scripts/*.test.ts
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, describe, it } from "node:test";
import { ROOT } from "./cargo.ts";
import { judge, skippable } from "./light.ts";
import { SOURCES } from "./native.ts";

const A = "a".repeat(40);
const B = "b".repeat(40);
const Z = "0".repeat(40);
/** One entry of `git diff-tree -r -z --raw`. */
const entry = (file: string, o: { from?: string; to?: string; status?: string } = {}) =>
  `:${o.from ?? "100644"} ${o.to ?? "100644"} ${A} ${B} ${o.status ?? "M"}\0${file}\0`;
const light = (raw: string) => judge(raw).light;

/** Files of each kind in the list. */
const LISTED = [
  "AGENTS.md",
  "CONTRIBUTING.md",
  "README.en.md",
  "docs/release.md",
  "docs/images/new.webp",
  "infra/install/src/install.ts",
  "infra/install/package-lock.json",
  "LICENSES/MPL-2.0.txt",
  "REUSE.toml",
  ".github/chusai.json",
  ".github/ISSUE_TEMPLATE/config.yml",
  ".github/workflows/chusai.yml",
  ".github/workflows/sub-pr-auto-merge.yml",
];
/** Files that are not, some with a name close to the list's. */
const UNLISTED = [
  ...SOURCES,
  ".github/workflows/build.yml",
  ".github/workflows/ci.yml",
  ".github/workflows/new.yml",
  ".github/workflows/release.yml",
  ".gitignore",
  "LICENSE",
  "core/README.md",
  "docs",
  "docs.rs",
  "macos/ci/prepare-test.sh",
  "new.txt",
  "rustfmt.toml",
  "scripts/install.sh",
  "scripts/light.ts",
  "scripts/notes.md",
  "senju/docs/usage.md",
  "senju/tests/x11.rs",
  "testhub/src/lib.rs",
  "wayland/tests/Dockerfile",
];

describe("judge", () => {
  it("is light when every file is in the list: changed, put in or taken out", () => {
    for (const file of LISTED) assert.equal(light(entry(file)), true, file);
    assert.equal(light(LISTED.map((f) => entry(f)).join("")), true);
    assert.equal(light(`:000000 100644 ${Z} ${B} A\0docs/new.md\0:100644 000000 ${A} ${Z} D\0docs/usage.md\0`), true);
  });
  it("is full with any other file: changed, put in or taken out", () => {
    for (const file of UNLISTED) {
      assert.equal(light(entry(file)), false, file);
      assert.equal(light(entry("docs/usage.md") + entry(file)), false, file);
      assert.equal(light(entry("docs/usage.md") + `:100644 000000 ${A} ${Z} D\0${file}\0`), false, file);
      assert.equal(light(`:000000 100644 ${Z} ${B} A\0${file}\0` + entry("docs/usage.md")), false, file);
    }
  });
  it("is full with a link or a submodule, in the list too", () => {
    assert.equal(light(entry("docs/usage.md", { to: "120000", status: "T" })), false);
    assert.equal(light(`:000000 160000 ${Z} ${B} A\0infra/new\0`), false);
  });
  it("is full when it cannot read what changed", () => {
    for (const raw of ["", "x", "\0", entry("docs/a.md").slice(0, -1), `${entry("docs/a.md")}x`, entry(""), "fatal: bad object HEAD^1\n"]) {
      assert.equal(light(raw), false, JSON.stringify(raw));
    }
  });
});

describe("the list", () => {
  const tracked = execFileSync("git", ["ls-files", "-z"], { cwd: ROOT, encoding: "utf8" }).split("\0").filter(Boolean);
  it("has nothing of the workspace's crates", () => {
    const members = /^members = \[([^\]]*)\]/m.exec(fs.readFileSync(path.join(ROOT, "Cargo.toml"), "utf8"))?.[1].match(/[^", ]+/g);
    assert.ok(members?.length);
    for (const m of members) assert.deepEqual(tracked.filter((f) => f.startsWith(`${m}/`) && skippable(f)), [], m);
  });
  it("has nothing the program or its tests are built with (include_str! and the like)", () => {
    for (const file of tracked.filter((f) => f.endsWith(".rs"))) {
      for (const [, name] of fs.readFileSync(path.join(ROOT, file), "utf8").matchAll(/\binclude(?:_str|_bytes)?!\s*\(\s*"([^"]+)"/g)) {
        assert.equal(skippable(path.posix.join(path.posix.dirname(file), name)), false, `${file} includes ${name}`);
      }
    }
  });
});

// ---- ci.yml and build.yml ----

interface Step {
  text: string;
  id?: string;
  if?: string;
  run?: string;
}
interface Job {
  /** What comes before its steps. */
  head: string;
  name?: string;
  if?: string;
  needs?: string;
  runsOn?: string;
  steps: Step[];
}

/** The workflow's jobs, as far as this test reads them (no YAML parser: scripts/ has no dependencies). */
function jobsOf(yaml: string): Record<string, Job> {
  const lines = yaml.split("\n").filter((l) => !/^\s*#/.test(l));
  const jobs = lines.slice(lines.indexOf("jobs:") + 1).join("\n").split(/^  (?=[\w-]+:$)/m).slice(1);
  return Object.fromEntries(
    jobs.map((text) => {
      const [head, ...rest] = text.split(/^    steps:\n/m);
      const top = (k: string) => new RegExp(`^    ${k}: (.*)$`, "m").exec(head)?.[1];
      const steps = rest.join("").split(/^      - /m).slice(1).map((s) => {
        const step = `        ${s}`;
        const key = (k: string) => new RegExp(`^        ${k}: (.*)$`, "m").exec(step)?.[1];
        const block = /^        run: \|\n((?:          .*\n?|\n)+)/m.exec(step)?.[1].replace(/^          /gm, "");
        return { text: step, id: key("id"), if: key("if"), run: block ?? key("run") };
      });
      return [text.slice(0, text.indexOf(":")), { head, name: top("name"), if: top("if"), needs: top("needs"), runsOn: top("runs-on"), steps }];
    }),
  );
}

const WORKFLOWS = ["ci.yml", "build.yml"] as const;
const yaml = Object.fromEntries(WORKFLOWS.map((w) => [w, fs.readFileSync(path.join(ROOT, ".github/workflows", w), "utf8")]));
const jobs = Object.fromEntries(WORKFLOWS.map((w) => [w, jobsOf(yaml[w])]));
/** The jobs whose steps are left out, and those that always run. A new job goes into one of the two. */
const HEAVY = {
  "ci.yml": ["clippy", "test", "test-wayland", "clippy-windows", "test-windows", "darwin"],
  "build.yml": ["build", "run"],
};
const ALWAYS = { "ci.yml": ["fmt", "scripts", "install-worker"], "build.yml": [] };
const FULL = "needs.changes.outputs.light != 'true'";
const heavy = WORKFLOWS.flatMap((w) => HEAVY[w].map((id) => ({ where: `${w}: ${id}`, id, job: jobs[w][id] })));

describe("the workflows", () => {
  it("have no job this test does not know", () => {
    for (const w of WORKFLOWS) assert.deepEqual(Object.keys(jobs[w]).sort(), ["changes", ...HEAVY[w], ...ALWAYS[w]].sort(), w);
  });
  it("leave out no check by paths: a required check that does not come stops the pull request", () => {
    for (const w of WORKFLOWS) assert.doesNotMatch(yaml[w], /^\s+paths(-ignore)?:/m, w);
  });
  // A pull request on another's branch is compared with that branch: were its base changed to main later, the checks it
  // passed light would stay, with the other's commits in it that no check has seen.
  it("judge on a pull request into main only: on main, by hand and into another branch, everything runs", () => {
    assert.match(yaml["ci.yml"], /^  push:\n    branches: \[main\]$/m);
    assert.match(yaml["build.yml"], /^  workflow_dispatch:$/m);
    for (const w of WORKFLOWS) {
      const { changes } = jobs[w];
      assert.equal(changes.if, "github.event_name == 'pull_request' && github.base_ref == 'main'", w);
      assert.match(changes.head, /^    outputs:\n      light: \$\{\{ steps\.light\.outputs\.light \}\}$/m, w);
      assert.match(changes.head, /^    runs-on: ubuntu-latest$/m, w);
    }
  });
  it("run everything when the judgement fails: its step or its whole job", () => {
    for (const w of WORKFLOWS) {
      const step = jobs[w].changes.steps.find((s) => s.id === "light");
      assert.match(step?.text ?? "", /^        continue-on-error: true$/m, w);
      assert.match(jobs[w].changes.steps[0].text, /^          fetch-depth: 2\b/m, w);
    }
    // Without `if`, a job whose `needs` failed is skipped, and a skipped required check counts as passed.
    for (const { where, id, job } of heavy) {
      if (id === "run") {
        assert.equal(job.needs, "[changes, build]", where);
        assert.equal(job.if, "${{ !cancelled() && needs.build.result == 'success' }}", where);
      } else {
        assert.equal(job.needs, "changes", where);
        assert.equal(job.if, "${{ !cancelled() }}", where);
      }
    }
  });
  it("leave out every step of the heavy jobs, and nothing but the steps: the checks come with their names", () => {
    for (const { where, job } of heavy) {
      assert.ok(job.steps.length, where);
      for (const s of job.steps) {
        const terms = (s.if ?? "").replace(/^\$\{\{ (.*) \}\}$/, "$1").split(" && ");
        assert.ok(terms.includes(FULL) && !s.if?.includes("||"), `${where}: ${s.text}`);
      }
    }
    // The required checks (CONTRIBUTING.md「必須のチェック」).
    assert.equal(jobs["ci.yml"].fmt.name, "fmt");
    assert.equal(jobs["ci.yml"].clippy.name, "clippy (linux-x64)");
    assert.equal(jobs["ci.yml"].test.name, "test (linux-x64)");
    // The others, as they were.
    assert.equal(jobs["ci.yml"]["test-wayland"].name, "test (linux-wayland-${{ matrix.desktop }})");
    assert.equal(jobs["ci.yml"]["clippy-windows"].name, "clippy (windows-x64)");
    assert.equal(jobs["ci.yml"]["test-windows"].name, "test (windows-x64)");
    assert.equal(jobs["ci.yml"].darwin.name, "darwin-arm64");
    assert.equal(jobs["build.yml"].build.name, "build (linux-x64)");
    assert.equal(jobs["build.yml"].run.name, "run (linux-x64, ${{ matrix.image }})");
  });
  it("wait for no runner of macOS or Windows when light", () => {
    const on = (runner: string) => `\${{ needs.changes.outputs.light == 'true' && 'ubuntu-latest' || '${runner}' }}`;
    assert.equal(jobs["ci.yml"]["clippy-windows"].runsOn, on("windows-latest"));
    assert.equal(jobs["ci.yml"]["test-windows"].runsOn, on("windows-latest"));
    assert.equal(jobs["ci.yml"].darwin.runsOn, on("macos-15"));
    for (const { where, id, job } of heavy) {
      if (!["clippy-windows", "test-windows", "darwin"].includes(id)) assert.doesNotMatch(job.head, /macos|windows/, where);
    }
  });
  it("always run the light checks, with what reads the list's files", () => {
    for (const id of ALWAYS["ci.yml"]) {
      const job = jobs["ci.yml"][id];
      assert.equal(job.if, undefined, id);
      assert.equal(job.needs, undefined, id);
      for (const s of job.steps) assert.equal(s.if, undefined, `${id}: ${s.text}`);
    }
    const runs = (id: string) => jobs["ci.yml"][id].steps.map((s) => s.text).join("");
    assert.match(runs("fmt"), /cargo fmt --all --check/);
    assert.match(runs("fmt"), /reuse==[\d.]+ lint/);
    assert.match(runs("scripts"), /node --test scripts\/\*\.test\.ts/);
    assert.match(runs("install-worker"), /run: npm test\n        working-directory: infra\/install/);
  });
});

// ---- The step that judges, as the workflow runs it ----

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "senju-light-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const env = { ...process.env, GIT_CONFIG_GLOBAL: os.devNull, GIT_CONFIG_NOSYSTEM: "1" };
const judgement = fs.readFileSync(path.join(ROOT, "scripts/light.ts"), "utf8");
const BASE = { "scripts/light.ts": judgement, "docs/usage.md": "usage\n", "senju/src/main.rs": "fn main() {}\n", "README.md": "# Senju\n" };

type Git = (...args: string[]) => string;
type Change = (git: Git, put: (file: string, text: string) => void) => void;

/** Runs the step on the merge commit of a pull request that makes `change`, while main makes `mainMoves`. */
function step(change: Change, o: { base?: Record<string, string>; mainMoves?: Change; merge?: boolean; head?: string } = {}) {
  const dir = fs.mkdtempSync(path.join(tmp, "repo-"));
  const git: Git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args], { cwd: dir, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const put = (file: string, text: string) => {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    fs.writeFileSync(path.join(dir, file), text);
  };
  const commit = (message: string) => (git("add", "-A"), git("commit", "-q", "--allow-empty", "-m", message));
  git("init", "-q", "-b", "main");
  for (const [file, text] of Object.entries(o.base ?? BASE)) put(file, text);
  commit("base");
  git("switch", "-q", "-c", "pr");
  change(git, put);
  commit("the pull request");
  const head = git("rev-parse", "HEAD");
  if (o.merge !== false) {
    git("switch", "-q", "main");
    o.mainMoves?.(git, put);
    commit("main goes on");
    git("merge", "-q", "--no-ff", "-m", "merge", "pr");
  }
  const runnerTemp = fs.mkdtempSync(path.join(tmp, "runner-"));
  const output = path.join(runnerTemp, "output");
  fs.writeFileSync(output, "");
  const run = jobs["ci.yml"].changes.steps.find((s) => s.id === "light")?.run;
  assert.ok(run);
  const r = spawnSync("bash", ["-e", "-c", run], {
    cwd: dir,
    encoding: "utf8",
    env: { ...env, HEAD_SHA: o.head ?? head, RUNNER_TEMP: runnerTemp, GITHUB_OUTPUT: output, GITHUB_STEP_SUMMARY: path.join(runnerTemp, "summary.md") },
  });
  return { light: fs.readFileSync(output, "utf8") === "light=true\n", output: fs.readFileSync(output, "utf8"), status: r.status, log: r.stdout + r.stderr };
}

const docs: Change = (_git, put) => put("docs/usage.md", "changed\n");

describe("the step light", () => {
  it("is the same in both workflows", () => {
    const [ci, build] = WORKFLOWS.map((w) => jobs[w].changes);
    assert.deepEqual(build.steps, ci.steps);
  });
  it("is light when only the list's files change, and main's own commits do not count", () => {
    const r = step(docs, { mainMoves: (_git, put) => put("senju/src/main.rs", "fn main() { main() }\n") });
    assert.equal(r.light, true, r.log);
    const moved = step((git) => void git("mv", "docs/usage.md", "docs/use.md"));
    assert.equal(moved.light, true, moved.log);
  });
  it("is full when a file is changed, taken out, or moved into or out of the list", () => {
    const changes: Record<string, Change> = {
      changed: (git, put) => (docs(git, put), put("senju/src/main.rs", "fn main() { main() }\n")),
      "put in": (git, put) => (docs(git, put), put("new.txt", "new\n")),
      "taken out": (git, put) => (docs(git, put), void git("rm", "-q", "senju/src/main.rs")),
      "moved into the list": (git) => void git("mv", "senju/src/main.rs", "docs/main.rs"),
      "moved out of the list": (git) => void git("mv", "docs/usage.md", "senju/src/usage.md"),
    };
    for (const [what, change] of Object.entries(changes)) {
      const r = step(change);
      assert.equal(r.status, 0, `${what}: ${r.log}`);
      assert.equal(r.output, "", `${what}: ${r.log}`);
    }
  });
  it("is full when it cannot tell what changed", () => {
    assert.equal(step(docs, { merge: false }).output, "", "not a merge commit");
    assert.equal(step(docs, { head: B }).output, "", "the merge of another head");
    assert.equal(step(docs, { head: "" }).output, "", "no head");
    assert.equal(step(() => {}).output, "", "no change");
  });
  it("is full when main has no judgement yet, or main's fails", () => {
    const { "scripts/light.ts": _, ...none } = BASE;
    for (const base of [none, { ...BASE, "scripts/light.ts": "throw new Error();\n" }]) {
      const r = step(docs, { base });
      assert.notEqual(r.status, 0);
      assert.equal(r.output, "", r.log);
    }
  });
  it("is judged by main's script, not by the pull request's", () => {
    const yes = 'import { appendFileSync } from "node:fs";\nappendFileSync(process.env.GITHUB_OUTPUT!, "light=true\\n");\n';
    const r = step((git, put) => (docs(git, put), put("scripts/light.ts", yes)));
    assert.equal(r.status, 0, r.log);
    assert.equal(r.output, "", r.log);
  });
});
