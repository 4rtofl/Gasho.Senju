<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# 開発

gasho-senju の設計と進め方は [4rtofl/Gasho.Epic#782](https://github.com/4rtofl/Gasho.Epic/issues/782) に、手元で確かめるコマンドと試験は [CONTRIBUTING.md](../CONTRIBUTING.md) にあります。

## 組み立て（ソースから）

リリースを使わずに、ソースから組むこともできます。

```sh
# Linux では、Wayland の部品のために、PipeWire の C ライブラリと clang が要る（Debian・Ubuntu なら）
sudo apt-get install libpipewire-0.3-dev clang libclang-dev
cargo build --release --locked
target/release/gasho-senju version
```

macOS では、できた `target/release/gasho-senju` を `.app` にして署名してから使います（下の「[組み立てと署名](#組み立てと署名)」）。

### 組み立てと署名

macOS で、手元で組んで試すときの手順です。リリースでは、`scripts/native.ts` が同じことをします（「[リリース](release.md#リリース)」）。

```sh
cargo build --release --locked
macos/scripts/bundle.sh target/release/gasho-senju dist          # dist/Gasho Senju.app
macos/scripts/sign.sh "dist/Gasho Senju.app"                      # Developer ID で署名する（下）
macos/scripts/notarize.sh "dist/Gasho Senju.app" dist/gasho-senju-macos.zip   # 公証し、staple する
```

- `sign.sh` は、`APPLE_DEVELOPER_ID_P12`（Developer ID Application の証明書と秘密鍵の .p12 を base64 にしたもの）と `APPLE_DEVELOPER_ID_PASSWORD`（そのパスワード）があれば Developer ID で、hardened runtime と時刻印を付けて署名します。`APPLE_TEAM_ID` があれば、署名のチームがそれであることも確かめます。無いときは、`GASHO_SENJU_SIGNING_P12`・`GASHO_SENJU_SIGNING_PASSWORD`（`macos/scripts/sign.sh key <dir>` で作る、自分で署名した証明書）で署名します。この署名は、その証明書でだけ許可が残り、Gatekeeper は通りません（試すとき用）
- `notarize.sh` は、`APPLE_NOTARY_KEY`（App Store Connect API の鍵 .p8 の中身）・`APPLE_NOTARY_KEY_ID`・`APPLE_NOTARY_ISSUER_ID` で `notarytool` に出し、受けた公証を `stapler` で .app に付けます。`APPLE_NOTARY_KEY` が無いときは、何もせずに終わります

## 作り

- `core/`：どの OS でも同じところ。Gasho サーバーとのつなぎ（登録・WebSocket・つなぎ直し）、命令、止めるスイッチ、「人の操作が要る」の状態、座標の換算、画像、記録
- `core/src/runlog.rs`：実行ログの口。標準エラー出力に書くことは、どの crate でも `log_info!`・`log_warn!`・`log_error!` を通す（`eprintln!` は、登録のウィンドウの別のプロセスだけ）。ファイルに残すことは、Gasho.Daemon の `gasho-log`（`Cargo.toml` の `rev`）がする
- `core/src/logs.rs`：実行ログを読んで、Gasho サーバーの頼み（`log.get`）に `log.page` で答える。読むのは別のスレッドで、フォルダーは `runlog.rs` が決めたものだけ。読むスレッドとコマンド `gasho-senju logs` の中身は `gasho-log` にある
- `x11/`：X11 の部品。RandR で画面を、GetImage で撮り、XTest で送り、XInput2 で人の入力を見分ける
- `wayland/`：Wayland の部品。xdg-desktop-portal の RemoteDesktop と ScreenCast（D-Bus。ashpd）で同意を得て入力を送り、PipeWire で撮り、日本語は wl_data_device のクリップボードから貼る。画面の構成が変わったことは、映像の終わりと wl_output・xdg_output で知る。止めるキーは GlobalShortcuts のポータルに頼み、ポータルが起動し直したこと（D-Bus の名前の持ち主が替わったこと）を知ると頼み直し、落ちたまま戻らなければ起動させる。`wayland/src/hyprland/` に Hyprland 向けのネイティブ Wayland プロトコル実装（screencopy・virtual pointer・virtual keyboard・data-control）を置く。`wayland/tests/` に、試験の画面（コンテナーの中の GNOME と KDE）と、仮のコンポジターや仮のポータルを相手にする、クリップボード・止めるキー・画面の構成の試験
- `windows/`：Windows の部品。DXGI Desktop Duplication で撮り、SendInput で送り、低レベルのフックで人の入力を見分ける。止めるキーはホットキー、印は通知領域のアイコンで、そのメニューで設定を変える（`app.rs`・`settings.rs`・`stop_key.rs`）。登録のウィンドウ（`register.rs`・`theme.rs`）は、egpui と gpui で描く。この 2 つは Windows のものにだけ入り（`scripts/dependencies.test.ts` が確かめる）、exe のマニフェスト（Per-Monitor DPI v2・asInvoker・Common Controls 6）も gpui が埋め込む
- `macos/`：macOS の部品。ScreenCaptureKit で撮り、CGEventPost で送り、event tap で人の入力と止めるキーを見分ける。印はメニューバー。`macos/scripts/` に .app の組み立て・署名・公証、`macos/ci/` に CI の試験の準備
- `senju/`：実行ファイル `gasho-senju`
- `testhub/`：試験のための仮の Gasho サーバー
- `scripts/`：リリースの組み立て・詰め・公開（Node.js）

## 部品の境界

crate のあいだの依存は、次の向きに保ちます。機械では確かめていないので、レビューで見ます。

- **`core/` は、デスクトップの部品（`x11/`・`wayland/`・`windows/`・`macos/`）を使わない**：部品は `core/` の `Platform` の trait を実装するだけにし、どの部品を使うかは `senju/` が選んで渡します。止めるスイッチ、「人の操作が要る」の状態、座標の換算、記録を 1 か所に置くと、デスクトップを足しても、断る・止まるの決まりが揃います。デスクトップごとにリポジトリを分けないのも、Gasho サーバーとのつなぎと止めるスイッチを、それぞれに写さないためです
- **Gasho サーバーにつなぐのは `core/` だけにする**：WebSocket（`tokio-tungstenite`）と HTTP（`ureq`）の crate を、部品と `senju/` では使いません。命令の入口が 1 つなら、止めるスイッチと「人の操作が要る」の状態を確かめずに命令をする道ができません。部品は、protocol の型を `gasho_senju_core::protocol` から読みます
- **手元に口を開けない**：命令は、登録した Gasho サーバーへ外向きにつないだ口からだけ受けます。`TcpListener` などで待ち受けないことを確かめる試験はありません
- **`testhub/` は試験だけが使う**：`Cargo.toml` では `dev-dependencies` にだけ置きます。仮の Gasho サーバーは、登録の答えを試験の都合で返すので、本体から使えると、本物の確かめを通らない登録や命令が入り得ます
- **protocol の型は、このリポジトリに写さない**：`Cargo.toml` の `gasho-protocol` の `rev` で取ります。写すと、Gasho サーバー・gasho-daemon・gasho-senju で形がずれ、命令や答えが読めなくなります

部品が OS の許可の問いやロック画面を越えないこと（[使い方](usage.md)）のうち、macOS の TCC と、Windows の UAC・ロック画面は、CI では確かめきれないので、実機で確かめます。
