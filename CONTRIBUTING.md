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
- `test (linux-wayland-gnome)`・`test (linux-wayland-kde)`（コンテナーの中の GNOME と KDE の画面で、Wayland の試験を流す。下の「Wayland の試験」）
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

Linux で組むには、Wayland の部品のために、PipeWire の C ライブラリと clang が要ります（Debian・Ubuntu なら `sudo apt-get install libpipewire-0.3-dev clang libclang-dev`）。入れられない機械では、下の「Wayland の試験」のコンテナーの中で流します。

### X11 の試験

`senju/tests/x11.rs` は、gasho-senju を実際に動かし、試験の窓を撮り、押し、日本語を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。Gasho サーバーは、試験の中に置く仮のもの（`testhub/`）です。

この試験は画面に入力を送るので、`GASHO_SENJU_TEST_DISPLAY` で名前を挙げた X の画面（Xvfb）でだけ動き、`DISPLAY` の画面では動きません。名前が無いときは飛ばします。CI は `GASHO_SENJU_REQUIRE_X11=1` を付けるので、飛ばさずに落ちます。

Xvfb のある機械では、次のように流します（Ubuntu なら `sudo apt-get install xvfb`）。

```sh
Xvfb :99 -screen 0 1440x900x24 -nolisten tcp &
GASHO_SENJU_TEST_DISPLAY=:99 GASHO_SENJU_REQUIRE_X11=1 cargo test --locked
```

Xvfb を入れられない機械では、Xvfb の入ったコンテナー（`ubuntu:24.04` に `xvfb` を入れたもの）の中で、同じコマンドを流します。`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。

### Wayland の試験

`senju/tests/wayland.rs` は、Wayland の画面で gasho-senju を実際に動かし、デスクトップの同意を待つこと（同意の前は `needsHuman` で命令を断る）、全画面の試験の窓を撮り、押し、ASCII の字を打ち、日本語を貼って元のクリップボードに戻すこと、止めるキーをデスクトップに頼めて（記録に `the stop key is ...`）、命令からは押せず、外から押すと止まり、もう一度押すとまた動くこと、restore token で次の起動から聞かれずに戻ることを確かめます。止めるキーは、gasho-senju のセッションではなく、試験が自分で開く RemoteDesktop のセッション（キーボードだけ）から、人のキーボードのように押します。Gasho サーバーは仮のもの（`testhub/`）です。

この試験は画面に入力を送るので、`GASHO_SENJU_TEST_WAYLAND` で名前を挙げた Wayland の画面でだけ動き、`WAYLAND_DISPLAY` の画面では動きません。名前が無いときは飛ばします。CI は `GASHO_SENJU_REQUIRE_WAYLAND=1` を付けるので、飛ばさずに落ちます。

画面は、コンテナーの中にだけ立てます（人の使う機械では立てない）。`wayland/tests/desktop.sh kde|gnome <コマンド>` が、セッションの D-Bus、PipeWire、コンポジター（GNOME は `gnome-shell --headless`、KDE は `kwin_wayland --virtual`）とポータルを立て、`GASHO_SENJU_TEST_WAYLAND` を付けてコマンドを流します。デスクトップの最初の同意は、実機では人が答えますが、この画面の中でだけ、試験が前もって与えます（KDE は permission store の `kde-authorized`、GNOME はポータルが同意のときに残すもの）。

GNOME の画面は、次のように立てます。どれも試験の画面の中だけのもので、gasho-senju のコードには、デスクトップの問いを越える道はありません。

- gnome-shell は、セッションを systemd-logind に問います。そのため、試験の画面に自分の system bus（サービスを起動しない設定）を立て、logind を python3-dbusmock の仮のもの（`--template logind`）にします
- GNOME の GlobalShortcuts のポータルは、組み合わせを人に聞く窓を GNOME 設定（`org.gnome.Settings.GlobalShortcutsProvider`）に頼みます。試験の画面では、`wayland/tests/shortcuts-provider.py` が GNOME 設定のかわりに答え、頼まれた組み合わせを人が許した形で返します。セッションの bus は、GNOME 設定のかわりにこれを起動します（`$XDG_DATA_HOME/dbus-1/services` の .service）
- gnome-shell は、立ち上がると overview を開きます。`desktop.sh` が、それが開いてから閉じ（`org.gnome.Shell` の `OverviewActive`）、試験の窓が画面に出るようにします。root で動くので出る知らせの帯は、試験の画面の設定（`GSETTINGS_BACKEND=keyfile`）で出さないようにします

止めるキーの組み合わせを使わせてよいかの、実機での問い（GNOME は GNOME 設定の窓、KDE はシステム設定のショートカットの画面）は、この試験では確かめません。実機で確かめます（PR の「実機での確かめ方」）。KDE の画面には、システム設定が無いので、問いの画面は開きません。

```sh
docker build -t gasho-senju-wayland-test wayland/tests
# GNOME
docker run --rm --init -v "$PWD:/work" -w /work -e GASHO_SENJU_REQUIRE_WAYLAND=1 -e CARGO_TARGET_DIR=/work/target \
  gasho-senju-wayland-test wayland/tests/desktop.sh gnome cargo test --locked -p gasho-senju --test wayland
# KDE：kwin の画面の配信は OpenGL で描くので、DRM の装置を渡す（vgem の仮の装置でもよい: sudo modprobe vgem）
docker run --rm --init --device /dev/dri -v "$PWD:/work" -w /work -e GASHO_SENJU_REQUIRE_WAYLAND=1 \
  -e CARGO_TARGET_DIR=/work/target \
  gasho-senju-wayland-test wayland/tests/desktop.sh kde cargo test --locked -p gasho-senju --test wayland
