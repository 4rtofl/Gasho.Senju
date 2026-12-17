// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// Builds gasho-senju for one machine into native/<platform>/, where pack.ts takes it into the archive of the release.
// Beside it goes the hash of the source it was built from (native/<platform>/source), so that pack.ts never puts a
// program of another source into a release. Needs cargo and rustup.
//
//   node scripts/native.ts <platform>      one of RELEASE_TARGETS (each on a runner of its own:
//                                          .github/workflows/release.yml, and build.yml for linux-x64)
//
// What each machine gets:
//   - linux-x64: native/linux-x64/gasho-senju, linked with glibc and libpipewire-0.3 (the Wayland part's screen
//     capture). It is checked to need no glibc newer than GLIBC_MAX and no other library than LINUX_LIBRARIES, and to
//     be linked with BIND_NOW: the release builds it on Ubuntu 22.04 (a container: scripts/linux-deps.sh), so that it
//     runs on Ubuntu 22.04, Debian 12 and later.
//   - windows-x64: native/windows-x64/gasho-senju.exe, with the C runtime linked in (crt-static), so that it needs no
//     Visual C++ Redistributable. Not signed (as Gasho.GPUI's): SmartScreen may warn when it is first run.
//   - darwin-arm64: native/darwin-arm64/app.zip, Gasho Senju.app (macos/scripts/bundle.sh) signed
//     (macos/scripts/sign.sh), zipped by ditto. With GASHO_SENJU_RELEASE=1 (a release), it is signed with Developer ID
//     and notarized, with the ticket stapled to it (macos/scripts/notarize.sh): without every secret of
//     MAC_RELEASE_SECRETS it fails, and nothing is released. A release signed otherwise would have another designated
//     requirement, and the permissions the person gave it (screen recording, accessibility) would be lost when it moved
//     to Developer ID. Without GASHO_SENJU_RELEASE (a trial, in a pull request), it is signed with a certificate made
//     for the run and thrown away, and not notarized: none of the secrets are read.
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ROOT, senjuVersion } from "./cargo.ts";

export { ROOT };
export const NATIVE = "native";
/** Beside the program: the sourceHash it was built from. */
export const SOURCE_FILE = "source";
/** The machines a release has an archive for, and Rust's target for each. */
export const RELEASE_TARGETS: Record<string, string> = {
  "darwin-arm64": "aarch64-apple-darwin",
  // The Wayland part links with libpipewire-0.3 (a C library), so glibc's target, not musl.
  "linux-x64": "x86_64-unknown-linux-gnu",
  "windows-x64": "x86_64-pc-windows-msvc",
};
/** What the program is built from: what goes into a release (release.ts's SOURCES has these too). */
export const SOURCES = [
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  "core/Cargo.toml",
  "core/src",
  "macos/Cargo.toml",
  "macos/src",
  "macos/scripts",
  "senju/Cargo.toml",
  "senju/build.rs",
  "senju/gasho-senju.manifest",
  "senju/src",
  "wayland/Cargo.toml",
  "wayland/src",
  "windows/Cargo.toml",
  "windows/src",
  "x11/Cargo.toml",
  "x11/src",
];
/** The app of macOS, as macos/scripts/bundle.sh names it. */
export const APP = "Gasho Senju.app";
/** The newest glibc the program of linux-x64 may need: Ubuntu 22.04's. */
export const GLIBC_MAX = "2.35";
/** The libraries the program of linux-x64 may need: glibc's, libgcc's and PipeWire's. */
export const LINUX_LIBRARIES = [
  "ld-linux-x86-64.so.2",
  "libc.so.6",
  "libdl.so.2",
  "libgcc_s.so.1",
  "libm.so.6",
  "libpipewire-0.3.so.0",
  "libpthread.so.0",
  "librt.so.1",
  "libutil.so.1",
];
/** The secrets a release of macOS needs: Developer ID's certificate and Apple's notary service (README.md「リリース」). */
export const MAC_RELEASE_SECRETS = [
  "APPLE_DEVELOPER_ID_P12",
  "APPLE_DEVELOPER_ID_PASSWORD",
  "APPLE_TEAM_ID",
  "APPLE_NOTARY_KEY",
  "APPLE_NOTARY_KEY_ID",
  "APPLE_NOTARY_ISSUER_ID",
];

/** What native/<platform>/ holds for pack.ts: the program, or the zipped app on macOS. */
export function nativeFile(platform: string): string {
  if (platform.startsWith("darwin-")) return "app.zip";
  return platform.startsWith("windows-") ? "gasho-senju.exe" : "gasho-senju";
}

