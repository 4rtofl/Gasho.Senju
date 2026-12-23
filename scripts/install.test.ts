// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// install.sh, and how a release fills it in (pack.ts): node --test scripts/*.test.ts
//
// install.sh runs here against a release made up in a temporary folder (GASHO_SENJU_RELEASES=file://…), in a HOME of
// its own, whose gasho-senju only writes down how it was run. uname is faked through PATH for the machine, and so are
// open, pkill, pgrep, sleep and ditto, so that nothing of this machine is opened or stopped: macOS's part runs on Linux
// too.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { APP } from "./native.ts";
import { archiveName, INSTALL_SH, installScript, installTemplate, type Manifest, readInstallScript, shaPlaceholder, zip } from "./pack.ts";

const template = fs.readFileSync(installTemplate(), "utf8");
const made: string[] = [];
after(() => {
  for (const dir of made) fs.rmSync(dir, { recursive: true, force: true });
});

type Machine = "linux-x64" | "darwin-arm64";
const UNAME: Record<string, string> = {
  "linux-x64": "Linux x86_64",
  "darwin-arm64": "Darwin arm64",
  "linux-arm64": "Linux aarch64",
};

test("a release writes its version and the SHA-256 of the archives of macOS and Linux into install.sh", () => {
  assert.equal(shaPlaceholder("darwin-arm64"), "@SHA256_DARWIN_ARM64@");
  const manifest: Manifest = {
    version: "1.2.3",
    platforms: {
      "linux-x64": { file: archiveName("linux-x64"), sha256: "a".repeat(64), size: 1 },
      "windows-x64": { file: archiveName("windows-x64"), sha256: "b".repeat(64), size: 1 },
    },
  };
  const text = installScript(template, manifest);
  assert.deepEqual(readInstallScript(text), { version: "1.2.3", sha256: { "darwin-arm64": "", "linux-x64": "a".repeat(64) } });
  assert.doesNotMatch(text, /@(VERSION|SHA256_[A-Z0-9_]+)@/);
  // The rest of it as it is.
  assert.equal(text.split("\n").length, template.split("\n").length);
  assert.throws(() => installScript(`${template}\nX="@SHA256_PLAN9_MIPS@"\n`, manifest), /@SHA256_PLAN9_MIPS@ is left unfilled/);
});

interface Made {
  dir: string;
  home: string;
  apps: string;
  releases: string;
  script: string;
  /** What gasho-senju, open, pkill and sleep were run with, a line each. */
  log: string;
}

/** The user install.sh runs as, as pkill and pgrep are told it. */
const UID = String(process.getuid!());

/** The gasho-senju running on the machine: how many times pgrep still finds this user's, and whether another user's runs. */
interface Running {
  mine?: number;
  others?: boolean;
}

function setRunning(m: Made, r: Running): void {
  fs.writeFileSync(`${m.log}.mine`, `${r.mine ?? 0}\n`);
  if (r.others) fs.writeFileSync(`${m.log}.others`, "");
}

/** What each program made up here does first: it writes down that it was given the code (GASHO_SENJU_CODE), if so. */
const noteCode = (log: string, name: string) => `[ -z "\${GASHO_SENJU_CODE+set}" ] || echo "${name} $GASHO_SENJU_CODE" >> "${log}.code"`;

