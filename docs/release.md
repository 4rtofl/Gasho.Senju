<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# リリース

4rtofl/Gasho.GPUI と同じ形で、4rtofl/Gasho.Epic の main の submodule `Gasho.Senju` が指すコミット（gitlink）から GitHub Releases に公開します（4rtofl/Gasho.Epic#232）。main に PR が入っても、Gasho.Epic の PR がマージされて gitlink が進むまでは公開しません。

- `.github/workflows/release.yml` は `workflow_dispatch` で起動します（4rtofl/Gasho.Epic の `infra/release-trigger` の Worker が 15 分ごとに起動する。Actions の画面から手でも起動できる）。`scripts/release.ts` が gitlink を読み、版を決めます。gitlink が読めないときは止まります
- 版は main にコミットしません。gitlink のコミットにそのままタグ `senju-v<版>` を付け、タグだけを push します。版はビルドの前に、`Cargo.toml` の `[workspace.package]` と、`Cargo.lock` の `gasho-senju`・`gasho-senju-*` に書き込むだけなので、main のソースの版は古いまま（`0.1.0`）です（タグが優先）。PR でも版を変えません
- 版の `x.y` は、4rtofl/Gasho.Epic の `versions.json` の系列に、最初のリリースから揃えます。最初のリリースと、系列が上がったときは `<系列>.0`。系列が同じなら、前のタグから gitlink のコミットまでに、プログラムに入るもの（`core/`・`senju/`・`x11/`・`wayland/`・`windows/`・`macos/` のソースと `macos/scripts/`、`Cargo.toml`・`Cargo.lock`・`rust-toolchain.toml`、`scripts/` の組み立てと詰めのスクリプトと `scripts/install.sh`）が変わったときだけ `z` を 1 上げます。試験だけの変更（`wayland/tests/` など）では上げません。系列が前のタグより古いときや、`versions.json` が読めないときは止まります
- 前のタグが gitlink のコミットの祖先でないとき、gitlink のコミットがこの仕組みより前のとき（その `scripts/release.ts` が無いか、`GASHO_GITLINK_URL` を読まないとき）は、何も公開せずに成功で終わります
- リリースの本文には、前のタグからの PR と、わかれば gitlink を進めた Gasho.Epic の PR とその Issue を書きます。タグを push したのに公開できなかった版は、次の起動でその版だけを公開します
- マシンごとに、その OS のランナーで `scripts/native.ts` が `cargo build --release --locked -p gasho-senju` します
  - darwin-arm64（macos-15）：`macos/scripts/bundle.sh` で `Gasho Senju.app` にし、`sign.sh` で Developer ID の署名をし、`notarize.sh` で公証して ticket を staple し、`ditto` で zip にします。zip を開き直して、`codesign --verify`・`stapler validate`・`spctl --assess` で確かめます
  - linux-x64：ランナー（ubuntu-latest）の上の `ubuntu:22.04` のコンテナーで組みます（`scripts/linux-deps.sh`）。ランナーの Ubuntu で組むと、その glibc より古い機械で動かないからです。組んだあと、要る glibc が 2.35 以下で、要るライブラリが glibc・libgcc・`libpipewire-0.3.so.0` だけで、BIND_NOW で結ばれている（足りない関数があれば起動の時点で落ちる）ことを `objdump -T`・`readelf -d` で確かめます
  - そのコンテナーでは、SPA のヘッダーだけを、Ubuntu 24.04 の `libspa-0.2-dev` 1.0.5-1 のものに差し替えます（deb の SHA-256 を確かめる）。クレート libspa 0.10.1 が、Ubuntu 22.04 の SPA（PipeWire 0.3.48）に無いもの（`spa_meta_first`・`spa_meta_region_is_valid`、`spa_video_info_raw` の `flags`）を feature で切らずに使い、組めないからです。SPA はヘッダーだけ（関数はインラインで、プログラムに組み込まれる）なので、動かすときに要るものは変わりません。`libpipewire` のライブラリとヘッダーは 0.3.48 のままです。libspa のクレートが 0.3.48 で組めるように直ったとき、またはリリースが Ubuntu 22.04 を外すときに、この差し替えを外します
  - windows-x64（windows-latest）：C のランタイムを中に入れて（`crt-static`）組みます。署名はしません（Gasho.GPUI と同じ）
