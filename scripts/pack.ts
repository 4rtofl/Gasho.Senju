// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// Builds the files of a release of gasho-senju (GitHub Releases of 4rtofl/Gasho.Senju) in dist/release, from what
// native.ts built in native/<platform>/:
//
//   gasho-senju-darwin-arm64.zip     Gasho Senju.app, signed (and in a release notarized, with the ticket stapled),
//                                    zipped by ditto on macOS: put here as it is, so that nothing touches the app
//   gasho-senju-linux-x64.tar.gz     gasho-senju at the top of the archive (no folder above it)
//   gasho-senju-windows-x64.zip      gasho-senju.exe at the top of the archive
//   manifest.json                    the version, and the file, SHA-256 and size of each archive
//   install.sh                       scripts/install.sh with the version and the SHA-256 of the archives of macOS and
//                                    Linux written into it (installScript): it checks what it downloads with them
//
// The version is that of Cargo.toml's [workspace.package] (release.ts writes it there and in Cargo.lock). With
// GASHO_NATIVE_REQUIRED=1 (the release, and its trial in a pull request), the program missing for one of
// RELEASE_TARGETS fails the build.
//
// The .zip of Windows is written here, with zlib, rather than by a zip command: the release job and the tests have no
// need of one, and the same files give the same bytes.
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { senjuVersion } from "./cargo.ts";
import { NATIVE, nativeFile, RELEASE_TARGETS, ROOT, SOURCE_FILE, sourceHash } from "./native.ts";

export const PACKAGE = "gasho-senju";
export const MANIFEST = "manifest.json";
export const INSTALL_SH = "install.sh";
/** The machines install.sh installs on: the others (Windows) have no placeholder in it. */
export const INSTALL_PLATFORMS = ["darwin-arm64", "linux-x64"];

/** The template of install.sh: "@VERSION@" and "@SHA256_<PLATFORM>@" (DARWIN_ARM64, LINUX_X64) are filled in. */
export function installTemplate(root = ROOT): string {
  return path.join(root, "scripts", INSTALL_SH);
}

export interface Manifest {
  version: string;
  platforms: Record<string, { file: string; sha256: string; size: number }>;
}

export function outDir(root = ROOT): string {
  return path.join(root, "dist/release");
}

export const OUT = outDir();

export function archiveName(platform: string): string {
  return `${PACKAGE}-${platform}${platform.startsWith("linux-") ? ".tar.gz" : ".zip"}`;
}

/** The program in the archive of linux-x64 and windows-x64 (darwin-arm64's has the app: check-release.ts). */
export function programName(platform: string): string {
  return platform.startsWith("windows-") ? "gasho-senju.exe" : "gasho-senju";
}

export function sha256(file: string): string {
  return crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
}

/** The files of the release in dist/release, the manifest and install.sh last: what release.ts puts on the release. */
export function releaseFiles(manifest: Manifest): string[] {
  return [...Object.values(manifest.platforms).map((p) => p.file), MANIFEST, INSTALL_SH];
}

/** The placeholder of a platform's SHA-256 in install.sh: darwin-arm64 → @SHA256_DARWIN_ARM64@. */
export function shaPlaceholder(platform: string): string {
  return `@SHA256_${platform.toUpperCase().replace(/-/g, "_")}@`;
}

/** install.sh for the release `manifest` says: the version and each archive's SHA-256, empty for one not built. */
export function installScript(template: string, manifest: Manifest): string {
  let text = template.replaceAll("@VERSION@", manifest.version);
  for (const platform of INSTALL_PLATFORMS) text = text.replaceAll(shaPlaceholder(platform), manifest.platforms[platform]?.sha256 ?? "");
  const left = /@(VERSION|SHA256_[A-Z0-9_]+)@/.exec(text);
  if (left) throw new Error(`${INSTALL_SH}: ${left[0]} is left unfilled (a platform not in INSTALL_PLATFORMS?)`);
  return text;
}

