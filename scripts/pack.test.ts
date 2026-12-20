// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// How release.ts apply writes the version (cargo.ts), what native.ts asks of a build, and what pack.ts builds and
// check-release.ts accepts, in a copy of this repository's sources with stand-ins for the programs:
// node --test scripts/*.test.ts
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { readCargoVersion, ROOT, senjuVersion, writeCargoVersion, writeLockVersion, writeVersion } from "./cargo.ts";
import { appProblems, check, plistString } from "./check-release.ts";
import { APP, bindNow, glibcVersions, linuxProblems, MAC_RELEASE_SECRETS, macSigning, nativeFile, neededLibraries, RELEASE_TARGETS, SOURCE_FILE, SOURCES, sourceHash } from "./native.ts";
import { archiveName, INSTALL_SH, installScript, installTemplate, MANIFEST, outDir, pack, readInstallScript, readManifest, readZip, releaseFiles, sha256, zip } from "./pack.ts";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "senju-pack-"));
after(() => fs.rmSync(dir, { recursive: true, force: true }));

let roots = 0;

/** An Info.plist as macos/scripts/bundle.sh writes it. */
function infoPlist(version: string, identifier = "org.4rtofl.gasho-senju"): string {
  return `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>${identifier}</string>
  <key>CFBundleShortVersionString</key>
  <string>${version}</string>
  <key>CFBundleVersion</key>
  <string>${version}</string>
</dict>
</plist>
`;
}

/** The entries of Gasho Senju.app's zip, signed and (with `stapled`) notarized. */
function appEntries(version: string, stapled = true): { name: string; data: Buffer; mode: number }[] {
  const e = (rel: string, data: string, mode = 0o644) => ({ name: `${APP}/${rel}`, data: Buffer.from(data), mode });
  return [
    e("Contents/Info.plist", infoPlist(version)),
    e("Contents/MacOS/gasho-senju", "the program for darwin-arm64\n".repeat(100), 0o755),
    e("Contents/_CodeSignature/CodeResources", "<plist/>\n"),
    ...(stapled ? [e("Contents/CodeResources", "ticket\n")] : []),
  ];
}

/** A copy of the sources at the version 1.8.0, with a stand-in built for `platforms`. */
function source(platforms = Object.keys(RELEASE_TARGETS), stapled = true): string {
  const root = path.join(dir, `root-${roots++}`);
  for (const s of SOURCES) fs.cpSync(path.join(ROOT, s), path.join(root, s), { recursive: true });
  fs.cpSync(installTemplate(), installTemplate(root));
  writeVersion("1.8.0", root);
  for (const platform of platforms) {
    const native = path.join(root, "native", platform);
    fs.mkdirSync(native, { recursive: true });
    const data = platform.startsWith("darwin-") ? zip(appEntries("1.8.0", stapled)) : Buffer.from(`the program for ${platform}\n`.repeat(100));
    fs.writeFileSync(path.join(native, nativeFile(platform)), data);
    fs.writeFileSync(path.join(native, SOURCE_FILE), `${sourceHash(root)}\n`);
  }
  return root;
}