/** A hash of the program's source, so that no program built from another source gets into a release. */
export function sourceHash(root = ROOT): string {
  const h = crypto.createHash("sha256");
  const walk = (rel: string) => {
    const full = path.join(root, rel);
    if (fs.statSync(full).isDirectory()) {
      for (const e of fs.readdirSync(full).sort()) walk(path.posix.join(rel, e));
    } else {
      // The same bytes on every runner: a checkout on Windows may have CRLF (release.yml turns autocrlf off).
      h.update(`${rel}\0`).update(fs.readFileSync(full)).update("\0");
    }
  };
  for (const s of SOURCES) walk(s);
  return h.digest("hex");
}

/** How macOS's app is signed: for a release with Developer ID and notarized, or for a trial with a certificate of its own. */
export type MacSigning = { release: true } | { release: false };

/**
 * How to sign the app of macOS: a release (GASHO_SENJU_RELEASE=1) needs every one of MAC_RELEASE_SECRETS and stops
 * without one, naming what is missing (never its value); a trial needs none.
 */
export function macSigning(env: NodeJS.ProcessEnv): MacSigning {
  if (env.GASHO_SENJU_RELEASE !== "1") return { release: false };
  const missing = MAC_RELEASE_SECRETS.filter((name) => !env[name]?.trim());
  if (missing.length > 0) {
    throw new Error(
      `a release of macOS is signed with Developer ID and notarized, and the Actions secrets ${missing.join(", ")} are not set: nothing is released (README.md「リリース」)`,
    );
  }
  return { release: true };
}

/** The versions of glibc the symbols in `objdump -T`'s output need (GLIBC_2.34 and the like), newest last. */
export function glibcVersions(objdump: string): string[] {
  const versions = new Set([...objdump.matchAll(/\bGLIBC_(\d+(?:\.\d+)+)\b/g)].map((m) => m[1]));
  return [...versions].sort(compareDotted);
}

/** The libraries in `readelf -d`'s output (its NEEDED entries). */
export function neededLibraries(readelf: string): string[] {
  return [...readelf.matchAll(/\(NEEDED\)\s+Shared library: \[([^\]]+)\]/g)].map((m) => m[1]);
}

/** Whether `readelf -d`'s output says every symbol is bound as the program starts (BIND_NOW, or the flag NOW). */
export function bindNow(readelf: string): boolean {
  return /\(FLAGS\)\s+.*\bBIND_NOW\b/.test(readelf) || /\(FLAGS_1\)\s+Flags:.*\bNOW\b/.test(readelf);
}