- `scripts/pack.ts` が `dist/release/` に、「[入れ方](usage.md#入れ方)」の 3 つのアーカイブと `manifest.json`（版と、ファイルごとの名前・SHA-256・大きさ）と `install.sh`（`scripts/install.sh` に、版と macOS・Linux のアーカイブの SHA-256 を書き込んだもの）を作り、`scripts/check-release.ts` が大きさ・SHA-256・中身（.app の識別子・版・署名・staple した ticket）と `install.sh` を確かめます
- アーカイブには provenance（artifact attestations）を付けます
- 公開したリリースは、`https://gasho.4rtofl.org/senju/` の Worker（[infra/install](../infra/install/README.md)）が返します。`/senju/install.sh`・`/senju/latest.json` が最新のリリースのもの、`/senju/<版>/install.sh`・`/senju/<版>/manifest.json`・`/senju/<版>/<アーカイブ>` がその版のものです

## macOS の署名と公証の secret

本当のリリースでは、`Gasho Senju.app` を必ず Developer ID で署名し、公証を受けます。次の Actions の secret が 1 つでも無いと、macOS の job が落ち、リリースは出ません。自分で署名した証明書のものは出しません。最初のリリースを別の署名で出すと、designated requirement が違うものになり、あとで Developer ID に移ったときに、人が許した画面収録とアクセシビリティの許可が消えるからです。

| secret | 中身 |
|---|---|
| `APPLE_DEVELOPER_ID_P12` | Developer ID Application の証明書と秘密鍵の .p12 を base64 にしたもの |
| `APPLE_DEVELOPER_ID_PASSWORD` | その .p12 のパスワード |
| `APPLE_TEAM_ID` | Apple の開発者のチームの ID（10 文字）。署名のチームがこれであることを確かめる |
| `APPLE_NOTARY_KEY` | App Store Connect API の鍵（.p8）の中身 |
| `APPLE_NOTARY_KEY_ID` | その鍵の ID |
| `APPLE_NOTARY_ISSUER_ID` | その鍵の Issuer ID |

`com.apple.developer.persistent-content-capture`（画面収録の定期的な確かめを止める権限）は、申請していないので使いません。

ほかに要る設定は、Actions の変数 `SENJU_PRERELEASE` だけです（`true` の間は pre-release として公開する。無ければ普通のリリース）。タグは `GITHUB_TOKEN` で push するので、deploy key は要りません。

## PR での試し

`workflow_dispatch` の workflow は、既定のブランチに入るまで手で流せません。そのため、`release.yml`・`scripts/`・`macos/scripts/` を変えた PR では、`release.yml` が試しとして流れます。

- plan は `scripts/release.ts trial` です。PR のコミットを、ソースの版（`0.1.0`）のまま組みます。gitlink・`versions.json`・GitHub の API は読みません
- 3 つの OS で組み、詰めて、本当のリリースと同じ確かめをします。できたファイルは Artifact `release` に入ります（`gh run download <run> -R 4rtofl/Gasho.Senju -n release`）
- 権限は読むだけです。タグ・リリース・attestation を作らず、secret も使いません。`Gasho Senju.app` は、その run で作って捨てる証明書で署名し、公証しません（staple した ticket が無いことだけが、本当のリリースと違います）

また、`build.yml` が、すべての PR で、linux-x64 をリリースと同じ形（`ubuntu:22.04` のコンテナー）で組み（`build (linux-x64)`）、できたものを Ubuntu 22.04・24.04、Debian 12・13、Fedora、Arch Linux のコンテナーで、PipeWire のライブラリだけを入れて起動します（`run (linux-x64, <image>)`）。CI（`ci.yml`）はランナーの Ubuntu で組むので、古い glibc や PipeWire 0.3.48 のヘッダーで組めない変更が、リリースで初めて落ちないようにするためです。

スクリプトは Node.js 24 だけで動きます（npm のパッケージは使いません）。

```sh
node --test scripts/*.test.ts     # スクリプトの試験（CI の scripts）
node scripts/native.ts <machine>  # native/<machine>/ に組む（darwin-arm64・linux-x64・windows-x64。その OS の上で）
node scripts/pack.ts              # native/ の分から dist/release/ を作る
node scripts/check-release.ts     # dist/release/ を確かめる（3 つのマシンの分が要る）
node scripts/release.ts plan      # 次に公開する版を見る（gh が要る。GASHO_GITLINK_URL で gitlink を、GASHO_VERSIONS_URL で versions.json を差し替えられる）
```
