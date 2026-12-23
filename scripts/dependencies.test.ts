// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// EGPUI and GPUI draw Windows' window to register (windows/src/register.rs), and are in no other machine's program
// (4rtofl/Gasho.Epic#1453): what cargo resolves for each target of a release, from Cargo.lock:
// node --test scripts/*.test.ts
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { RELEASE_TARGETS, ROOT } from "./native.ts";

/** The packages the program is built from on `target`, its build scripts' too, without the tests'. */
function packages(target: string): Set<string> {
  const args = ["tree", "--locked", "--package", "gasho-senju", "--target", target, "--edges", "normal,build", "--prefix", "none", "--format", "{p}"];
  const tree = execFileSync("cargo", args, { cwd: ROOT, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  return new Set(tree.split("\n").map((line) => line.split(" ")[0]).filter(Boolean));
}

const drawing = (names: Set<string>) => [...names].filter((name) => name === "egpui" || /^gpui(_|-|$)/.test(name)).sort();

for (const [platform, target] of Object.entries(RELEASE_TARGETS)) {
  const windows = platform.startsWith("windows-");
  test(`egpui and gpui are ${windows ? "in" : "not in"} the program of ${platform}`, () => {
    const names = packages(target);
    assert.ok(names.has("gasho-senju-core"), "the program's own packages are listed");
    if (windows) {
      assert.ok(names.has("egpui") && names.has("gpui"), drawing(names).join(", "));
    } else {
      assert.deepEqual(drawing(names), []);
    }
  });
}
