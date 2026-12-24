// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test, type TestContext } from "node:test";
import { type CacheLike, type Env, handle, route } from "../src/install.ts";

const RELEASES = "https://github.com/4rtofl/Gasho.Senju/releases";
const env: Env = { RELEASES };
const BASE = "https://gasho.4rtofl.org";
const ARCHIVES = ["gasho-senju-darwin-arm64.zip", "gasho-senju-linux-x64.tar.gz", "gasho-senju-windows-x64.zip"];
const TEXT = "text/plain; charset=utf-8";

/** Answers GitHub's URLs from the files given (404 for the rest), and records the URLs fetched. */
function github(files: Record<string, string | number> = {}) {
	const urls: string[] = [];
	const fetcher = (async (url: string) => {
		urls.push(url);
		const f = files[url];
		if (typeof f === "number") return new Response("error", { status: f });
		return f === undefined ? new Response("Not Found", { status: 404 }) : new Response(f, { status: 200, headers: { "Content-Type": "application/octet-stream" } });
	}) as typeof fetch;
	return { urls, fetcher };
}

/** A cache kept in a map, with the writes waited for by waitUntil. */
function memoryCache() {
	const entries = new Map<string, Response>();
	const pending: Promise<unknown>[] = [];
	const cache: CacheLike = {
		async match(key) {
			return entries.get(key.url)?.clone();
		},
		async put(key, res) {
			entries.set(key.url, res);
		},
	};
	return { entries, cache, waitUntil: (p: Promise<unknown>) => pending.push(p), settled: () => Promise.all(pending) };
}

function get(path: string, method = "GET"): Request {
	return new Request(`${BASE}${path}`, { method });
}

/** A GitHub that cannot be reached. */
const unreachable = (async () => {
	throw new Error("network down");
}) as typeof fetch;

/** Answers GitHub's URLs from the files given; the rest stop before the answer, or in the middle of the file, until the signal. */
function stalledGitHub(part: "answer" | "file", files: Record<string, string> = {}) {
	return (async (url: string, init: RequestInit) => {
		if (files[url] !== undefined) return new Response(files[url]);
		const givenUp = new Promise<never>((_, reject) => init.signal!.addEventListener("abort", () => reject(init.signal!.reason)));
		if (part === "answer") return givenUp;
		return new Response(new ReadableStream({ start: (c) => c.enqueue(new TextEncoder().encode("{")), pull: () => givenUp }));
	}) as typeof fetch;
}

/** Lets the time GitHub is waited for run out at once, and records how long it was to be. */
function noWaiting(t: TestContext): number[] {
	const waits: number[] = [];
	t.mock.method(AbortSignal, "timeout", (ms: number) => {
		waits.push(ms);
		const c = new AbortController();
		setTimeout(() => c.abort(new DOMException("The operation was aborted due to timeout", "TimeoutError")));
		return c.signal;
	});
	return waits;
}

/** Asks for the path with an empty cache, and gives what was logged and cached with the answer. */
async function ask(path: string, fetcher: typeof fetch) {
	const c = memoryCache();
	const logs: string[] = [];
	const deps = { fetcher, cache: c.cache, waitUntil: c.waitUntil };
	const res = await handle(get(path), env, deps, (s) => logs.push(s));
	await c.settled();
	return { res, logs, cached: c.entries.size, deps };
}

/** Checks that the answer is a 302 to the file on GitHub, which nothing keeps, and that why was logged. */
function assertSentToGitHub({ res, logs, cached }: Awaited<ReturnType<typeof ask>>, url: string, what: string) {
	assert.equal(res.status, 302, what);
	assert.equal(res.headers.get("Location"), url, what);
	assert.equal(res.headers.get("Cache-Control"), "no-store", what);
	assert.equal(cached, 0, what);
	assert.equal(logs.length, 1, what);
}