```

CI の `test (linux-wayland-kde)` は、`ubuntu-22.04` のランナーで流します。kwin の画面の配信は OpenGL で描くので DRM の装置が要り、CI では vgem（仮の装置）を使います。ところが Linux 6.15 から、vgem は faux のバスに載り、Debian trixie の libdrm と kwin 6.3 はそれを見つけません。`ubuntu-24.04` 以降のランナーのカーネルは、それより新しい版です。`ubuntu-22.04` のランナーが無くなったら、この job は、画面の配信の要らない所（同意を待つ・`needsHuman`）だけを確かめる形に移し、KDE で撮る・押す・貼るのは、DRM の装置のある機械のコンテナーで確かめます。必須のチェックのまま、ランナーが無くなると、すべての PR が止まるからです。

`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。CI では、artifact `wayland-gnome-shots`・`wayland-kde-shots` に置きます。試験が落ちると、`desktop.sh` が画面の記録（コンポジターとポータルの出力）の末尾を出します。

### Windows の試験

`senju/tests/windows.rs` は、Windows の画面で gasho-senju を実際に動かし、最前面の試験の窓を撮り、押し、edit の欄に日本語（と、BMP の外の字）を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。X11 の試験と同じく、Gasho サーバーは仮のもの（`testhub/`）です。

この試験は、その機械の画面に入力を送るので、`GASHO_SENJU_TEST_WINDOWS=1` のときだけ動き、無いときは飛ばします。CI の `test (windows-x64)` は、GitHub の Windows のランナーの画面で流します。手元の Windows で流すときは、試験のあいだ（30 秒ほど）マウスとキーボードに触れないでください。触れると、gasho-senju が人の操作とみなして止まり、試験が落ちます。

```powershell
$env:GASHO_SENJU_TEST_WINDOWS = "1"
cargo test --locked
```

`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。CI では、artifact `windows-shots` に置きます（`gh run download <run の番号> -n windows-shots`）。

Linux から Windows の target の型だけを確かめるときは、`rustup target add x86_64-pc-windows-msvc` のあとで `cargo clippy --target x86_64-pc-windows-msvc --all-targets` を流します。ただし、TLS の依存（rustls の aws-lc-sys）は Linux の上では Windows 向けに組めないので、通すには、TLS の feature を外した写しで流します。試験は CI で流します。

### macOS の試験

`senju/tests/macos.rs` は、署名した `Gasho Senju.app` を `open` で開き（LaunchServices から開いたときだけ動くため）、試験の窓（`senju/tests/macos/TestWindow.swift` を別の .app にしたもの）を撮り、押し、テキスト欄に日本語を打ちます。メニューバーに印があること、ターミナルから起動すると断ること、止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られ、止めるキーが窓に届かないことも確かめます。人の入力は、試験の窓が送ります。Gasho サーバーは仮のもの（`testhub/`）です。

試験の前に、`macos/ci/prepare-test.sh <dir>` が、`target/debug/gasho-senju` から 2 つの .app を作って署名し（`APPLE_DEVELOPER_ID_P12` も `GASHO_SENJU_SIGNING_P12` も無いときは、その場で作った証明書で）、置き場を `GASHO_SENJU_MACOS_APP=…`・`GASHO_SENJU_MACOS_WINDOW=…` の行で出します。この 2 つが無いときは試験を飛ばし、CI の `test (darwin-arm64)` は `GASHO_SENJU_REQUIRE_MACOS=1` で、飛ばさずに落とします。

2 つの .app には、画面収録とアクセシビリティの許可が要ります。CI では、`macos/ci/grant-tcc.sh` が、試験の準備としてだけ、macOS の許可の記録（TCC.db）に書きます（GitHub の macOS のランナーで、`GITHUB_ACTIONS=true` のときだけ動く）。手元の Mac では、このスクリプトは使わず、人がシステム設定で 2 つの .app を許します。試験のあいだ（1 分ほど）は、マウスとキーボードに触れないでください。

```sh
cargo build --all-targets --locked
macos/ci/prepare-test.sh /tmp/senju-apps
export GASHO_SENJU_MACOS_APP="/tmp/senju-apps/Gasho Senju.app"
export GASHO_SENJU_MACOS_WINDOW="/tmp/senju-apps/Gasho Senju Test Window.app"
# 初めては、2 つの .app を一度 open で開き、システム設定の「プライバシーとセキュリティ」の画面収録とアクセシビリティで許す
GASHO_SENJU_REQUIRE_MACOS=1 cargo test --locked --test macos
```

`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。CI では、artifact `macos-shots` に置きます（`gh run download <run の番号> -n macos-shots`）。

GitHub の macOS の arm64 のランナーが足りないと、job が取り消されます（"not acquired by Runner"）。そのときはコードを変えず、流し直します。

Linux から macOS の target の型だけを確かめるときは、`rustup target add aarch64-apple-darwin` のあとで `cargo clippy --target aarch64-apple-darwin` を流します。Windows と同じく、TLS の依存（aws-lc-sys）は Linux の上では組めないので、TLS の feature を外した写しで流します。.app を作る・署名する・試すのは、CI の macOS で行います。

## 著作権とライセンスの表示

全てのファイルに、[REUSE](https://reuse.software/) の形で著作権とライセンスを書きます。CI の `fmt` が `reuse lint` で確かめ、表示の無いファイルがあると落ちます。

- ファイルを足したら、先頭に表示を入れます: `pipx run reuse==6.3.0 annotate --copyright 4rtofl --year <今年> --license MPL-2.0 <ファイル>`
- コメントを書けないファイル（JSON・lock ファイルなど）は、`REUSE.toml` に書きます
- 第三者が作ったものを入れるときは、元の著作者とライセンスで書き、そのライセンスの本文を `LICENSES/` に置きます（`pipx run reuse==6.3.0 download <SPDX の ID>`）