/** The programs install.sh may run, put first in PATH: they write down how they were run, in `log`. */
function fakeTools(dir: string, machine: string, log: string): string {
  const bin = path.join(dir, "bin");
  fs.mkdirSync(bin);
  const [os_, arch] = UNAME[machine]!.split(" ");
  const tool = (name: string, body: string) => fs.writeFileSync(path.join(bin, name), `#!/bin/sh\n${noteCode(log, name)}\n${body}\n`, { mode: 0o755 });
  tool("uname", `case "$1" in -s) echo ${os_} ;; -m) echo ${arch} ;; *) echo ${os_} ;; esac`);
  tool("open", `echo "open $*" >> "${log}"`);
  tool("pkill", `echo "pkill $*" >> "${log}"`);
  tool("sleep", `echo "sleep $*" >> "${log}"`);
  // Nothing is running, unless setRunning says so. Without -U it finds every user's; pkill ends none of another user's.
  tool(
    "pgrep",
    `case " $* " in
  *" -U ${UID} "*) ;;
  *" -U "*) echo "pgrep $*: not the user who runs install.sh" >&2; exit 2 ;;
  *) [ ! -e "${log}.others" ] || exit 0 ;;
esac
n=$(cat "${log}.mine" 2>/dev/null || echo 0)
[ "$n" -gt 0 ] || exit 1
echo $((n - 1)) > "${log}.mine"`,
  );
  // macOS's ditto, as install.sh runs it (ditto -x -k <zip> <folder>), done with unzip.
  tool("ditto", `[ "$1 $2" = "-x -k" ] || { echo "ditto $*: not as install.sh runs it" >&2; exit 2; }\nunzip -q "$3" -d "$4"`);
  return bin;
}

/**
 * A gasho-senju that writes down how it was run; register takes the code from --code, else from GASHO_SENJU_CODE, and
 * writes the registration where gasho-senju keeps it.
 */
function fakeSenju(log: string, o: { registerExit?: number; versionExit?: number }): string {
  return `#!/bin/sh
${noteCode(log, "gasho-senju $1")}
echo "gasho-senju $*" >> "${log}"
case "$1" in
  register)
    case " $* " in *" --code "*) ;; *) [ -n "\${GASHO_SENJU_CODE:-}" ] || { echo "gasho-senju: register needs a code" >&2; exit 1; } ;; esac
    [ ${o.registerExit ?? 0} = 0 ] || { echo "gasho-senju: the Gasho server refused the code" >&2; exit ${o.registerExit}; }
    mkdir -p "$HOME/.config/gasho" && echo '{"server":"x","deviceId":"d","token":"t","name":"n"}' > "$HOME/.config/gasho/senju.json" ;;
  version)
    [ ${o.versionExit ?? 0} = 0 ] || { echo "gasho-senju: error while loading shared libraries: libpipewire-0.3.so.0" >&2; exit ${o.versionExit}; }
    echo "gasho-senju 1.0.0" ;;
esac
`;
}

/** A release of 1.0.0 for `machine` in <dir>/releases/1.0.0/, and its install.sh. */
function makeRelease(machine: Machine, o: { registerExit?: number; versionExit?: number; badSha?: boolean } = {}): Made {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "senju-install-test-"));
  made.push(dir);
  const log = path.join(dir, "ran.log");
  const home = path.join(dir, "home");
  const apps = path.join(dir, "Applications");
  fs.mkdirSync(home);
  fs.mkdirSync(apps);
  const releases = path.join(dir, "releases");
  fs.mkdirSync(path.join(releases, "1.0.0"), { recursive: true });
  const file = archiveName(machine);
  const archive = path.join(releases, "1.0.0", file);
  const program = fakeSenju(log, o);
  if (machine === "darwin-arm64") {
    const entry = (rel: string, data: string, mode = 0o644) => ({ name: `${APP}/${rel}`, data: Buffer.from(data), mode });
    fs.writeFileSync(archive, zip([entry("Contents/Info.plist", "<plist/>\n"), entry("Contents/MacOS/gasho-senju", program, 0o755)]));
  } else {
    const unpacked = path.join(dir, "unpacked");
    fs.mkdirSync(unpacked);
    fs.writeFileSync(path.join(unpacked, "gasho-senju"), program, { mode: 0o755 });
    const tar = spawnSync("tar", ["-czf", archive, "-C", unpacked, "gasho-senju"]);
    assert.equal(tar.status, 0, String(tar.stderr));
  }
  const sha = o.badSha ? "0".repeat(64) : crypto.createHash("sha256").update(fs.readFileSync(archive)).digest("hex");
  const script = path.join(dir, INSTALL_SH);
  fs.writeFileSync(script, installScript(template, { version: "1.0.0", platforms: { [machine]: { file, sha256: sha, size: 0 } } }));
  return { dir, home, apps, releases, script, log };
}