/** What install.sh says it installs: its version and the SHA-256 of each platform (empty when it has none). */
export function readInstallScript(text: string): { version: string; sha256: Record<string, string> } {
  const value = (name: string) => new RegExp(`^${name}="([^"]*)"$`, "m").exec(text)?.[1];
  const sha256: Record<string, string> = {};
  for (const platform of INSTALL_PLATFORMS) sha256[platform] = value(shaPlaceholder(platform).slice(1, -1)) ?? "";
  return { version: value("VERSION") ?? "", sha256 };
}

export function readManifest(dir = OUT): Manifest {
  return JSON.parse(fs.readFileSync(path.join(dir, MANIFEST), "utf8")) as Manifest;
}

// 1980-01-01 00:00, the earliest time a zip can say: no time of the build gets into the archive.
const DOS_TIME = 0;
const DOS_DATE = (0 << 9) | (1 << 5) | 1;

/** A zip of `entries`, deflated, each a regular file with the Unix mode `mode`: the same entries give the same bytes. */
export function zip(entries: { name: string; data: Buffer; mode: number }[]): Buffer {
  const locals: Buffer[] = [];
  const centrals: Buffer[] = [];
  let offset = 0;
  for (const { name, data, mode } of entries) {
    const nameBytes = Buffer.from(name, "utf8");
    const deflated = zlib.deflateRawSync(data, { level: 9 });
    const crc = zlib.crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed: 2.0 (deflate)
    local.writeUInt16LE(0x0800, 6); // the name is UTF-8
    local.writeUInt16LE(8, 8); // deflate
    local.writeUInt16LE(DOS_TIME, 10);
    local.writeUInt16LE(DOS_DATE, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(deflated.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    local.writeUInt16LE(0, 28);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE((3 << 8) | 20, 4); // made by Unix, 2.0: the external attributes carry the mode
    local.copy(central, 6, 4, 30); // version needed … name length, the same as the local header
    central.writeUInt16LE(0, 30); // extra
    central.writeUInt16LE(0, 32); // comment
    central.writeUInt16LE(0, 34); // disk
    central.writeUInt16LE(0, 36); // internal attributes
    central.writeUInt32LE(((0o100000 | mode) << 16) >>> 0, 38);
    central.writeUInt32LE(offset, 42);
    locals.push(local, nameBytes, deflated);
    centrals.push(central, nameBytes);
    offset += local.length + nameBytes.length + deflated.length;
  }
  const directory = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, directory, end]);
}

export interface ZipEntry {
  name: string;
  data: Buffer;
  /** The Unix mode when the zip was made on Unix (made by 3: macOS's ditto, and zip above), else undefined. */
  mode?: number;
}

/** The entries of a zip (stored or deflated), each checked against its size and CRC-32. Anything else throws. */
export function readZip(buf: Buffer): ZipEntry[] {
  let end = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      end = i;
      break;
    }
  }
  if (end < 0) throw new Error("not a zip: no end of central directory");
  const count = buf.readUInt16LE(end + 10);
  let at = buf.readUInt32LE(end + 16);
  const entries: ZipEntry[] = [];
  for (let i = 0; i < count; i++) {
    if (buf.readUInt32LE(at) !== 0x02014b50) throw new Error("not a zip: a broken central directory");
    const madeBy = buf.readUInt16LE(at + 4) >> 8;
    const method = buf.readUInt16LE(at + 10);
    const crc = buf.readUInt32LE(at + 16);
    const compressed = buf.readUInt32LE(at + 20);
    const size = buf.readUInt32LE(at + 24);
    const nameLength = buf.readUInt16LE(at + 28);
    const external = buf.readUInt32LE(at + 38);
    const next = at + 46 + nameLength + buf.readUInt16LE(at + 30) + buf.readUInt16LE(at + 32);
    const name = buf.toString("utf8", at + 46, at + 46 + nameLength);
    const local = buf.readUInt32LE(at + 42);
    if (buf.readUInt32LE(local) !== 0x04034b50) throw new Error(`${name}: no local header`);
    const start = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
    const raw = buf.subarray(start, start + compressed);
    let data: Buffer;
    if (method === 8) data = compressed === 0 ? Buffer.alloc(0) : zlib.inflateRawSync(raw);
    else if (method === 0) data = Buffer.from(raw);
    else throw new Error(`${name}: compression method ${method}`);
    if (data.length !== size) throw new Error(`${name}: ${data.length} bytes, the zip says ${size}`);
    if (zlib.crc32(data) !== crc) throw new Error(`${name}: the CRC-32 does not match`);
    entries.push({ name, data, ...(madeBy === 3 ? { mode: external >>> 16 } : {}) });
    at = next;
  }
  return entries;
}

