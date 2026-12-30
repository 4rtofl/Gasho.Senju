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
- `epic-approved`（承認の要る Epic の sub PR を、その Epic の PR が承認されるまで main に入れない。[4rtofl/Gasho.Epic#894](https://github.com/4rtofl/Gasho.Epic/issues/894)）
  - 承認の要る Epic（Epic の bot が、その Epic の PR に承認を求めるもの）の sub PR では、Epic の PR が承認されるまで pending のままです。承認されると、Epic の bot が success にします
  - ほかの PR（承認の要らない Epic の sub PR、sub PR でない PR）には、Gasho.Epic の sub PR の bot（Gasho Triage の App。`.github/workflows/sub-pr-auto-merge.yml`）が、すぐ success を付けます
  - fork からの PR には付きません。fork からの PR は受け付けません（[Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md)）
  - 判定と付け方は、[Gasho.Epic の README の「sub PR の自動マージ」](https://github.com/4rtofl/Gasho.Epic/blob/main/README.md#承認の要る-epic-の-sub-prepic-approved)にあります
  - Gasho.Senju には、Gasho Triage の App がまだ入っていません。そのため今は、承認の要らない PR にも success が付かず、`epic-approved` で止まります。App が入るまで、ルールセットはこのチェックの出どころ（GitHub App）を限っていません

ほかに、次のチェックが PR で流れます。今は必須ではありません。ルールセットに足すかは、積んだ sub PR が main に入ったあとで決めます。

- `test (linux-wayland-gnome)`・`test (linux-wayland-kde)`（コンテナーの中の GNOME と KDE の画面で、Wayland の試験を流す。下の「Wayland の試験」）
- `clippy (windows-x64)`
- `test (windows-x64)`（Windows のランナーの画面で、Windows の試験も流す。下の「Windows の試験」）
- `darwin-arm64`（macOS の lint と試験を 1 つの job で流す。macOS のランナーは少なく、組織のリポジトリで取り合うので、空きを 1 回だけ待つ。試験の step（`cargo test (on the screen)`。macOS のランナーの画面で、macOS の試験も流す。下の「macOS の試験」）のあとに、試験が落ちても `cargo clippy` と `the scripts' syntax` を流し、どれが落ちたかは step に出る。[4rtofl/Gasho.Epic#1165](https://github.com/4rtofl/Gasho.Epic/issues/1165)）
- `scripts`（`ci.yml`。リリースのスクリプト `scripts/*.ts` と `scripts/install.sh` の試験と、egpui と gpui が Windows のものにだけ入ることの確かめ（`cargo tree`。組まない）。`node --test scripts/*.test.ts`）
- `install-worker`（`ci.yml`。`gasho.4rtofl.org/senju/` を返す Worker `infra/install` の試験。`(cd infra/install && npm test)`）
- `build (linux-x64)`（`build.yml`。すべての PR で、linux-x64 をリリースと同じ形で組む。下の「バイナリを受け取る」）
- `run (linux-x64, <image>)`（`build.yml`。組んだものを、Ubuntu 22.04・24.04、Debian 12・13、Fedora、Arch Linux のコンテナーで、PipeWire のライブラリだけを入れて起動する）
- `native (darwin-arm64)`・`native (linux-x64)`・`native (windows-x64)`・`pack`（`release.yml` の試し。`release.yml`・`scripts/`・`macos/scripts/` を変えた PR だけ。下の「リリース」）
- `ael`（`ci.yml`。`.ael/` の設計とコードを AEL で突き合わせる。下の「AEL」。必須にするかは、2 週の様子見のあとに別の Issue で決める。[4rtofl/Gasho.Epic#1200](https://github.com/4rtofl/Gasho.Epic/issues/1200)）

必須のチェックや、下の「手元で確かめる」のコマンドを変えたときは、このファイルを同じ PR で直します。[Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md) の必須のチェックの表も、同じ親の Issue の中で直します（[この決まりを変えるとき](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md#この決まりを変えるとき)）。

## 手元で確かめる

PR を出す前に、手元で流すのは次の軽い確かめだけです（[Gasho.Epic の CONTRIBUTING.md の「ビルドと試験」](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md#ビルドと試験)、[4rtofl/Gasho.Epic#860](https://github.com/4rtofl/Gasho.Epic/issues/860)）。

```sh
cargo fmt --all --check
pipx run reuse==6.3.0 lint
node --test scripts/*.test.ts      # リリースのスクリプトか install.sh か Rust の依存を変えたとき（Node.js 24 と cargo）
(cd infra/install && npm test)     # infra/install の Worker を変えたとき（Node.js 24）
```

`cargo build`・`cargo clippy`・`cargo test` は手元で流さず、PR の CI（上の「必須のチェック」と、その下の並びのもの）に任せます。下の X11・Wayland・Windows・macOS の試験も、CI が流します。落ちたら、次で読んで直します。

```sh
gh pr checks <PR の番号> -R 4rtofl/Gasho.Senju
gh run view <run の ID> -R 4rtofl/Gasho.Senju --log-failed
```

試す前にマージされたくないときは、Draft の PR（`gh pr create --draft`）で CI を回します。sub PR の自動マージは Draft を対象にしませんが、CI の `pull_request` は Draft でも走ります。手元でビルドし、試験を流すのは、利用者が頼んだときと、GitHub Actions が使えないときだけです。下の試験の節の流し方は、そのときのためのものです。

そのとき Linux で組むには、Wayland の部品のために、PipeWire の C ライブラリと clang が要ります（Debian・Ubuntu なら `sudo apt-get install libpipewire-0.3-dev clang libclang-dev`）。入れられない機械では、下の「Wayland の試験」のコンテナーの中で流します。

### バイナリを受け取る

できたバイナリが要るとき（画面を撮る、動きを確かめる）は、手元でビルドせず、GitHub Actions の `build.yml`（`Build`）にブランチの linux-x64 の release ビルドを作らせ、Artifact `build-linux-x64` を受け取ります（[4rtofl/Gasho.Epic#860](https://github.com/4rtofl/Gasho.Epic/issues/860)）。

| ビルドの workflow | Artifact | 中身 |
|---|---|---|
| `build.yml`（`Build`） | `build-linux-x64` | `gasho-senju`（linux-x64 の release ビルド。リリースと同じく `ubuntu:22.04` のコンテナーで組み、glibc 2.35 以降と `libpipewire-0.3.so.0` で動く） |
| `ci.yml`（`CI`）の `test (windows-x64)` | `windows-exe` | `gasho-senju.exe`（試験で組んだ debug ビルド。release と同じく GUI のサブシステムで、ダブルクリックや通知領域のメニューを実機で試せる。release より遅く大きい） |

`build-linux-x64` には `gasho-senju` だけが入り、7 日で消えます。linux-x64 だけで、ほかの OS は選べません（macOS と Windows の release ビルドは、下の「リリース」の試しの Artifact `release` にあります）。Windows の exe を試すだけなら、PR の `test (windows-x64)` の run の `windows-exe`（7 日で消える）を受け取ります（`gh run download <run> -R 4rtofl/Gasho.Senju -n windows-exe -D <dir>`）。ブランチは push してから流します。PR を出したブランチなら、PR の `build (linux-x64)` の run の Artifact も同じものです。

```sh
branch=feat/123-example
gh workflow run build.yml -R 4rtofl/Gasho.Senju --ref "$branch"
# run が一覧に出るまで数秒かかる。空なら、おいてから流し直す
run=$(gh run list -R 4rtofl/Gasho.Senju --workflow build.yml --branch "$branch" --event workflow_dispatch --limit 1 --json databaseId -q '.[0].databaseId')
gh run watch "$run" -R 4rtofl/Gasho.Senju --exit-status
gh run download "$run" -R 4rtofl/Gasho.Senju -n build-linux-x64 -D build-linux-x64
chmod +x build-linux-x64/gasho-senju   # Artifact では実行の権限が落ちる
```

`workflow_dispatch` は、`build.yml` が main に入るまで使えません。それまでは、PR の run の Artifact を受け取ります（`gh run download <run> -R 4rtofl/Gasho.Senju -n build-linux-x64 -D build-linux-x64`）。

### X11 の試験

`senju/tests/x11.rs` は、gasho-senju を実際に動かし、試験の窓を撮り、押し、日本語を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。Gasho サーバーは、試験の中に置く仮のもの（`testhub/`）です。

この試験は画面に入力を送るので、`GASHO_SENJU_TEST_DISPLAY` で名前を挙げた X の画面（Xvfb）でだけ動き、`DISPLAY` の画面では動きません。名前が無いときは飛ばします。CI は `GASHO_SENJU_REQUIRE_X11=1` を付けるので、飛ばさずに落ちます。

CI の `test (linux-x64)` が、Xvfb を立ててこの試験を流します。手元で流すのは、利用者が頼んだときと、GitHub Actions が使えないときだけです（上の「手元で確かめる」）。そのとき、Xvfb のある機械では、次のように流します（Ubuntu なら `sudo apt-get install xvfb`）。

```sh
Xvfb :99 -screen 0 1440x900x24 -nolisten tcp &
GASHO_SENJU_TEST_DISPLAY=:99 GASHO_SENJU_REQUIRE_X11=1 cargo test --locked
```

Xvfb を入れられない機械では、Xvfb の入ったコンテナー（`ubuntu:24.04` に `xvfb` を入れたもの）の中で、同じコマンドを流します。`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。

### Wayland の試験

`senju/tests/wayland.rs` は、Wayland の画面で gasho-senju を実際に動かし、デスクトップの同意を待つこと（同意の前は `needsHuman` で命令を断る）、全画面の試験の窓を撮り、押し、ASCII の字を打ち、日本語を貼って元のクリップボードに戻すこと、止めるキーをデスクトップに頼めて（記録に `the stop key is ...`）、命令からは押せず、外から押すと止まり、もう一度押すとまた動くこと、restore token で次の起動から聞かれずに戻ることを確かめます。止めるキーは、gasho-senju のセッションではなく、試験が自分で開く RemoteDesktop のセッション（キーボードだけ）から、人のキーボードのように押します。Gasho サーバーは仮のもの（`testhub/`）です。

動いているあいだにデスクトップが変わったときのことも確かめます。

- 画面の構成が変わると（GNOME は向き、KDE は拡大率）、変わったあとの大きさの、今の絵が返り、変わったあとの座標で押すと届くこと。restore token が使えないと、人を待つこと
- GNOME がロックでセッションを閉じると、人を待ち、解けると、また命令が通ること。ロックされていないのにセッションが閉じると、止まること（この 2 つは GNOME だけ）
- ポータル（xdg-desktop-portal）か、その裏の xdg-desktop-portal-gnome・-kde を終わらせて起動し直すと、止めるキーを 1 度だけ頼み直し、共有を開き直して、押すと届き、止めるキーで止まること

この試験は画面に入力を送るので、`GASHO_SENJU_TEST_WAYLAND` で名前を挙げた Wayland の画面でだけ動き、`WAYLAND_DISPLAY` の画面では動きません。名前が無いときは飛ばします。CI は `GASHO_SENJU_REQUIRE_WAYLAND=1` を付けるので、飛ばさずに落ちます。

CI の `test (linux-wayland-gnome)`・`test (linux-wayland-kde)` が、下のコンテナーの画面でこの試験を流します。手元で流すのは、利用者が頼んだときと、GitHub Actions が使えないときだけです（上の「手元で確かめる」）。

画面は、コンテナーの中にだけ立てます（人の使う機械では立てない）。`wayland/tests/desktop.sh kde|gnome <コマンド>` が、セッションの D-Bus、PipeWire、コンポジター（GNOME は `gnome-shell --headless`、KDE は `kwin_wayland --virtual`）とポータルを立て、`GASHO_SENJU_TEST_WAYLAND` を付けてコマンドを流します。デスクトップの最初の同意は、実機では人が答えますが、この画面の中でだけ、試験が前もって与えます（KDE は permission store の `kde-authorized`、GNOME はポータルが同意のときに残すもの）。

GNOME の画面は、次のように立てます。どれも試験の画面の中だけのもので、gasho-senju のコードには、デスクトップの問いを越える道はありません。

- gnome-shell は、セッションを systemd-logind に問います。そのため、試験の画面に自分の system bus（サービスを起動しない設定）を立て、logind を python3-dbusmock の仮のもの（`--template logind`）にします
- GNOME の GlobalShortcuts のポータルは、組み合わせを人に聞く窓を GNOME 設定（`org.gnome.Settings.GlobalShortcutsProvider`）に頼みます。試験の画面では、`wayland/tests/shortcuts-provider.py` が GNOME 設定のかわりに答え、頼まれた組み合わせを人が許した形で返します。セッションの bus は、GNOME 設定のかわりにこれを起動します（`$XDG_DATA_HOME/dbus-1/services` の .service）
- gnome-shell は、立ち上がると overview を開きます。`desktop.sh` が、それが開いてから閉じ（`org.gnome.Shell` の `OverviewActive`）、試験の窓が画面に出るようにします。root で動くので出る知らせの帯は、試験の画面の設定（`GSETTINGS_BACKEND=keyfile`）で出さないようにします
- `gnome-shell --headless` は、ロックの画面を持ちません。ロックのときに gnome-shell がする「画面の共有を禁じる」ことは、試験が `org.gnome.Shell.Eval` で頼みます（そのために `--unsafe-mode` を付けます）。ロックされているかの問い（`org.gnome.ScreenSaver`）には、`wayland/tests/screensaver.py` が答えます

KDE の画面の拡大率は、試験が `kscreen-doctor` で変えます。どの試験も同じ 1 つの画面を使うので、`desktop.sh` は `RUST_TEST_THREADS=1` を付けて、1 つずつ流します。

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

日本語を貼るときに、貼る先が打った文を受け取り、コピーしてあった中身が消えないことは、`wayland/tests/clipboard.rs` でも確かめます。試験の中に仮のコンポジター（`wayland/tests/fake_compositor/`）を立て、GNOME・KDE 用と Hyprland 用のクリップボードの両方を、中身を渡さないアプリ、貼っているあいだにコピーするアプリ、貼るのが遅いアプリ、置いた文をすぐ読むプログラムや同じ中身で置き直すプログラム、戻した中身のすべての型を一度に読むプログラム、読まないプログラムを相手に動かし、コンポジターとの接続も切ります。画面は要らず、CI の `test (linux-x64)` で流れます。

次の 2 つも、画面は要らず、CI の `test (linux-x64)` で流れます。

- `wayland/tests/stop_key.rs`：ポータルが起動し直したときに止めるキーを頼み直すこと、落ちたまま戻らなければ起動を頼み、起動できなければ理由を伝えること、起動し直しが無ければ 1 度しか頼まないこと、1 回押すと 1 回だけ届くこと、人が断ったら頼み直さず、問いの途中で裏のプロセスが落ちたときは頼み直すこと。KDE では、答えない GNOME の `org.gnome.ScreenSaver` を待たないこと。試験ごとに `dbus-daemon`（Debian・Ubuntu の `dbus` パッケージ）で自分の D-Bus を立て、仮のポータルを相手に動かします。Hyprland の止めるキーも同じコードです
- `wayland/tests/outputs.rs`：コンポジターが起動し直したあとも、画面の構成の変化を知ること。試験の中の仮のコンポジターを相手に動かします

### Windows の試験

`senju/tests/windows.rs` は、Windows の画面で gasho-senju を実際に動かし、最前面の試験の窓を撮り、押し、edit の欄に日本語（と、BMP の外の字）を打ちます。止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られることも確かめます。X11 の試験と同じく、Gasho サーバーは仮のもの（`testhub/`）です。

`senju/tests/windows_tray.rs` は、ダブルクリックしたときの gasho-senju を確かめます。exe が GUI のサブシステムであること、`version`・`help`・`run` の出力がコンソールに出ること、引数なしで開くと登録のウィンドウ（別のプロセス）が出て、登録のあと常駐してつながること、Gasho サーバーが登録を知らないと答えるとウィンドウが出直すこと、ウィンドウをやめる・外から終わらせる・開けないときも常駐している側が動き続けること、exe のマニフェストが 1 つであること、通知領域のメニュー（仮の右クリックで開き、項目をマウスで押す）で止めるキー・印・人が触れたら止まる・ログ・ログオン時に起動するを変えると `senju-settings.json` と HKCU の Run に残ること、ロシア語の配列で、止めるキーを変えられなかったときに前のキーが残り、別のキーには変えられること、止めるキーの窓が開いているあいだに登録が取り消されると、閉じたあとに登録のウィンドウが 1 つ開くこと、1 つの登録に 2 つ目が動かないこと、です。登録のウィンドウは gpui が描き、子の HWND が無いので、題とプロセスで見つけ、画面へのキーとマウスの入力で動かします。`windows.rs` が最前面の窓を残すので、別の試験の exe にしています。設定のファイル・Run の値・mutex の決め方は、`windows/` の単体の試験（`settings.rs`・`app.rs`・`stop_key.rs`）でも確かめます。字のキーの決め方は、`input.rs` の単体の試験が、Windows の US・ドイツ語・フランス語・ロシア語の配列を読み込んで確かめます。

これらの試験は、その機械の画面に入力を送るので、`GASHO_SENJU_TEST_WINDOWS=1` のときだけ動き、無いときは飛ばします。CI の `test (windows-x64)` は、GitHub の Windows のランナーの画面で流します。手元で流すのは、利用者が頼んだときと、GitHub Actions が使えないときだけです（上の「手元で確かめる」）。手元の Windows で流すときは、試験のあいだ（30 秒ほど）マウスとキーボードに触れないでください。触れると、gasho-senju が人の操作とみなして止まり、試験が落ちます。

```powershell
$env:GASHO_SENJU_TEST_WINDOWS = "1"
cargo test --locked
```

`GASHO_SENJU_SHOT_DIR` にフォルダーを渡すと、試験で撮った画面を PNG で残します。CI では、artifact `windows-shots` に置きます（`gh run download <run の番号> -n windows-shots`）。

Linux から Windows の target の型だけを確かめるときは、`rustup target add x86_64-pc-windows-msvc` のあとで `cargo clippy --target x86_64-pc-windows-msvc --all-targets` を流します。ただし、TLS の依存（rustls の aws-lc-sys）は Linux の上では Windows 向けに組めないので、通すには、TLS の feature を外した写しで流します。試験は CI で流します。

### macOS の試験

`senju/tests/macos.rs` は、署名した `Gasho Senju.app` を `open` で開き（LaunchServices から開いたときだけ動くため）、試験の窓（`senju/tests/macos/TestWindow.swift` を別の .app にしたもの）を撮り、押し、テキスト欄に日本語を打ちます。メニューバーに印があること、ターミナルから起動すると断ること、止めるスイッチ（人がマウスに触れたとき・止めるキー）で命令が断られ、止めるキーが窓に届かないことも確かめます。別の試験で、登録を取り消されて終わるときに理由の窓が出ることと、人が終わらせたときは出ないことを確かめます。人の入力は、試験の窓が送ります。Gasho サーバーは仮のもの（`testhub/`）です。

試験の前に、`macos/ci/prepare-test.sh <dir>` が、`target/debug/gasho-senju` から 2 つの .app を作って署名し（`APPLE_DEVELOPER_ID_P12` も `GASHO_SENJU_SIGNING_P12` も無いときは、その場で作った証明書で）、置き場を `GASHO_SENJU_MACOS_APP=…`・`GASHO_SENJU_MACOS_WINDOW=…` の行で出します（下の「更新の試験」の zip の置き場も出します）。この 2 つが無いときは試験を飛ばし、CI の `darwin-arm64` は `GASHO_SENJU_REQUIRE_MACOS=1` で、飛ばさずに落とします。

2 つの .app には、画面収録とアクセシビリティの許可が要ります。CI では、`macos/ci/grant-tcc.sh` が、試験の準備としてだけ、macOS の許可の記録（TCC.db）に書きます（GitHub の macOS のランナーで、`GITHUB_ACTIONS=true` のときだけ動く）。CI の `darwin-arm64` が、この準備をしてこの試験を流します。手元で流すのは、利用者が頼んだときと、GitHub Actions が使えないときだけです（上の「手元で確かめる」）。手元の Mac では、このスクリプトは使わず、人がシステム設定で 2 つの .app を許します。試験のあいだ（1 分ほど）は、マウスとキーボードに触れないでください。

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

### 更新の試験

Gasho からの更新（[docs/usage.md の「Gasho から更新する」](docs/usage.md#gasho-から更新する)）は、2 か所で試します。どちらも、Gasho サーバーと公開の場所は仮のもの（`testhub/` の `TestHub` と `Releases`）で、本物の公開の場所には何も頼みません。

- `core/src/hub/tests.rs` と `core/src/update/tests.rs` は、画面なしで、どの OS でも流れます。`status` の `update`、`update.result`、段階（`install`・`restart`）、SHA-256 が合わない・落とせない・起動しないときに何も置き換えないこと、同じか古いバージョンと途中の更新を断ること、動かし直す前に受けている命令に答えることを確かめます
- `senju/tests/update.rs` は、OS ごとの入れ方のまま、本物の gasho-senju を置き換えて動かし直す所までを確かめます。Linux は X11 の試験と同じ画面（`GASHO_SENJU_TEST_DISPLAY`）、Windows は `GASHO_SENJU_TEST_WINDOWS=1`、macOS は `macos/ci/prepare-test.sh` の出す `GASHO_SENJU_MACOS_APP`・`GASHO_SENJU_MACOS_NEWER`・`GASHO_SENJU_MACOS_NEWER_OTHER` があるときだけ動きます。CI の `test (linux-x64)`・`test (windows-x64)`・`darwin-arm64` が流します

新しいバージョンは、代わりのプログラム（`testhub/src/bin/gasho-senju-newer.rs`。`cargo build --all-targets` が `target/debug/` に作る）です。`version` に `gasho-senju 9.9.9` と答え、起動されると、引き継いだ登録で 9.9.9 として `hello` を送り、起動のされ方（引数）を知らせます。macOS では、`prepare-test.sh` がこれを `Gasho Senju.app` にして、試験のアプリと同じ証明書で署名した zip と、その場で作った別の証明書で署名した zip を作ります。別の証明書のものは、置き換えられないことを確かめるために使います。

## AEL

`.ael/` には、gasho-senju の設計を [AEL](https://ael.sh/docs/)（Agentic Engineering Language。[0xff-ai/ael](https://github.com/0xff-ai/ael) の v0.3.0）の KCL で書いています（[4rtofl/Gasho.Epic#1200](https://github.com/4rtofl/Gasho.Epic/issues/1200)）。主なコンポーネントとその持ち主のファイル（`impl.Bind` の `owns`）、禁じる依存（`forbids`）とその理由の Decision、守っている不変条件と、それを確かめる試験（`verified_by`）です。CI の `ael` の job が、`ael check` で、構文木からコードと突き合わせます。禁じた依存を破る `use` を足すと、理由の Decision を添えて落ちます。

- `.ael/system.k`：コンポーネントと持ち主、禁じる依存。`.ael/intent.k`：要求と不変条件、試験との結び。`.ael/reasoning.k`：Decision と Assumption。`.ael/kcl.mod`：AEL の KCL の package。`.ael/ael.pins`：結んだ記号と試験のハッシュ（`ael pin` が作る。手で書かない）
- ワークスペースの crate には、その crate のコンポーネントの子に、package 名で import されるときの外のコンポーネント（`core_crate` など）を置いています。AEL v0.3.0 が crate の名前をディレクトリ名から引くためです（`.ael/reasoning.k` の `crate_alias_components`）

### `.ael/` を変える PR

- `.ael/` の下を変える sub PR は、親の `bump:*` によらず、人のレビュー（CODEOWNERS の `*` の行の人の Approve）に回ります。決まりは [Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md) にあります
- CI の `ael` の job は、PR の `.ael/` の変更を受け入れた形（`ael check --allow-spec-edit`）で、コードと合わせて確かめます。受け入れるかを決めるのは、この job でなく、Epic の PR の人のレビューです
- コードを仕様に合わせられないときは、仕様を曲げて合わせません。`impl.Gap` か Decision に書き、PR の本文で知らせます

### エージェントが触る前に

エージェントは、コードや `.ael/` に触る前に、AEL のスキルの ael-understand（`.claude/skills/ael-understand/SKILL.md`・`.agents/skills/ael-understand/SKILL.md`）に従って、触るファイルの持ち主、禁じる依存、結んだ試験、関わる Decision を `.ael/*.k` で読みます。コードを変えるときは ael-code、`.ael/` を直すときは ael-edit、新しく書くときは ael-init に従います。4 つのスキルは、0xff-ai/ael の v0.3.0 の `skills/` を変えずに写したもので、Apache-2.0 です（`REUSE.toml`）。版を上げるときは、写し直します。

### 手元では `ael` を動かさない

手元の機械には `ael` を入れず、動かしません（入れるかは利用者が決めます）。スキルが `ael map`・`ael contract`・`ael check` を求めるところは、`.ael/*.k` を読み、CI の `ael` の job の結果で確かめます。落ちたら、次で読んで直します。

```sh
gh pr checks <PR の番号> -R 4rtofl/Gasho.Senju
gh run view <run の ID> -R 4rtofl/Gasho.Senju --log-failed
```

`ael` の job は、v0.3.0 のリリースの `ael-x86_64-unknown-linux-gnu.tar.gz` を落とし、リリースの `SHA256SUMS` と合うときだけ使います。合わなければ落ちます。版は `ci.yml` の `AEL_VERSION` の 1 か所です。PR では `ael check --allow-spec-edit --incremental --base HEAD^1 --strict` と `ael diff --base HEAD^1 --fail-on-breaking HEAD` を、main の push では `ael check --strict` を流します。PR で比べる相手の `HEAD^1` は、checkout したマージのコミットの 1 つめの親で、そのマージを作ったときの base です。CI を待つあいだに base が進んでも、比べる相手は変わりません（[4rtofl/Gasho.Epic#1456](https://github.com/4rtofl/Gasho.Epic/issues/1456)）。

### pin のファイルを受け取る

`code`・`verified_by` で結んだ記号や試験を変えると、`.ael/ael.pins` を作り直す必要があります（無い・古いと、`ael check --strict` が `pin/needs-update` か `drift/*` で落ちます）。pin のハッシュは `ael pin` でしか作れないので、`ael` の job が最後に（check が落ちても）`ael pin` を流し、作り直した `.ael/ael.pins` を Artifact `ael-pins` に上げます。

```sh
# .ael/ に直に落とすと、ael.pins があるとき file exists で落ちるので、一時のフォルダーに落とす
pins=$(mktemp -d)
gh run download <run の ID> -R 4rtofl/Gasho.Senju -n ael-pins -D "$pins"
git diff --no-index .ael/ael.pins "$pins/ael.pins"   # 結び先が意図どおりかを読む
cp "$pins/ael.pins" .ael/ael.pins
```

届いたものと手元の差分を読み、変わった記号と試験が、変えたつもりのものだけかを確かめてからコミットします。試験の中身を弱めて pin を合わせることはしません（ael-edit の「Verify and pin」）。

## リリース

リリースの決まり（Gasho.Epic の main の gitlink からだけ出すこと、版の系列）は [Gasho.Epic の CONTRIBUTING.md](https://github.com/4rtofl/Gasho.Epic/blob/main/CONTRIBUTING.md) に、動きの細かいところは [docs/release.md](docs/release.md)にあります。ここには、このリポジトリで要るものを書きます。

- タグ：`senju-v<版>`（例：`senju-v1.93.0`）。`scripts/release.ts` が gitlink のコミットに打ち、タグだけを push します。手で打たず、版も手で上げません
- 成果物：`gasho-senju-darwin-arm64.zip`（`Gasho Senju.app`）・`gasho-senju-linux-x64.tar.gz`（`gasho-senju`）・`gasho-senju-windows-x64.zip`（`gasho-senju.exe`）・`manifest.json`、それぞれの attestation
- 起動：4rtofl/Gasho.Epic の Worker（`infra/release-trigger`）が、15 分ごとに `release.yml` を `workflow_dispatch` で起動します。手でも起動できます
- Actions の secret（macOS の署名と公証。1 つでも無いと macOS の job が落ち、リリースは出ない。自分で署名したものは出さない）：`APPLE_DEVELOPER_ID_P12`・`APPLE_DEVELOPER_ID_PASSWORD`・`APPLE_TEAM_ID`・`APPLE_NOTARY_KEY`・`APPLE_NOTARY_KEY_ID`・`APPLE_NOTARY_ISSUER_ID`。中身は [docs/release.md の「macOS の署名と公証の secret」](docs/release.md#macos-の署名と公証の-secret)にあります
- Actions の変数：`SENJU_PRERELEASE`（`true` の間は pre-release として公開する）
- Windows のものは署名しません（Gasho.GPUI と同じ）
- linux-x64 は `ubuntu:22.04` のコンテナーで組み（glibc 2.35）、そこで SPA のヘッダーだけを差し替えます（`scripts/linux-deps.sh`）
  - なぜ：クレート libspa 0.10.1 が、Ubuntu 22.04 の SPA のヘッダー（PipeWire 0.3.48）に無いもの（`spa_meta_first`・`spa_meta_region_is_valid`、`spa_video_info_raw` の `flags`）を、feature で切らずに使い、組めないため。SPA はヘッダーだけなので、動かすときに要るもの（`libpipewire-0.3.so.0` 0.3.48 以降）は変わらない
  - どの版：Ubuntu 24.04（noble のリリースの pocket）の `libspa-0.2-dev` 1.0.5-1。deb の SHA-256 をスクリプトに書いて確かめる。`libpipewire` のライブラリとヘッダーは 22.04 の 0.3.48 のまま
  - いつ外せるか：libspa のクレートが 0.3.48 のヘッダーで組めるように直ったとき、またはリリースが Ubuntu 22.04 を外すとき（そのときは Ubuntu 24.04 か Debian 13 で、差し替えずに組む）。外すときは、`scripts/linux-deps.sh` と、`docs/release.md` とこのファイルの、この件の行を消す
  - 確かめ：`build.yml` の `run (linux-x64, <image>)` が、22.04 の素の libpipewire 0.3.48 と、PipeWire 1.x の Ubuntu 24.04・Debian 13 などで起動する。撮る所は CI では確かめられない（CI の Wayland の試験は、コンテナーで別に組んだものを使う）ので、リリースの形のものを Wayland のデスクトップで動かして確かめる

`release.yml` は main に入るまで手で流せないので、`release.yml`・`scripts/`・`macos/scripts/` を変えた PR では、試しとして流れます。3 つの OS で組んで詰め、本当のリリースと同じ確かめをして、Artifact `release` に置きます。権限は読むだけで、タグ・リリース・attestation を作らず、secret も使いません（`Gasho Senju.app` は使い捨ての証明書で署名し、公証しない）。リリースのスクリプトを変えたら、この試しが通ることを PR で確かめます。

```sh
gh run download <run> -R 4rtofl/Gasho.Senju -n release -D release   # 試しの成果物
```

## 著作権とライセンスの表示

全てのファイルに、[REUSE](https://reuse.software/) の形で著作権とライセンスを書きます。CI の `fmt` が `reuse lint` で確かめ、表示の無いファイルがあると落ちます。

- ファイルを足したら、先頭に表示を入れます: `pipx run reuse==6.3.0 annotate --copyright 4rtofl --year <今年> --license MPL-2.0 <ファイル>`
- コメントを書けないファイル（JSON・lock ファイルなど）は、`REUSE.toml` に書きます
- 第三者が作ったものを入れるときは、元の著作者とライセンスで書き、そのライセンスの本文を `LICENSES/` に置きます（`pipx run reuse==6.3.0 download <SPDX の ID>`）