/**
 * A program of the system's that fails as on a full disk, a part of its file written, when `when` (a condition of sh)
 * holds: install.sh runs it as <name> <from> <to>.
 */
function failing(name: "cp" | "mv", when: string, part: string): string {
  return `if ${when}; then\n  ${part}\n  echo "${name}: $2: No space left on device" >&2\n  exit 1\nfi\nexec /bin/${name} "$@"`;
}

/**
 * Runs install.sh as `curl … | sh -s -- …` does (the script on stdin), as `machine`, in a desktop session or not, with
 * `tools` (the text of each) in place of the system's.
 */
function runScript(m: Made, machine: string, args: string[], o: { desktop?: boolean; env?: Record<string, string>; tools?: Record<string, string> } = {}) {
  const tmp = path.join(m.dir, "tmp");
  fs.mkdirSync(tmp, { recursive: true });
  const bin = fs.existsSync(path.join(m.dir, "bin")) ? path.join(m.dir, "bin") : fakeTools(m.dir, machine, m.log);
  for (const [name, body] of Object.entries(o.tools ?? {})) fs.writeFileSync(path.join(bin, name), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v !== undefined && !/^(DISPLAY|WAYLAND_DISPLAY|XDG_CONFIG_HOME|GASHO_SENJU_CONFIG|GASHO_SENJU_CODE)$/.test(k)) env[k] = v;
  }
  Object.assign(env, {
    PATH: `${bin}:${process.env.PATH}`,
    HOME: m.home,
    TMPDIR: tmp,
    GASHO_SENJU_RELEASES: `file://${m.releases}`,
    GASHO_SENJU_APPLICATIONS: m.apps,
    ...(o.desktop ? { DISPLAY: ":0" } : {}),
    ...o.env,
  });
  return spawnSync("sh", ["-s", "--", ...args], { input: fs.readFileSync(m.script), encoding: "utf8", env });
}

function ran(m: Made): string[] {
  return fs.existsSync(m.log) ? fs.readFileSync(m.log, "utf8").split("\n").filter(Boolean) : [];
}

/** The programs that were given the code in GASHO_SENJU_CODE, and the code: "<program> <code>". */
function givenCode(m: Made): string[] {
  return fs.existsSync(`${m.log}.code`) ? fs.readFileSync(`${m.log}.code`, "utf8").split("\n").filter(Boolean) : [];
}

/** Waits for gasho-senju started in the background to write down that it ran. */
async function ranEventually(m: Made, line: string): Promise<string[]> {
  for (let i = 0; i < 50 && !ran(m).includes(line); i++) await new Promise((r) => setTimeout(r, 100));
  return ran(m);
}

const REGISTER = ["--server", "http://gasho:7740", "--code", "ABCD-1234"];

test("on Linux, install.sh checks the release, registers it, puts it in ~/.local/bin and starts it in the desktop and at each login", async () => {
  const m = makeRelease("linux-x64");
  const r = runScript(m, "linux-x64", [...REGISTER, "--name", "my desk"], { desktop: true });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /downloading gasho-senju 1\.0\.0 for linux-x64 from file:\/\/.*\/1\.0\.0\/gasho-senju-linux-x64\.tar\.gz/);
  assert.match(r.stdout, /checked its SHA-256/);
  const program = path.join(m.home, ".local/bin/gasho-senju");
  assert.ok(fs.statSync(program).mode & 0o100);
  const autostart = fs.readFileSync(path.join(m.home, ".config/autostart/local.gasho.senju.desktop"), "utf8");
  assert.match(autostart, /^\[Desktop Entry\]\nType=Application\nName=Gasho Senju\n/);
  assert.match(autostart, new RegExp(`\\nExec="${program}" run\\n`));
  const lines = await ranEventually(m, "gasho-senju run");
  assert.deepEqual(lines, [
    "gasho-senju version",
    "gasho-senju register --server http://gasho:7740 --name my desk",
    `pkill -U ${UID} -x gasho-senju`,
    "gasho-senju run",
  ]);
  assert.deepEqual(givenCode(m), ["gasho-senju register ABCD-1234"]);
  assert.match(r.stdout, /started gasho-senju/);
  // The temporary folder is gone.
  assert.deepEqual(fs.readdirSync(path.join(m.dir, "tmp")), []);
});