test("routes the paths of the table in the issue", () => {
	assert.deepEqual(route("/senju/install.sh", RELEASES), { kind: "fetch", url: `${RELEASES}/latest/download/install.sh`, type: TEXT });
	assert.deepEqual(route("/senju/latest.json", RELEASES), { kind: "fetch", url: `${RELEASES}/latest/download/manifest.json`, type: "application/json" });
	assert.deepEqual(route("/senju/1.104.0/install.sh", RELEASES), { kind: "fetch", url: `${RELEASES}/download/senju-v1.104.0/install.sh`, type: TEXT });
	assert.deepEqual(route("/senju/1.104.0/manifest.json", RELEASES), { kind: "fetch", url: `${RELEASES}/download/senju-v1.104.0/manifest.json`, type: "application/json" });
	for (const file of ARCHIVES) {
		assert.deepEqual(route(`/senju/1.104.0/${file}`, RELEASES), { kind: "redirect", url: `${RELEASES}/download/senju-v1.104.0/${file}` });
	}
	assert.deepEqual(route("/senju/123456789.0.10/gasho-senju-linux-x64.tar.gz", RELEASES), {
		kind: "redirect",
		url: `${RELEASES}/download/senju-v123456789.0.10/gasho-senju-linux-x64.tar.gz`,
	});
});

test("anything else is not routed", () => {
	for (const path of [
		"/",
		"/senju",
		"/senju/",
		"/senju/latest",
		"/senju/manifest.json",
		"/senju/install.sh/",
		"/senju/latest.json/",
		"/senju/latest/install.sh",
		"/senju/1.0.0",
		"/senju/1.0.0/",
		"/senju/1.0.0/README.md",
		"/senju/1.0.0/latest.json",
		"/senju/1.0.0/gasho-senju-linux-arm64.tar.gz",
		"/senju/1.0.0/gasho-senju-darwin-arm64.tar.gz",
		"/senju/1.0.0/gasho-senju-linux-x64.zip",
		"/senju/1.0.0/gasho-senju-windows-x64.tar.gz",
		"/senju/1.0.0/gasho-senju-linux-x64.tar",
		"/senju/1.0.0/install.sh/x",
		"/senju/1.0/install.sh",
		"/senju/1.0.0.0/install.sh",
		"/senju/v1.0.0/install.sh",
		"/senju/1.0.0-rc.1/install.sh",
		"/senju/1234567890.0.0/install.sh",
		"/senju/1.0.x/install.sh",
		"/senju/..%2F/install.sh",
		"/senju/1.0.0%2Finstall.sh",
		"/senju/1.0.0/gasho-gpui-linux-x64.tar.gz",
		"/senju/1.0.0/gasho-hub-linux-x64.tar.gz",
		"/senju/stable/install.sh",
		"/senju/stable/latest.json",
		"/gpui/latest.json",
		"/hub/install.sh",
	]) {
		assert.equal(route(path, RELEASES), null, path);
	}
});

test("install.sh and the JSON are fetched from GitHub and answered with their type", async () => {
	const gh = github({
		[`${RELEASES}/download/senju-v1.0.0/install.sh`]: "#!/bin/sh\necho 1.0.0\n",
		[`${RELEASES}/download/senju-v1.0.0/manifest.json`]: '{"version":"1.0.0"}',
		[`${RELEASES}/latest/download/install.sh`]: "#!/bin/sh\necho latest\n",
		[`${RELEASES}/latest/download/manifest.json`]: '{"version":"1.1.0"}',
	});
	const cases: [string, string, string][] = [
		["/senju/1.0.0/install.sh", TEXT, "#!/bin/sh\necho 1.0.0\n"],
		["/senju/1.0.0/manifest.json", "application/json", '{"version":"1.0.0"}'],
		["/senju/install.sh", TEXT, "#!/bin/sh\necho latest\n"],
		["/senju/latest.json", "application/json", '{"version":"1.1.0"}'],
	];
	for (const [path, type, body] of cases) {
		const res = await handle(get(path), env, { fetcher: gh.fetcher });
		assert.equal(res.status, 200, path);
		assert.equal(res.headers.get("Content-Type"), type, path);
		assert.equal(res.headers.get("Cache-Control"), "public, max-age=300", path);
		assert.equal(await res.text(), body, path);
	}
	// Each was fetched once, and GitHub's own Content-Type (application/octet-stream) was not passed on.
	assert.equal(gh.urls.length, 4);
});

