// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// Answers https://gasho.4rtofl.org/senju/ with the releases of gasho-senju, which live in the GitHub Releases of
// 4rtofl/Gasho.Senju (tag senju-v<version>; release.yml, Gasho.Senju#5). install.sh and the installer are only told the
// URLs here, so the files can move by changing this Worker alone:
//
//   /senju/install.sh                              install.sh of the latest release (the Beta channel)
//   /senju/latest.json                             manifest.json of the latest release (the Beta channel)
//   /senju/<version>/install.sh, …/manifest.json   the files of the release senju-v<version> (pre-releases too)
//   /senju/<version>/gasho-senju-<platform>.*      302 to the file on GitHub (the archives do not pass through here)
//
// install.sh and the JSON are fetched from GitHub and answered with 200, kept for a few minutes in Cloudflare's cache.
// Anything else is 404, and so is what GitHub has not got: the latest release while there are only pre-releases
// (GitHub's releases/latest leaves them out), a version not published, or install.sh of a release from before
// releases had it. No token: the repository is public.
//
// When GitHub fails, cannot be reached, or has not sent the file within 5 seconds, they are a 302 to the same file on
// GitHub (not cached): the one asking may well reach GitHub when this Worker does not (Gasho.Epic#1526).

/** The versions: x.y.z, the way scripts/release.ts makes them. */
export const VERSION_RE = /^\d{1,9}\.\d{1,9}\.\d{1,9}$/;
/** The archives of a release (scripts/pack.ts): the app zipped for macOS, a tarball for Linux, a zip for Windows. */
export const ARCHIVES = ["gasho-senju-darwin-arm64.zip", "gasho-senju-linux-x64.tar.gz", "gasho-senju-windows-x64.zip"];

/** How long an answer from GitHub is kept, in seconds: a file, and the 404 of one that is not there (yet). */
export const FOUND_TTL = 300;
export const MISSING_TTL = 60;
/** How long GitHub is waited for, until the whole file is here, in milliseconds. */
const TIMEOUT_MS = 5_000;

export const TEXT = "text/plain; charset=utf-8";
export const JSON_TYPE = "application/json";

export interface Env {
	/** The Releases of the repository, e.g. https://github.com/4rtofl/Gasho.Senju/releases (env in cloudflare.config.ts). */
	RELEASES: string;
}

/** What a path is answered with: a file fetched from GitHub, or a redirect to one. */
export type Route = { kind: "fetch"; url: string; type: string } | { kind: "redirect"; url: string };

/** The route of the path, or null for one this Worker does not answer (404). */
export function route(pathname: string, releases: string): Route | null {
	const latest = `${releases}/latest/download`;
	if (pathname === "/senju/install.sh") return { kind: "fetch", url: `${latest}/install.sh`, type: TEXT };
	if (pathname === "/senju/latest.json") return { kind: "fetch", url: `${latest}/manifest.json`, type: JSON_TYPE };
	const m = /^\/senju\/([^/]+)\/([^/]+)$/.exec(pathname);
	if (!m || !VERSION_RE.test(m[1]!)) return null;
	const [, version, file] = m as unknown as [string, string, string];
	const at = `${releases}/download/senju-v${version}`;
	if (file === "install.sh") return { kind: "fetch", url: `${at}/install.sh`, type: TEXT };
	if (file === "manifest.json") return { kind: "fetch", url: `${at}/manifest.json`, type: JSON_TYPE };
	if (ARCHIVES.includes(file)) return { kind: "redirect", url: `${at}/${file}` };
	return null;
}

/** The part of Cloudflare's Cache (caches.default) used here. */
export interface CacheLike {
	match(key: Request): Promise<Response | undefined>;
	put(key: Request, response: Response): Promise<void>;
}

export interface Deps {
	fetcher?: typeof fetch;
	cache?: CacheLike;
	/** Lets the cache be written after the answer is sent (ctx.waitUntil). */
	waitUntil?: (p: Promise<unknown>) => void;
}

function cacheControl(seconds: number): string {
	return `public, max-age=${seconds}`;
}

function notFound(seconds = MISSING_TTL): Response {
	return new Response("Not Found\n", { status: 404, headers: { "Content-Type": TEXT, "Cache-Control": cacheControl(seconds) } });
}

/** Fetches the file from GitHub (which redirects to its storage): 200 with it, 404 when GitHub has none, a 302 to it otherwise. */
async function fromGitHub(r: Extract<Route, { kind: "fetch" }>, fetcher: typeof fetch, log: (s: string) => void): Promise<Response> {
	try {
		const res = await fetcher(r.url, { headers: { "User-Agent": "gasho-senju-install" }, redirect: "follow", signal: AbortSignal.timeout(TIMEOUT_MS) });
		if (res.status === 200) {
			const body = await res.arrayBuffer();
			return new Response(body, {
				status: 200,
				headers: { "Content-Type": r.type, "Cache-Control": cacheControl(FOUND_TTL), "X-Content-Type-Options": "nosniff" },
			});
		}
		await res.body?.cancel();
		if (res.status === 404) return notFound();
		log(`GET ${r.url}: HTTP ${res.status}`);
	} catch (e) {
		log(`GET ${r.url} failed: ${e instanceof Error ? e.message : String(e)}`);
	}
	return new Response(null, { status: 302, headers: { Location: r.url, "Cache-Control": "no-store" } });
}

/** Answers a request to the Worker. */
export async function handle(request: Request, env: Env, deps: Deps = {}, log: (s: string) => void = console.log): Promise<Response> {
	const { fetcher = fetch, cache, waitUntil = () => undefined } = deps;
	if (request.method !== "GET" && request.method !== "HEAD") {
		return new Response("Method Not Allowed\n", { status: 405, headers: { Allow: "GET, HEAD", "Content-Type": TEXT } });
	}
	const url = new URL(request.url);
	const releases = env.RELEASES.replace(/\/+$/, "");
	const r = route(url.pathname, releases);
	let res: Response;
	if (r === null) {
		res = notFound(FOUND_TTL);
	} else if (r.kind === "redirect") {
		res = new Response(null, { status: 302, headers: { Location: r.url, "Cache-Control": cacheControl(FOUND_TTL) } });
	} else {
		// The query is left out of the key, so that it cannot make every request go to GitHub.
		const key = new Request(`${url.origin}${url.pathname}`);
		const hit = await cache?.match(key);
		if (hit) {
			res = hit;
		} else {
			res = await fromGitHub(r, fetcher, log);
			if (cache && (res.status === 200 || res.status === 404)) waitUntil(cache.put(key, res.clone()));
		}
	}
	if (request.method === "HEAD") return new Response(null, { status: res.status, headers: res.headers });
	return res;
}