test("on Linux outside a desktop session, install.sh leaves gasho-senju to start at the next login", () => {
  const m = makeRelease("linux-x64");
  const r = runScript(m, "linux-x64", REGISTER);
  assert.equal(r.status, 0, r.stderr);
  assert.ok(fs.existsSync(path.join(m.home, ".config/autostart/local.gasho.senju.desktop")));
  assert.ok(!ran(m).includes("gasho-senju run"));
  assert.match(r.stdout, /no desktop session here .*: gasho-senju starts the next time you log in to the desktop/);
});

test("on macOS, install.sh puts Gasho Senju.app in /Applications, registers it, opens it with LaunchServices and at each login", () => {
  const m = makeRelease("darwin-arm64");
  const r = runScript(m, "darwin-arm64", REGISTER);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /downloading gasho-senju 1\.0\.0 for darwin-arm64 from file:\/\/.*\/1\.0\.0\/gasho-senju-darwin-arm64\.zip/);
  const app = path.join(m.apps, APP);
  assert.ok(fs.statSync(path.join(app, "Contents/MacOS/gasho-senju")).mode & 0o100);
  assert.deepEqual(ran(m), ["gasho-senju register --server http://gasho:7740", `pkill -U ${UID} -x gasho-senju`, `open -a ${app}`]);
  assert.deepEqual(givenCode(m), ["gasho-senju register ABCD-1234"]);
  const agent = fs.readFileSync(path.join(m.home, "Library/LaunchAgents/org.4rtofl.gasho-senju.login.plist"), "utf8");
  assert.match(agent, /<key>Label<\/key>\s*<string>org\.4rtofl\.gasho-senju\.login<\/string>/);
  assert.match(agent, new RegExp(`<key>ProgramArguments</key>\\s*<array>\\s*<string>/usr/bin/open</string>\\s*<string>-a</string>\\s*<string>${app}</string>\\s*</array>`));
  assert.match(agent, /<key>RunAtLoad<\/key>\s*<true\/>/);
  assert.match(r.stdout, /screen recording and accessibility/);
  assert.deepEqual(fs.readdirSync(path.join(m.dir, "tmp")), []);
});

test("on macOS, an app there is replaced by the new one", () => {
  const m = makeRelease("darwin-arm64");
  const old = path.join(m.apps, APP, "Contents");
  fs.mkdirSync(old, { recursive: true });
  fs.writeFileSync(path.join(old, "old-file"), "of the version before\n");
  const r = runScript(m, "darwin-arm64", REGISTER);
  assert.equal(r.status, 0, r.stderr);
  assert.ok(!fs.existsSync(path.join(old, "old-file")));
  assert.ok(fs.existsSync(path.join(old, "MacOS/gasho-senju")));
  assert.deepEqual(fs.readdirSync(m.apps), [APP]);
});

test("on Linux, a new gasho-senju that cannot be written leaves the one running as it is", () => {
  const m = makeRelease("linux-x64");
  const bin = path.join(m.home, ".local/bin");
  fs.mkdirSync(bin, { recursive: true });
  fs.writeFileSync(path.join(bin, "gasho-senju"), "the version before\n");
  const r = runScript(m, "linux-x64", REGISTER, { desktop: true, tools: { cp: failing("cp", "true", 'echo part > "$2"') } });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /No space left on device/);
  assert.match(r.stderr, /could not write .*\/\.local\/bin\/gasho-senju\.new, so the gasho-senju here was left as it was/);
  assert.ok(!ran(m).some((l) => l.startsWith("pkill")), ran(m).join("\n"));
  assert.deepEqual(fs.readdirSync(bin), ["gasho-senju"]);
  assert.equal(fs.readFileSync(path.join(bin, "gasho-senju"), "utf8"), "the version before\n");
});