test("GitHub follows its redirects, with a User-Agent and no token", async () => {
	let init: RequestInit | undefined;
	await handle(get("/senju/1.0.0/manifest.json"), env, {
		fetcher: (async (_url: string, i: RequestInit) => {
			init = i;
			return new Response("{}");
		}) as typeof fetch,
	});
	assert.equal(init?.redirect, "follow");
	const headers = init?.headers as Record<string, string>;
	assert.ok(headers["User-Agent"]);
	assert.equal(headers.Authorization, undefined);
});

test("a file GitHub has not got is 404: the latest while there are only pre-releases, a version not published", async () => {
	const gh = github({ [`${RELEASES}/download/senju-v1.0.0/manifest.json`]: "{}" });
	// A release from before install.sh was put in releases has none: 404 too.
	for (const path of ["/senju/install.sh", "/senju/latest.json", "/senju/1.0.0/install.sh", "/senju/9.9.9/manifest.json"]) {
		const res = await handle(get(path), env, { fetcher: gh.fetcher });
		assert.equal(res.status, 404, path);
		assert.equal(res.headers.get("Cache-Control"), "public, max-age=60", path);
	}
});

test("paths not routed are 404 without asking GitHub", async () => {
	const gh = github();
	for (const path of ["/senju/", "/senju/1.0/install.sh", "/senju/1.0.0/gasho-senju-linux-arm64.tar.gz", "/senju/1.0.0/other.txt"]) {
		const res = await handle(get(path), env, { fetcher: gh.fetcher });
		assert.equal(res.status, 404, path);
		assert.equal(res.headers.get("Cache-Control"), "public, max-age=300", path);
	}
	assert.deepEqual(gh.urls, []);
});

test("the archives are a 302 to GitHub's releases/download, without asking GitHub", async () => {
	const gh = github();
	for (const file of ARCHIVES) {
		const res = await handle(get(`/senju/1.104.0/${file}`), env, { fetcher: gh.fetcher });
		assert.equal(res.status, 302, file);
		assert.equal(res.headers.get("Location"), `https://github.com/4rtofl/Gasho.Senju/releases/download/senju-v1.104.0/${file}`);
		assert.equal(res.headers.get("Cache-Control"), "public, max-age=300");
	}
	assert.deepEqual(gh.urls, []);
});

test("when GitHub fails, its files are a 302 to GitHub, not cached: the next request asks GitHub again", async () => {
	const files: [string, string][] = [
		["/senju/install.sh", `${RELEASES}/latest/download/install.sh`],
		["/senju/latest.json", `${RELEASES}/latest/download/manifest.json`],
		["/senju/1.0.0/install.sh", `${RELEASES}/download/senju-v1.0.0/install.sh`],
		["/senju/1.0.0/manifest.json", `${RELEASES}/download/senju-v1.0.0/manifest.json`],
	];
	for (const [path, url] of files) {
		for (const fetcher of [github({ [url]: 503 }).fetcher, unreachable]) {
			const asked = await ask(path, fetcher);
			assertSentToGitHub(asked, url, path);
			const next = await handle(get(path), env, { ...asked.deps, fetcher: github({ [url]: "back" }).fetcher });
			assert.equal(next.status, 200, path);
			assert.equal(await next.text(), "back", path);
		}
	}
});

test("GitHub is waited for 5 seconds, for its answer and for the whole file: then the same 302", async (t) => {
	const waits = noWaiting(t);
	for (const part of ["answer", "file"] as const) {
		assertSentToGitHub(await ask("/senju/1.0.0/manifest.json", stalledGitHub(part)), `${RELEASES}/download/senju-v1.0.0/manifest.json`, part);
	}
	assert.deepEqual(waits, [5000, 5000]);
});

