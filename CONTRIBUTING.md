<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# Gasho.Senju への貢献

貢献の決まり（Issue の立て方、ブランチ、PR、レビューとマージ、リリース）は、Gasho のすべてのリポジトリで共通で、[Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md) にあります。ここには、このリポジトリだけのことを書きます。

## 必須のチェック

main のルールセットは、PR に次のチェックを求めます。すべて通らないと、マージできません。

- `fmt`（`reuse lint` も流す。下の「著作権とライセンスの表示」）
- `clippy (linux-x64)`
- `test (linux-x64)`（Xvfb の上の X11 の試験も流す。下の「X11 の試験」）
- `clippy (windows-x64)`
- `test (windows-x64)`（Windows のランナーの画面で、Windows の試験も流す。下の「Windows の試験」）
- `epic-approved`（承認の要る Epic の sub PR を、その Epic の PR が承認されるまで main に入れない。[4rtofl/Gasho.Epic#894](https://github.com/4rtofl/Gasho.Epic/issues/894)）
  - 承認の要る Epic（Epic の bot が、その Epic の PR に承認を求めるもの）の sub PR では、Epic の PR が承認されるまで pending のままです。承認されると、Epic の bot が success にします
  - ほかの PR（承認の要らない Epic の sub PR、sub PR でない PR）には、Gasho.Epic の sub PR の bot（Gasho Triage の App。`.github/workflows/sub-pr-auto-merge.yml`）が、すぐ success を付けます
  - fork からの PR には付きません。fork からの PR は受け付けません（[Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md)）
  - 判定と付け方は、[Gasho.Epic の README の「sub PR の自動マージ」](https://github.com/4rtofl/Gasho.Epic/blob/main/README.md#承認の要る-epic-の-sub-prepic-approved)にあります
  - Gasho.Senju には、Gasho Triage の App がまだ入っていません。そのため今は、承認の要らない PR にも success が付かず、`epic-approved` で止まります。App が入るまで、ルールセットはこのチェックの出どころ（GitHub App）を限っていません

必須のチェックや、下の「手元で確かめる」のコマンドを変えたときは、このファイルを同じ PR で直します。[Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md) の必須のチェックの表も、同じ親の Issue の中で直します（[この決まりを変えるとき](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md#この決まりを変えるとき)）。

## 手元で確かめる

PR を出す前に、次を流します。

```sh
cargo fmt --all --check
pipx run reuse==6.3.0 lint
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

ほかの重い作業と同じ機械で流すときは、`cargo clippy` と `cargo test` に `--jobs 2` を付けると、メモリーを抑えられます。

### X11 の試験

`senju/tests/x11.rs` は、gasho-senju を実際に動かし、試験の窓を撮り、押し、日本語を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。Gasho サーバーは、試験の中に置く仮のもの（`testhub/`）です。

この試験は画面に入力を送るので、`GASHO_SENJU_TEST_DISPLAY` で名前を挙げた X の画面（Xvfb）でだけ動き、`DISPLAY` の画面では動きません。名前が無いときは飛ばします。CI は `GASHO_SENJU_REQUIRE_X11=1` を付けるので、飛ばさずに落ちます。

Xvfb のある機械では、次のように流します（Ubuntu なら `sudo apt-get install xvfb`）。

```sh
Xvfb :99 -screen 0 1440x900x24 -nolisten tcp &
GASHO_SENJU_TEST_DISPLAY=:99 GASHO_SENJU_REQUIRE_X11=1 cargo test --locked
```

Xvfb を入れられない機械では、Xvfb の入ったコンテナー（`ubuntu:24.04` に `xvfb` を入れたもの）の中で、同じコマンドを流します。`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。

### Windows の試験

`senju/tests/windows.rs` は、Windows の画面で gasho-senju を実際に動かし、最前面の試験の窓を撮り、押し、edit の欄に日本語（と、BMP の外の字）を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。X11 の試験と同じく、Gasho サーバーは仮のもの（`testhub/`）です。

この試験は、その機械の画面に入力を送るので、`GASHO_SENJU_TEST_WINDOWS=1` のときだけ動き、無いときは飛ばします。CI の `test (windows-x64)` は、GitHub の Windows のランナーの画面で流します。手元の Windows で流すときは、試験のあいだ（30 秒ほど）マウスとキーボードに触れないでください。触れると、gasho-senju が人の操作とみなして止まり、試験が落ちます。

```powershell
$env:GASHO_SENJU_TEST_WINDOWS = "1"
cargo test --locked
```

`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。CI では、artifact `windows-shots` に置きます（`gh run download <run の番号> -n windows-shots`）。

Linux から Windows の target の型だけを確かめるときは、`rustup target add x86_64-pc-windows-msvc` のあとで `cargo clippy --target x86_64-pc-windows-msvc --all-targets` を流します。ただし、TLS の依存（rustls の aws-lc-sys）は Linux の上では Windows 向けに組めないので、通すには、TLS の feature を外した写しで流します。試験は CI で流します。

## 著作権とライセンスの表示

全てのファイルに、[REUSE](https://reuse.software/) の形で著作権とライセンスを書きます。CI の `fmt` が `reuse lint` で確かめ、表示の無いファイルがあると落ちます。

- ファイルを足したら、先頭に表示を入れます: `pipx run reuse==6.3.0 annotate --copyright 4rtofl --year <今年> --license MPL-2.0 <ファイル>`
- コメントを書けないファイル（JSON・lock ファイルなど）は、`REUSE.toml` に書きます
- 第三者が作ったものを入れるときは、元の著作者とライセンスで書き、そのライセンスの本文を `LICENSES/` に置きます（`pipx run reuse==6.3.0 download <SPDX の ID>`）