test("on macOS, an app that cannot be replaced is opened again as it was", () => {
  const cases = {
    "the new one cannot be put there": failing("mv", `[ "\${1%/release/*}" != "$1" ]`, 'mkdir -p "$2/Contents" && echo part > "$2/Contents/part"'),
    "the one before cannot be moved away": failing("mv", `[ "\${2%/before.app}" != "$2" ]`, ":"),
  };
  for (const [what, mv] of Object.entries(cases)) {
    const m = makeRelease("darwin-arm64");
    const app = path.join(m.apps, APP);
    fs.mkdirSync(path.join(app, "Contents"), { recursive: true });
    fs.writeFileSync(path.join(app, "Contents/old-file"), "of the version before\n");
    const r = runScript(m, "darwin-arm64", REGISTER, { tools: { mv } });
    assert.equal(r.status, 1, what);
    assert.match(r.stderr, /No space left on device/, what);
    assert.deepEqual(ran(m).slice(-2), [`pkill -U ${UID} -x gasho-senju`, `open -a ${app}`], what);
    assert.deepEqual(fs.readdirSync(app), ["Contents"], what);
    assert.deepEqual(fs.readdirSync(path.join(app, "Contents")), ["old-file"], what);
  }

  // With none before, nothing is left there, nor opened.
  const m = makeRelease("darwin-arm64");
  const r = runScript(m, "darwin-arm64", REGISTER, { tools: { mv: cases["the new one cannot be put there"] } });
  assert.equal(r.status, 1);
  assert.deepEqual(fs.readdirSync(m.apps), []);
  assert.ok(!ran(m).some((l) => l.startsWith("open")), ran(m).join("\n"));
});

test("the new gasho-senju is started even when its start at each login cannot be written", async () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const m = makeRelease(machine);
    // A file where the folder goes.
    const folder = path.join(m.home, machine === "linux-x64" ? ".config/autostart" : "Library/LaunchAgents");
    fs.mkdirSync(path.dirname(folder), { recursive: true });
    fs.writeFileSync(folder, "");
    const r = runScript(m, machine, REGISTER, { desktop: true });
    assert.equal(r.status, 1, machine);
    assert.match(r.stderr, /gasho-senju does not start at the next login/, machine);
    const started = machine === "linux-x64" ? "gasho-senju run" : `open -a ${path.join(m.apps, APP)}`;
    assert.ok((await ranEventually(m, started)).includes(started), `${machine}: ${ran(m).join("\n")}`);
  }
});

test("another user's gasho-senju is neither stopped nor waited for", () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const m = makeRelease(machine);
    setRunning(m, { others: true });
    const r = runScript(m, machine, REGISTER);
    assert.equal(r.status, 0, `${machine}: ${r.stderr}`);
    const lines = ran(m);
    assert.ok(lines.includes(`pkill -U ${UID} -x gasho-senju`), lines.join("\n"));
    assert.ok(!lines.some((l) => l.startsWith("sleep")), lines.join("\n"));
    assert.ok(fs.existsSync(machine === "linux-x64" ? path.join(m.home, ".local/bin/gasho-senju") : path.join(m.apps, APP)), machine);
  }
});

