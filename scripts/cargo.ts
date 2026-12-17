// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// The version of gasho-senju in the source: the version of the [workspace.package] table of Cargo.toml, which every
// crate of the workspace takes (version.workspace = true), and their versions in Cargo.lock. release.ts writes the
// version of a release there only to build it (main keeps an old one: the tag wins), so that `gasho-senju version` and
// the Info.plist of Gasho Senju.app say it.
import fs from "node:fs";
import path from "node:path";

export const ROOT = path.resolve(import.meta.dirname, "..");
export const CARGO_TOML = "Cargo.toml";
export const CARGO_LOCK = "Cargo.lock";
/** The crates of the workspace: gasho-senju and gasho-senju-<part>. */
const CRATE = "gasho-senju(?:-[a-z0-9]+)?";

/** Where the [workspace.package] table of Cargo.toml starts and ends. */
function packageTable(text: string): [number, number] {
  const head = /^\[workspace\.package\][ \t]*(?=\r?$)/m.exec(text);
  if (!head) throw new Error(`${CARGO_TOML} has no [workspace.package]`);
  const start = head.index + head[0].length;
  const next = /^\[/m.exec(text.slice(start));
  return [start, next ? start + next.index : text.length];
}

// LF or CRLF (a checkout on Windows): the line ends are matched, and kept as they are.
const TOML_VERSION_RE = /^version = "([^"]*)"(?=\r?$)/m;
/** A crate of the workspace in Cargo.lock: it has no source line, which a crate of crates.io or git has. */
const LOCK_VERSION_RE = new RegExp(`^(\\[\\[package\\]\\]\\r?\\nname = "${CRATE}"\\r?\\nversion = ")([^"]*)(?="\\r?$)`, "gm");

/** The version in the [workspace.package] table of the text of Cargo.toml. */
export function readCargoVersion(text: string): string {
  const [start, end] = packageTable(text);
  const version = TOML_VERSION_RE.exec(text.slice(start, end))?.[1];
  if (!version) throw new Error(`${CARGO_TOML} has no version in [workspace.package]`);
  return version;
}

/** Cargo.toml with `version` in its [workspace.package] table, and nothing else changed. */
export function writeCargoVersion(text: string, version: string): string {
  const [start, end] = packageTable(text);
  const table = text.slice(start, end);
  if (!TOML_VERSION_RE.test(table)) throw new Error(`${CARGO_TOML} has no version in [workspace.package]`);
  return text.slice(0, start) + table.replace(TOML_VERSION_RE, `version = "${version}"`) + text.slice(end);
}

/** Cargo.lock with `version` for every crate of the workspace (gasho-senju*), and no other crate changed. */
export function writeLockVersion(text: string, version: string): string {
  if (!/^\[\[package\]\]\r?\nname = "gasho-senju"\r?\nversion = "/m.test(text)) throw new Error(`${CARGO_LOCK} has no package gasho-senju`);
  return text.replace(LOCK_VERSION_RE, (_, head: string) => head + version);
}

export function senjuVersion(root = ROOT): string {
  return readCargoVersion(fs.readFileSync(path.join(root, CARGO_TOML), "utf8"));
}

/** Writes `version` into Cargo.toml and Cargo.lock, so that `cargo build --locked` builds it. */
export function writeVersion(version: string, root = ROOT): void {
  const toml = path.join(root, CARGO_TOML);
  const lock = path.join(root, CARGO_LOCK);
  const tomlText = writeCargoVersion(fs.readFileSync(toml, "utf8"), version);
  const lockText = writeLockVersion(fs.readFileSync(lock, "utf8"), version);
  fs.writeFileSync(toml, tomlText);
  fs.writeFileSync(lock, lockText);
}