test("found files and 404s from GitHub are cached by path, without the query", async () => {
	const gh = github({ [`${RELEASES}/download/senju-v1.0.0/manifest.json`]: '{"version":"1.0.0"}' });
	const c = memoryCache();
	const deps = { fetcher: gh.fetcher, cache: c.cache, waitUntil: c.waitUntil };
	assert.equal((await handle(get("/senju/1.0.0/manifest.json"), env, deps)).status, 200);
	assert.equal((await handle(get("/senju/install.sh"), env, deps)).status, 404);
	await c.settled();
	assert.deepEqual([...c.entries.keys()].sort(), [`${BASE}/senju/1.0.0/manifest.json`, `${BASE}/senju/install.sh`]);
	assert.equal(gh.urls.length, 2);

	const again = await handle(get("/senju/1.0.0/manifest.json?x=1"), env, deps);
	assert.equal(again.status, 200);
	assert.equal(again.headers.get("Content-Type"), "application/json");
	assert.equal(await again.text(), '{"version":"1.0.0"}');
	assert.equal((await handle(get("/senju/install.sh"), env, deps)).status, 404);
	assert.equal(gh.urls.length, 2);
});

test("HEAD answers like GET without the body; other methods are 405", async () => {
	const gh = github({ [`${RELEASES}/download/senju-v1.0.0/install.sh`]: "#!/bin/sh\n" });
	const head = await handle(get("/senju/1.0.0/install.sh", "HEAD"), env, { fetcher: gh.fetcher });
	assert.equal(head.status, 200);
	assert.equal(head.headers.get("Content-Type"), TEXT);
	assert.equal(head.body, null);
	const redirect = await handle(get("/senju/1.0.0/gasho-senju-linux-x64.tar.gz", "HEAD"), env, { fetcher: gh.fetcher });
	assert.equal(redirect.status, 302);
	const post = await handle(get("/senju/1.0.0/install.sh", "POST"), env, { fetcher: gh.fetcher });
	assert.equal(post.status, 405);
	assert.equal(post.headers.get("Allow"), "GET, HEAD");
});

test("a trailing slash on RELEASES makes no difference", async () => {
	const res = await handle(get("/senju/1.0.0/gasho-senju-darwin-arm64.zip"), { RELEASES: `${RELEASES}/` });
	assert.equal(res.headers.get("Location"), `${RELEASES}/download/senju-v1.0.0/gasho-senju-darwin-arm64.zip`);
});

// CI runs these tests without npm install, so cloudflare.config.ts is read as text: importing it would need cf/config.
const file = (path: string) => new URL(`../${path}`, import.meta.url);

test("cloudflare.config.ts deploys the same Worker as the wrangler.jsonc it replaced", () => {
	// Without the comment lines, the white space and the trailing commas, so that only the values are compared.
	const config = readFileSync(file("cloudflare.config.ts"), "utf8").replace(/^\s*\/\/.*$/gm, "").replace(/\s+/g, "").replace(/,(?=[}\])])/g, "");
	for (const part of [
		'name:"gasho-senju-install"',
		'entrypoint:"src/index.ts"',
		'compatibilityDate:"2026-11-01"',
		"workersDev:false",
		"observability:{enabled:true}",
		'triggers:[triggers.fetch({pattern:"gasho.4rtofl.org/senju/*",zone:"4rtofl.org"})]',
		`env:{RELEASES:bindings.text("${RELEASES}")}`,
	]) {
		assert.ok(config.includes(part), part);
	}
});

test("the Worker is run, deployed and tailed with cf, and wrangler.jsonc is gone", () => {
	assert.equal(existsSync(file("wrangler.jsonc")), false);
	const { scripts, devDependencies } = JSON.parse(readFileSync(file("package.json"), "utf8"));
	assert.equal(scripts.dev, "cf dev");
	assert.equal(scripts.deploy, "cf deploy");
	assert.equal(scripts.tail, "cf observability tail --worker gasho-senju-install");
	// cf build runs wrangler, so both are needed.
	assert.ok(devDependencies.cf);
	assert.ok(devDependencies.wrangler);
});

test("the README gives no wrangler command", () => {
	const readme = readFileSync(file("README.md"), "utf8");
	assert.doesNotMatch(readme, /wrangler (login|deploy|dev|tail)|wrangler\.jsonc/);
	assert.match(readme, /npx cf auth login/);
	assert.match(readme, /npx cf deploy/);
});