test("the gasho-senju of the user who runs install.sh is waited for, 10 seconds at most, before it is replaced", () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const program = (m: Made) => (machine === "linux-x64" ? path.join(m.home, ".local/bin/gasho-senju") : path.join(m.apps, APP));
    const waits = (m: Made) => ran(m).filter((l) => l === "sleep 1").length;
    const ends = makeRelease(machine);
    setRunning(ends, { mine: 3, others: true });
    const r = runScript(ends, machine, REGISTER);
    assert.equal(r.status, 0, `${machine}: ${r.stderr}`);
    assert.equal(waits(ends), 3, machine);
    assert.ok(fs.existsSync(program(ends)), machine);

    const stays = makeRelease(machine);
    setRunning(stays, { mine: 1000 });
    const late = runScript(stays, machine, REGISTER);
    assert.equal(late.status, 1, machine);
    assert.match(late.stderr, /gasho-senju is still running after 10 seconds/, machine);
    assert.equal(waits(stays), 10, machine);
    assert.ok(!fs.existsSync(program(stays)), machine);
  }
});

test("GASHO_SENJU_CODE registers without --code: the code is in no argument, and only gasho-senju register is given it", async () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const m = makeRelease(machine);
    const r = runScript(m, machine, ["--server", "http://gasho:7740"], { desktop: true, env: { GASHO_SENJU_CODE: "ABCD-1234" } });
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /registered gasho-senju with http:\/\/gasho:7740/, machine);
    assert.ok(fs.existsSync(path.join(m.home, ".config/gasho/senju.json")), machine);
    const last = machine === "linux-x64" ? "gasho-senju run" : `open -a ${path.join(m.apps, APP)}`;
    const lines = await ranEventually(m, last);
    assert.ok(lines.includes("gasho-senju register --server http://gasho:7740"), lines.join("\n"));
    assert.ok(lines.includes(last), lines.join("\n"));
    assert.ok(!lines.some((l) => l.includes("ABCD-1234")), lines.join("\n"));
    assert.deepEqual(givenCode(m), ["gasho-senju register ABCD-1234"], machine);
  }
});

test("--code is used rather than GASHO_SENJU_CODE", () => {
  const m = makeRelease("linux-x64");
  const r = runScript(m, "linux-x64", REGISTER, { env: { GASHO_SENJU_CODE: "WXYZ-9876" } });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(givenCode(m), ["gasho-senju register ABCD-1234"]);
});

test("GASHO_SENJU_CODE without --server is refused before anything is downloaded, as --code is", () => {
  const m = makeRelease("linux-x64");
  const r = runScript(m, "linux-x64", [], { env: { GASHO_SENJU_CODE: "ABCD-1234" } });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /give both --server and .*GASHO_SENJU_CODE/);
  assert.doesNotMatch(r.stdout, /downloading/);
  assert.deepEqual(ran(m), []);
});

test("without --server and --code, install.sh updates a gasho-senju registered before, and refuses one never registered", async () => {
  const m = makeRelease("linux-x64");
  const none = runScript(m, "linux-x64", [], { desktop: true });
  assert.equal(none.status, 1);
  assert.match(none.stderr, /gasho-senju is not registered on this machine .*: give --server and --code/);
  assert.ok(!fs.existsSync(path.join(m.home, ".local/bin/gasho-senju")));

  fs.mkdirSync(path.join(m.home, ".config/gasho"), { recursive: true });
  fs.writeFileSync(path.join(m.home, ".config/gasho/senju.json"), "{}\n");
  const again = runScript(m, "linux-x64", [], { desktop: true });
  assert.equal(again.status, 0, again.stderr);
  const lines = await ranEventually(m, "gasho-senju run");
  assert.ok(!lines.some((l) => l.startsWith("gasho-senju register")), lines.join("\n"));
  assert.ok(fs.existsSync(path.join(m.home, ".local/bin/gasho-senju")));
});

test("the registration GASHO_SENJU_CONFIG names is the one looked for", () => {
  const m = makeRelease("linux-x64");
  const config = path.join(m.dir, "elsewhere.json");
  fs.writeFileSync(config, "{}\n");
  const r = runScript(m, "linux-x64", [], { env: { GASHO_SENJU_CONFIG: config } });
  assert.equal(r.status, 0, r.stderr);
});

