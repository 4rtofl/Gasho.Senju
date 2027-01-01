<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# gasho-senju-install

`https://gasho.4rtofl.org/senju/` から gasho-senju のリリースを返す Cloudflare Worker（[4rtofl/Gasho.Epic#1117](https://github.com/4rtofl/Gasho.Epic/issues/1117)）。4rtofl/Gasho.Hub の `infra/install`（`/hub/` を返す `gasho-hub-install`）と同じ形です。ファイルの本体は、このリポジトリの GitHub Releases（tag は `senju-v<版>`。[docs/release.md](../../docs/release.md)）に置き、この Worker が返します。install.sh とインストーラーには、この URL だけを教えます。置き場を変えるときは、この Worker（`cloudflare.config.ts` の `env.RELEASES` と `src/install.ts`）だけを直します。

| パス | 返すもの |
|---|---|
| `/senju/install.sh` | 最新のリリースの `install.sh`（GitHub の `releases/latest/download/install.sh`）。Beta チャネル |
| `/senju/latest.json` | 最新のリリースの `manifest.json`。Beta チャネル |
| `/senju/<版>/install.sh`・`/senju/<版>/manifest.json` | tag `senju-v<版>` のリリースのもの（pre-release も） |
| `/senju/<版>/gasho-senju-darwin-arm64.zip`・`gasho-senju-linux-x64.tar.gz`・`gasho-senju-windows-x64.zip` | `https://github.com/4rtofl/Gasho.Senju/releases/download/senju-v<版>/<ファイル>` への 302 |

- `install.sh` と JSON は、Worker が GitHub から取って（GitHub のリダイレクトをたどる）200 で返す。`Content-Type` は `text/plain; charset=utf-8`・`application/json`
- アーカイブは Worker を通さない。Worker は GitHub に問い合わせずに 302 を返し、GitHub がさらにファイルの置き場（`release-assets.githubusercontent.com`）へ 302 する。取る側（install.sh の curl の `-L`）は、2 段のリダイレクトをたどる。無い版・無いファイルは、たどった先で GitHub が 404 を返す
- 受け付けるのは、`x.y.z`（`/^\d{1,9}\.\d{1,9}\.\d{1,9}$/`）の版と、上のファイル名だけ。ほかは 404。メソッドは GET と HEAD だけ（ほかは 405）
- GitHub が 404 を返したものは 404。GitHub の `releases/latest` は pre-release を返さないので、pre-release しか無いあいだ（`SENJU_PRERELEASE=true`）、`/senju/install.sh` と `/senju/latest.json` は 404 になる。無い版も 404。`install.sh` をリリースに入れる前の版（4rtofl/Gasho.Epic#1117 より前）の `/senju/<版>/install.sh` も 404 で、最新のリリースがその前の版のあいだは `/senju/install.sh` も 404
- GitHub が 404 のほかの失敗を返したとき・つながらないとき・5 秒のうちにファイルを送り終えないときは、GitHub の同じファイルへの 302 を返す（`Cache-Control: no-store`。キャッシュしない）。取る側は、GitHub から直接取る。取れなかった理由はログに出す
- キャッシュ：GitHub から取ったものは、Cloudflare の Cache API に、200 は 5 分、404 は 1 分置く（キーはパス。クエリは見ない）。応答の `Cache-Control` も同じ長さ（`public, max-age=300`・`max-age=60`）。アーカイブの 302 と、受け付けないパスの 404 は `max-age=300`。そのため、新しいリリースを公開してから `/senju/latest.json` などに出るまで、最長 5 分（それまで 404 だったものは 1 分）かかる
- GitHub のトークンも secret も持たない（このリポジトリは公開）
- Stable のパス（`/senju/stable/`）は無い。Gasho.Epic の `stable.json` に senju が無いため

## デプロイの手順

4rtofl.org の Cloudflare に入れる人が流します。Cloudflare には `npx cf auth login` でログインしておきます（wrangler のログインは引き継がれません）。`cf` の `cf build` が中で wrangler を呼ぶので、wrangler も依存に残しています。

`gasho.4rtofl.org` の DNS のレコード（`AAAA` `gasho` `100::`、Proxied）は、gasho-daemon の Worker（4rtofl/Gasho.Daemon の `infra/install`）のために作ってあるので、作らなくてよいです。この Worker は、同じ host の `/senju/` の route を足すだけです。

```sh
cd infra/install
npm install
npx cf deploy
```

route（`gasho.4rtofl.org/senju/*`、zone `4rtofl.org`）は `cloudflare.config.ts` の `triggers` に書いてあるので、deploy で付きます。ほかの Worker の route（`/daemon/*`・`/hub/*`・`/web/*`・`/gpui/*`）とは重ならないので、そちらは触りません。`workers.dev` には出しません（`workersDev: false`）。`npx cf observability tail --worker gasho-senju-install` を開いておくと、要求と、GitHub が 404 のほかを返したときのログが見られます。

デプロイしたら、次で確かめます。`/senju/install.sh` が返るのは、`install.sh` の入ったリリースを公開してからです。

```sh
curl -fsSL https://gasho.4rtofl.org/senju/latest.json   # 最新のリリースの manifest.json
v=$(curl -fsSL https://gasho.4rtofl.org/senju/latest.json | node -e 'process.stdin.on("data", (d) => console.log(JSON.parse(d).version))')
curl -sI "https://gasho.4rtofl.org/senju/$v/gasho-senju-linux-x64.tar.gz"   # 302 と Location
curl -fsSL -o x.tar.gz "https://gasho.4rtofl.org/senju/$v/gasho-senju-linux-x64.tar.gz" && shasum -a 256 x.tar.gz   # manifest.json の sha256 と同じ
curl -fsSL https://gasho.4rtofl.org/senju/install.sh | head -40   # VERSION がその版で、SHA-256 が manifest.json と同じ
```

## 手元で動かす

```sh
npm install
npx cf dev        # http://localhost:8787/senju/latest.json などで、本物の GitHub から取って返す
```

`cf dev` は Cloudflare へのログインが要りません（手元の workerd で動く）。キャッシュは `.cloudflare/` に置かれます。

## テスト

```sh
npm test
```

Node.js 24 の組み込みのテストで動かします（`npm install` は要らない）。CI では `.github/workflows/ci.yml` の `install-worker` の job が流します。

`src/index.ts` は Worker の入り口（`export default`）だけにし、中身は `src/install.ts` に置きます。Workers は入り口のモジュールの export を全部 handler と見なすので、定数などを export すると起動しません。

<!-- 重い手順が省かれることの確かめ用の行（マージしない） -->