test("apply writes the version of the workspace's crates only, in Cargo.toml and Cargo.lock", () => {
  const root = path.join(dir, "apply");
  fs.mkdirSync(root);
  for (const f of ["Cargo.toml", "Cargo.lock"]) fs.copyFileSync(path.join(ROOT, f), path.join(root, f));
  writeVersion("1.8.3", root);
  assert.equal(senjuVersion(root), "1.8.3");

  const toml = { before: fs.readFileSync(path.join(ROOT, "Cargo.toml"), "utf8").split("\n"), now: fs.readFileSync(path.join(root, "Cargo.toml"), "utf8").split("\n") };
  const tomlChanged = toml.before.flatMap((line, i) => (line === toml.now[i] ? [] : [i]));
  assert.equal(tomlChanged.length, 1);
  assert.equal(toml.now[tomlChanged[0]], 'version = "1.8.3"');

  const lock = { before: fs.readFileSync(path.join(ROOT, "Cargo.lock"), "utf8").split("\n"), now: fs.readFileSync(path.join(root, "Cargo.lock"), "utf8").split("\n") };
  assert.equal(lock.now.length, lock.before.length);
  const changed = lock.before.flatMap((line, i) => (line === lock.now[i] ? [] : [i]));
  const crates = changed.map((i) => lock.now[i - 1]).sort();
  // Every crate of the workspace (Cargo.toml's members), and nothing else.
  const members = /^members = \[([^\]]*)\]/m.exec(toml.before.join("\n"))?.[1].split(",").map((m) => m.trim().replace(/"/g, ""));
  assert.ok(members && members.length > 1);
  assert.equal(crates.length, members.length, crates.join(", "));
  for (const i of changed) assert.equal(lock.now[i], 'version = "1.8.3"');
  assert.ok(crates.every((c) => /^name = "gasho-senju(-[a-z0-9]+)?"$/.test(c)), crates.join(", "));
  assert.ok(crates.includes('name = "gasho-senju"'));
});

test("the version is read and written in a Cargo.toml and Cargo.lock with CRLF, which stay CRLF", () => {
  const crlf = (f: string) => fs.readFileSync(path.join(ROOT, f), "utf8").replace(/\r?\n/g, "\r\n");
  const toml = crlf("Cargo.toml");
  const lock = crlf("Cargo.lock");
  assert.equal(readCargoVersion(toml), senjuVersion());
  const tomlNow = writeCargoVersion(toml, "1.8.3");
  assert.equal(readCargoVersion(tomlNow), "1.8.3");
  const lockNow = writeLockVersion(lock, "1.8.3");
  assert.match(lockNow, /name = "gasho-senju"\r\nversion = "1\.8\.3"\r\n/);
  assert.ok(!/[^\r]\n/.test(tomlNow) && !/[^\r]\n/.test(lockNow), "a line end lost its CR");
});

test("a Cargo.toml without [workspace.package], or a Cargo.lock without gasho-senju, is refused", () => {
  assert.throws(() => readCargoVersion('[package]\nname = "x"\nversion = "1.0.0"\n'), /workspace\.package/);
  assert.throws(() => writeCargoVersion("[workspace.package]\nedition = \"2024\"\n", "1.0.0"), /no version/);
  assert.throws(() => writeLockVersion('[[package]]\nname = "serde"\nversion = "1.0.0"\n', "1.0.0"), /no package gasho-senju/);
});

test("pack builds the archives and manifest.json; check-release accepts them", () => {
  const root = source();
  const manifest = pack(root);
  const out = outDir(root);
  assert.equal(manifest.version, "1.8.0");
  assert.deepEqual(Object.keys(manifest.platforms).sort(), Object.keys(RELEASE_TARGETS).sort());
  assert.deepEqual(readManifest(out), manifest);
  assert.equal(archiveName("darwin-arm64"), "gasho-senju-darwin-arm64.zip");
  assert.equal(archiveName("linux-x64"), "gasho-senju-linux-x64.tar.gz");
  assert.equal(archiveName("windows-x64"), "gasho-senju-windows-x64.zip");
  for (const [platform, p] of Object.entries(manifest.platforms)) {
    assert.equal(p.file, archiveName(platform));
    assert.equal(p.sha256, sha256(path.join(out, p.file)));
    assert.equal(p.size, fs.statSync(path.join(out, p.file)).size);
  }
  // macOS's zip is put there as native.ts made it on macOS.
  assert.deepEqual(fs.readFileSync(path.join(out, archiveName("darwin-arm64"))), fs.readFileSync(path.join(root, "native/darwin-arm64/app.zip")));
  const exe = readZip(fs.readFileSync(path.join(out, archiveName("windows-x64"))));
  assert.deepEqual(exe.map((e) => [e.name, e.mode]), [["gasho-senju.exe", 0o100755]]);
  // install.sh, with the version and the SHA-256 of the archives of macOS and Linux, is published last.
  const script = fs.readFileSync(path.join(out, INSTALL_SH), "utf8");
  assert.equal(script, installScript(fs.readFileSync(installTemplate(root), "utf8"), manifest));
  assert.deepEqual(readInstallScript(script), {
    version: "1.8.0",
    sha256: { "darwin-arm64": manifest.platforms["darwin-arm64"].sha256, "linux-x64": manifest.platforms["linux-x64"].sha256 },
  });
  assert.deepEqual(releaseFiles(manifest).slice(-2), [MANIFEST, INSTALL_SH]);
  assert.deepEqual(check(out, root, true), []);

  // The same files give the same bytes.
  const again = pack(root);
  assert.deepEqual(again, manifest);
});

test("check-release finds what is wrong", () => {
  const root = source();
  pack(root);
  const out = outDir(root);
  const manifestPath = path.join(out, MANIFEST);
  const manifest = readManifest(out);
  fs.appendFileSync(path.join(out, archiveName("linux-x64")), "x");
  fs.appendFileSync(path.join(out, INSTALL_SH), "echo changed\n");
  delete manifest.platforms["windows-x64"];
  fs.writeFileSync(manifestPath, JSON.stringify({ ...manifest, version: "1.8.1" }));
  const problems = check(out, root, true);
  assert.ok(problems.some((p) => /says 1\.8\.1, not 1\.8\.0/.test(p)), problems.join("\n"));
  assert.ok(problems.some((p) => /no archive for windows-x64/.test(p)), problems.join("\n"));
  assert.ok(problems.some((p) => /linux-x64: .* bytes, manifest\.json says/.test(p)), problems.join("\n"));
  assert.ok(problems.some((p) => /install\.sh is not scripts\/install\.sh with the version and the SHA-256 written into it/.test(p)), problems.join("\n"));

  fs.rmSync(path.join(out, INSTALL_SH));
  assert.ok(check(out, root, true).some((p) => /install\.sh is not there/.test(p)));
});

test("pack refuses a program built from another source, and a release without every machine", () => {
  const root = source();
  fs.appendFileSync(path.join(root, "senju/src/main.rs"), "// changed\n");
  assert.throws(() => pack(root), /built from another source/);

  const some = source(["linux-x64"]);
  const before = process.env.GASHO_NATIVE_REQUIRED;
  process.env.GASHO_NATIVE_REQUIRED = "1";
  try {
    assert.throws(() => pack(some), /no gasho-senju built for darwin-arm64, windows-x64/);
  } finally {
    if (before === undefined) delete process.env.GASHO_NATIVE_REQUIRED;
    else process.env.GASHO_NATIVE_REQUIRED = before;
  }
  assert.deepEqual(Object.keys(pack(some).platforms), ["linux-x64"]);
});

test("the app of a release has the ticket of its notarization; a trial's may not", () => {
  const unstapled = appEntries("1.8.0", false);
  assert.deepEqual(appProblems(unstapled, "1.8.0", false), []);
  assert.deepEqual(appProblems(unstapled, "1.8.0", true), [`${APP} has no stapled ticket of the notarization (Contents/CodeResources)`]);
  const root = source(Object.keys(RELEASE_TARGETS), false);
  pack(root);
  assert.deepEqual(check(outDir(root), root, false), []);
  assert.ok(check(outDir(root), root, true).some((p) => /stapled ticket/.test(p)));
});

test("check-release refuses an app with other files beside it, another identifier or version, or no signature", () => {
  const good = appEntries("1.8.0");
  const extra = [...good, { name: "__MACOSX/._Gasho Senju.app", data: Buffer.from("x"), mode: 0o644 }];
  assert.match(appProblems(extra, "1.8.0", true).join("\n"), /__MACOSX/);
  assert.match(appProblems(good, "1.8.1", true).join("\n"), /version is 1\.8\.0, not 1\.8\.1/);
  const other = good.map((e) => (e.name.endsWith("Info.plist") ? { ...e, data: Buffer.from(infoPlist("1.8.0", "org.example.other")) } : e));
  assert.match(appProblems(other, "1.8.0", true).join("\n"), /identifier is org\.example\.other/);
  const unsigned = good.filter((e) => !e.name.includes("_CodeSignature"));
  assert.match(appProblems(unsigned, "1.8.0", true).join("\n"), /not signed/);
  const notExecutable = good.map((e) => (e.name.endsWith("MacOS/gasho-senju") ? { ...e, mode: 0o100644 } : e));
  assert.match(appProblems(notExecutable, "1.8.0", true).join("\n"), /not executable/);
  assert.equal(plistString(infoPlist("2.0.0"), "CFBundleVersion"), "2.0.0");
});

test("a release of macOS needs every secret of Developer ID and the notary service; a trial needs none", () => {
  assert.deepEqual(macSigning({}), { release: false });
  assert.deepEqual(macSigning({ APPLE_DEVELOPER_ID_P12: "x" }), { release: false });
  const all = Object.fromEntries(MAC_RELEASE_SECRETS.map((n) => [n, "set"]));
  assert.deepEqual(macSigning({ ...all, GASHO_SENJU_RELEASE: "1" }), { release: true });
  for (const name of MAC_RELEASE_SECRETS) {
    const env = { ...all, [name]: " ", GASHO_SENJU_RELEASE: "1" };
    assert.throws(() => macSigning(env), new RegExp(`secrets ${name} are not set: nothing is released`), name);
  }
  // It names what is missing, never what is set.
  assert.throws(
    () => macSigning({ GASHO_SENJU_RELEASE: "1", APPLE_TEAM_ID: "SECRETVALUE" }),
    (e: Error) => !e.message.includes("SECRETVALUE") && /APPLE_DEVELOPER_ID_P12, APPLE_DEVELOPER_ID_PASSWORD, APPLE_NOTARY_KEY/.test(e.message),
  );
});

test("the program of linux-x64 needs no glibc newer than Ubuntu 22.04's, and no library but glibc's, libgcc's and PipeWire's", () => {
  const objdump = `
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.2.5) memcpy
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.34) __libc_start_main
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.14) memcpy
0000000000000000      DF *UND*  0000000000000000  PIPEWIRE_0.3 pw_init
`;
  const readelf = `
 0x0000000000000001 (NEEDED)             Shared library: [libpipewire-0.3.so.0]
 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [ld-linux-x86-64.so.2]
 0x000000000000001e (FLAGS)              BIND_NOW
 0x000000006ffffffb (FLAGS_1)            Flags: NOW PIE
`;
  assert.deepEqual(glibcVersions(objdump), ["2.2.5", "2.14", "2.34"]);
  assert.deepEqual(neededLibraries(readelf), ["libpipewire-0.3.so.0", "libgcc_s.so.1", "libc.so.6", "ld-linux-x86-64.so.2"]);
  assert.deepEqual(linuxProblems(objdump, readelf), []);
  assert.deepEqual(linuxProblems(`${objdump}0 DF *UND* 0 (GLIBC_2.39) pidfd_spawn\n`, readelf), ["it needs glibc 2.39, newer than 2.35"]);
  assert.match(linuxProblems(objdump, `${readelf} 0x1 (NEEDED) Shared library: [libssl.so.3]\n`).join(""), /needs libssl\.so\.3/);
  assert.deepEqual(linuxProblems("", readelf), ["objdump -T shows no symbol of glibc"]);
  assert.ok(bindNow(readelf));
  assert.ok(bindNow(" 0x000000006ffffffb (FLAGS_1)            Flags: NOW PIE\n"));
  assert.ok(!bindNow(" 0x000000006ffffffb (FLAGS_1)            Flags: PIE\n"));
  assert.deepEqual(linuxProblems(objdump, readelf.replace(/.*FLAGS.*\n/g, "")), ["it is not linked with BIND_NOW"]);
});