test("--server without --code, or an option it does not know, is refused before anything is downloaded", () => {
  for (const args of [["--server", "http://gasho:7740"], ["--code", "ABCD-1234"], [...REGISTER, "--force"], ["--server"]]) {
    const m = makeRelease("linux-x64");
    const r = runScript(m, "linux-x64", args);
    assert.equal(r.status, 1, args.join(" "));
    assert.match(r.stderr, /usage: .*install\.sh .*--server <url> --code <code>/, args.join(" "));
    assert.doesNotMatch(r.stdout, /downloading/, args.join(" "));
    assert.deepEqual(ran(m), []);
  }
});

test("a code the Gasho server refuses changes nothing", () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const m = makeRelease(machine, { registerExit: 1 });
    const r = runScript(m, machine, REGISTER, { desktop: true });
    assert.equal(r.status, 1, machine);
    assert.match(r.stderr, /the Gasho server refused the code/, machine);
    assert.match(r.stderr, /could not register gasho-senju with http:\/\/gasho:7740, so nothing was changed/, machine);
    assert.ok(!fs.existsSync(path.join(m.home, ".local/bin")), machine);
    assert.ok(!fs.existsSync(path.join(m.home, ".config/autostart")), machine);
    assert.ok(!fs.existsSync(path.join(m.home, "Library")), machine);
    assert.deepEqual(fs.readdirSync(m.apps), [], machine);
    assert.ok(!ran(m).some((l) => l.startsWith("pkill") || l.startsWith("open")), machine);
    assert.deepEqual(fs.readdirSync(path.join(m.dir, "tmp")), [], machine);
  }
});

test("on Linux, a gasho-senju that cannot start here (no PipeWire's library) is not installed", () => {
  const m = makeRelease("linux-x64", { versionExit: 127 });
  const r = runScript(m, "linux-x64", REGISTER, { desktop: true });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /libpipewire-0\.3\.so\.0/);
  assert.match(r.stderr, /gasho-senju 1\.0\.0 cannot start on this machine/);
  assert.ok(!fs.existsSync(path.join(m.home, ".local/bin")));
  assert.ok(!ran(m).some((l) => l.startsWith("gasho-senju register")));
});

test("an archive whose SHA-256 does not match is not unpacked nor run", () => {
  for (const machine of ["linux-x64", "darwin-arm64"] as const) {
    const m = makeRelease(machine, { badSha: true });
    const r = runScript(m, machine, REGISTER);
    assert.equal(r.status, 1, machine);
    assert.match(r.stderr, /has SHA-256 [0-9a-f]{64}, not 0{64}: it is not the release of gasho-senju 1\.0\.0, so nothing was changed/, machine);
    assert.deepEqual(ran(m), [], machine);
    assert.deepEqual(fs.readdirSync(path.join(m.dir, "tmp")), [], machine);
  }
});

test("a release that is not there stops install.sh", () => {
  const m = makeRelease("linux-x64");
  fs.rmSync(path.join(m.releases, "1.0.0"), { recursive: true });
  const r = runScript(m, "linux-x64", REGISTER);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /could not download file:\/\//);
  assert.deepEqual(ran(m), []);
});

test("on another machine install.sh says which it runs on, and the template refuses to run", () => {
  const m = makeRelease("linux-x64");
  const r = runScript(m, "linux-arm64", REGISTER);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /no release for this machine \(Linux aarch64\); it runs on macOS \(Apple silicon\) and Linux \(x86_64\)/);
  assert.deepEqual(ran(m), []);

  // A release without the archive of a supported machine.
  const mac = makeRelease("linux-x64");
  const none = runScript(mac, "darwin-arm64", REGISTER);
  assert.equal(none.status, 1);
  assert.match(none.stderr, /gasho-senju 1\.0\.0 has no release for darwin-arm64/);

  fs.writeFileSync(m.script, template);
  const t = runScript(m, "linux-x64", REGISTER);
  assert.equal(t.status, 1);
  assert.match(t.stderr, /this is the template of install.sh/);
});