export function compareDotted(a: string, b: string): number {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** What is wrong with the program of linux-x64, by what objdump -T and readelf -d say of it: nothing when it is empty. */
export function linuxProblems(objdump: string, readelf: string): string[] {
  const problems: string[] = [];
  const newest = glibcVersions(objdump).at(-1);
  if (newest === undefined) problems.push("objdump -T shows no symbol of glibc");
  else if (compareDotted(newest, GLIBC_MAX) > 0) problems.push(`it needs glibc ${newest}, newer than ${GLIBC_MAX}`);
  const others = neededLibraries(readelf).filter((l) => !LINUX_LIBRARIES.includes(l));
  if (others.length > 0) problems.push(`it needs ${others.join(", ")}, not only ${LINUX_LIBRARIES.join(", ")}`);
  // A symbol missing in the machine's libpipewire then stops it as it starts, not later in the middle of a capture.
  if (!bindNow(readelf)) problems.push("it is not linked with BIND_NOW");
  return problems;
}

function run(cmd: string, args: string[], env: NodeJS.ProcessEnv = process.env): void {
  execFileSync(cmd, args, { stdio: "inherit", cwd: ROOT, env });
}

function read(cmd: string, args: string[]): string {
  return execFileSync(cmd, args, { encoding: "utf8", cwd: ROOT, stdio: ["ignore", "pipe", "inherit"], maxBuffer: 64 << 20 });
}

/** Builds the program for `target` and gives its path. */
function cargoBuild(target: string, env: NodeJS.ProcessEnv = process.env): string {
  run("rustup", ["target", "add", target]);
  run("cargo", ["build", "--release", "--locked", "-p", "gasho-senju", "--target", target], env);
  const targetDir = process.env.CARGO_TARGET_DIR ? path.resolve(ROOT, process.env.CARGO_TARGET_DIR) : path.join(ROOT, "target");
  return path.join(targetDir, target, "release", target.includes("windows") ? "gasho-senju.exe" : "gasho-senju");
}

/** Checks that the program says the version of the source: what `gasho-senju version` and the app's Info.plist show. */
function checkVersion(program: string, version: string): void {
  const said = read(program, ["version"]).trim();
  if (said !== `gasho-senju ${version}`) throw new Error(`${program} says "${said}", not "gasho-senju ${version}"`);
}

function buildLinux(dir: string, version: string): void {
  const program = cargoBuild(RELEASE_TARGETS["linux-x64"]);
  const problems = linuxProblems(read("objdump", ["-T", program]), read("readelf", ["-d", program]));
  console.log(`glibc: ${glibcVersions(read("objdump", ["-T", program])).at(-1)}; libraries: ${neededLibraries(read("readelf", ["-d", program])).join(", ")}`);
  if (problems.length > 0) throw new Error(`gasho-senju for linux-x64: ${problems.join("; ")}`);
  checkVersion(program, version);
  fs.copyFileSync(program, path.join(dir, nativeFile("linux-x64")));
}

function buildWindows(dir: string, version: string): void {
  // The C runtime in the program: a Windows without the Visual C++ Redistributable runs it too.
  const rustflags = [process.env.RUSTFLAGS, "-C target-feature=+crt-static"].filter(Boolean).join(" ");
  const program = cargoBuild(RELEASE_TARGETS["windows-x64"], { ...process.env, RUSTFLAGS: rustflags });
  checkVersion(program, version);
  fs.copyFileSync(program, path.join(dir, nativeFile("windows-x64")));
}

function buildMac(dir: string, version: string): void {
  const signing = macSigning(process.env);
  const program = cargoBuild(RELEASE_TARGETS["darwin-arm64"]);
  checkVersion(program, version);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "gasho-senju-app-"));
  try {
    const scripts = path.join(ROOT, "macos/scripts");
    run(path.join(scripts, "bundle.sh"), ["--version", version, program, tmp]);
    const app = path.join(tmp, APP);
    let env: NodeJS.ProcessEnv;
    if (signing.release) {
      env = process.env;
    } else {
      // A trial: a certificate of its own, and none of the release's secrets (sign.sh would take Developer ID's first).
      run(path.join(scripts, "sign.sh"), ["key", path.join(tmp, "key"), "--name", "Gasho Senju (trial)"]);
      env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("APPLE_")));
      env.GASHO_SENJU_SIGNING_P12 = fs.readFileSync(path.join(tmp, "key/signing.p12")).toString("base64");
      env.GASHO_SENJU_SIGNING_PASSWORD = fs.readFileSync(path.join(tmp, "key/password"), "utf8");
    }
    run(path.join(scripts, "sign.sh"), [app], env);
    if (signing.release) run(path.join(scripts, "notarize.sh"), [app], env);
    else console.log("::notice::a trial: Gasho Senju.app is signed with a certificate made for this run, and not notarized");
    // Only the files of the app, without their extended attributes (ditto would put them in a __MACOSX folder): the
    // signature and the stapled ticket are files in the app.
    const zip = path.join(dir, nativeFile("darwin-arm64"));
    run("ditto", ["-c", "-k", "--norsrc", "--noextattr", "--noqtn", "--noacl", "--keepParent", app, zip]);
    // The zip, opened as the person opens it: the signature still holds, and so does the ticket of a release.
    const opened = path.join(tmp, "opened");
    run("ditto", ["-x", "-k", zip, opened]);
    run("codesign", ["--verify", "--strict", "--deep", "--verbose=2", path.join(opened, APP)]);
    if (signing.release) {
      run("xcrun", ["stapler", "validate", path.join(opened, APP)]);
      run("spctl", ["--assess", "--type", "execute", "--verbose=4", path.join(opened, APP)]);
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

export function build(platform: string): void {
  const version = senjuVersion();
  const dir = path.join(ROOT, NATIVE, platform);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  if (platform === "linux-x64") buildLinux(dir, version);
  else if (platform === "windows-x64") buildWindows(dir, version);
  else if (platform === "darwin-arm64") buildMac(dir, version);
  else throw new Error(`not a machine of a release: ${platform}`);
  fs.writeFileSync(path.join(dir, SOURCE_FILE), `${sourceHash()}\n`);
  console.log(`built gasho-senju ${version} for ${platform}: ${path.posix.join(NATIVE, platform, nativeFile(platform))}`);
}

if (import.meta.main) {
  const platform = process.argv[2];
  if (platform === undefined || !RELEASE_TARGETS[platform]) {
    console.error(`usage: node scripts/native.ts ${Object.keys(RELEASE_TARGETS).join(" | ")}`);
    process.exit(2);
  }
  build(platform);
}