/** The same bytes from the same files where GNU tar is there (the release and CI): no owner, no time, in their order. */
function tar(out: string, dir: string, names: string[]): void {
  const gnu = /GNU tar/.test(execFileSync("tar", ["--version"], { encoding: "utf8" }));
  const args = gnu ? ["--sort=name", "--owner=0", "--group=0", "--numeric-owner", "--mtime=@0", "--use-compress-program=gzip -n"] : ["-z"];
  execFileSync("tar", [...args, "-cf", out, "-C", dir, ...names], { stdio: "inherit" });
}

export function pack(root = ROOT): Manifest {
  const version = senjuVersion(root);
  const out = outDir(root);
  const native = path.join(root, NATIVE);
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(out, { recursive: true });

  const platforms = Object.keys(RELEASE_TARGETS).filter((p) => fs.existsSync(path.join(native, p, nativeFile(p))));
  if (platforms.length === 0) throw new Error("no gasho-senju built in native/: build it first (scripts/native.ts)");
  const missing = Object.keys(RELEASE_TARGETS).filter((p) => !platforms.includes(p));
  if (process.env.GASHO_NATIVE_REQUIRED === "1" && missing.length > 0) throw new Error(`no gasho-senju built for ${missing.join(", ")} in native/`);

  // Only the programs built from this source.
  const source = sourceHash(root);
  const manifest: Manifest = { version, platforms: {} };
  const stage = path.join(out, ".stage");
  for (const platform of platforms) {
    const built = path.join(native, platform, nativeFile(platform));
    const stamp = path.join(native, platform, SOURCE_FILE);
    const from = fs.existsSync(stamp) ? fs.readFileSync(stamp, "utf8").trim() : undefined;
    if (from !== source) throw new Error(`native/${platform} was built from another source: build it again (scripts/native.ts)`);

    const file = archiveName(platform);
    const name = programName(platform);
    if (platform.startsWith("darwin-")) {
      fs.copyFileSync(built, path.join(out, file));
    } else if (file.endsWith(".zip")) {
      fs.writeFileSync(path.join(out, file), zip([{ name, data: fs.readFileSync(built), mode: 0o755 }]));
    } else {
      const dir = path.join(stage, platform);
      fs.mkdirSync(dir, { recursive: true });
      fs.copyFileSync(built, path.join(dir, name));
      // An artifact of GitHub Actions does not keep the mode.
      fs.chmodSync(path.join(dir, name), 0o755);
      tar(path.join(out, file), dir, [name]);
    }
    manifest.platforms[platform] = { file, sha256: sha256(path.join(out, file)), size: fs.statSync(path.join(out, file)).size };
  }
  fs.rmSync(stage, { recursive: true, force: true });
  fs.writeFileSync(path.join(out, MANIFEST), `${JSON.stringify(manifest, null, 2)}\n`);
  fs.writeFileSync(path.join(out, INSTALL_SH), installScript(fs.readFileSync(installTemplate(root), "utf8"), manifest), { mode: 0o755 });
  for (const [platform, p] of Object.entries(manifest.platforms)) console.log(`${platform}: ${p.file} ${p.size} bytes, sha256 ${p.sha256}`);
  console.log(`built gasho-senju ${version} in ${path.relative(process.cwd(), out) || "."} (machines: ${platforms.join(", ")})`);
  return manifest;
}

if (import.meta.main) pack();
