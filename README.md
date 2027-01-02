<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

<p align="center">
  <a href="https://gasho.app">
    <img src="./assets/readme/logo.svg" width="76" height="76" alt="Gasho ロゴ" />
  </a>
</p>

<h1 align="center">Gasho Senju</h1>

<p align="center">
  <strong>AI エージェントがパソコンの画面を見て、マウスとキーボードを操作できるようにする常駐アプリ（Beta）</strong>
</p>

<p align="center">
  <a href="https://github.com/4rtofl/Gasho.Senju/releases"><img src="https://img.shields.io/github/v/release/4rtofl/Gasho.Senju?label=beta&color=08C" alt="最新リリース" /></a>
  <img src="https://img.shields.io/badge/license-MPL--2.0-08C" alt="License: MPL-2.0" />
  <img src="https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-4493F8" alt="対応 OS: macOS, Windows, Linux" />
  <a href="https://github.com/4rtofl/Gasho.Senju"><img src="https://img.shields.io/github/stars/4rtofl/Gasho.Senju?style=flat&label=%E2%98%85&color=08C" alt="GitHub stars" /></a>
</p>

<p align="center">
  <sub><strong>日本語</strong> · <a href="./README.en.md">English</a></sub>
</p>

<p align="center">
  <a href="#インストール"><strong>ダウンロード</strong></a> ·
  <a href="https://gasho.app/docs/screen/">ドキュメント</a> ·
  <a href="https://gasho.app">公式サイト</a> ·
  <a href="https://github.com/4rtofl/Gasho.Epic/issues">Issues</a>
</p>

<p align="center">
  <a href="https://gasho.app/screen/">
    <img src="./assets/readme/hero-ja.webp" width="100%" alt="エージェントがログイン画面を撮影し、ボタンをクリックしてエラー表示を確認する流れのイメージ図" />
  </a>
</p>

**Gasho Senju**（`gasho-senju`）は、[Gasho](https://github.com/4rtofl/Gasho.GPUI) から起動した AI エージェントに、パソコンの画面を見せて操作させるためのプログラムです。操作させたいパソコンにインストールすると、エージェントがスクリーンショットを撮り、クリックや文字の入力をしながら、開発中のアプリの動作を確認できます。

> [!NOTE]
> Gasho Senju は **Beta** 機能です。使うには Gasho の設定で「Beta を有効にする」をオンにし、「Beta 機能」の「Senju で画面を見て操作する」がオンになっていることを確認します。

## 主な特徴

- **macOS・Windows・Linux の画面を操作できる。** Linux は X11 のほか、Wayland の GNOME・KDE Plasma・Hyprland に対応しています。日本語も入力できます。
- **使わせる範囲を自分で決められる。** Gasho のアプリで、端末ごと・セッションごとに許可します。許可していない操作は Gasho サーバーが止めるため、操作先のパソコンには届きません。
- **操作先のパソコンで止められる。** 停止キー（既定は `Ctrl+Alt+Shift+S`、macOS は `Control+Option+Shift+S`）を押すと、もう一度押すまでエージェントの操作をすべて断ります。macOS・Windows・X11 では、人がマウスやキーボードに触れたときも止まります。
- **OS の確認画面には人が答える。** macOS の画面収録の許可や Windows の UAC、画面のロックなどに来ると操作を断り、人を待ちます。Wayland の GNOME と KDE Plasma では、初回の起動時に、画面の共有と操作に同意するかをデスクトップが尋ねます。
- **操作の記録が手元に残る。** 受けた命令と結果を、操作先のパソコンの `senju.jsonl` に書きます。スクリーンショットの画像と、入力した文は残しません。

> [!IMPORTANT]
> 撮影されるのは画面全体で、画像は AI サービスに送信されます。入力した文は `senju.jsonl` に文字数だけが残りますが、キーを 1 つずつ押す操作は、押したキーが残ります。見せたくないものは閉じ、動作確認にはテスト用のパスワードを使ってください。保存先と、記録を残さない方法は[画面操作のドキュメント](https://gasho.app/docs/screen/)にあります。

Wayland では、停止キーを使えるかどうかがデスクトップによって変わります。Hyprland には初回の同意画面が無く、停止キーは先に Hyprland の設定で割り当てます。詳しくは[環境ごとの違い](./docs/usage.md#linux)を参照してください。

## 仕組み

```mermaid
flowchart LR
  agent["AI エージェント"] --> daemon["gasho-daemon"]
  daemon --> hub["Gasho サーバー<br/>（gasho-hub）"]
  hub -->|"許可された操作だけ"| senju["gasho-senju<br/>（操作先のパソコン）"]
  senju --> screen["画面・マウス・キーボード"]
```

`gasho-senju` は自分から Gasho サーバーに接続し、命令もそこからだけ受けます。操作先のパソコンで、外からの接続を待ち受けることはありません。

## インストール

先に [Gasho サーバーと gasho-daemon](https://gasho.app/docs/) を用意し、Gasho のアプリの「端末」画面にある「＋」から登録コードを発行します。

### macOS / Linux

操作させたいパソコンのターミナルで実行します。インストールと登録が済み、次のログインからは自動で起動します。

```sh
curl -fsSL https://gasho.4rtofl.org/senju/install.sh |
  sh -s -- --server http://<Gasho サーバー>:7742 --code <登録コード>
```

- **macOS：** 初めて開いたときに、画面収録とアクセシビリティを許可します。そのあとメニューバーの印から Gasho Senju を終了し、もう一度開きます。
- **Linux：** 先に PipeWire のライブラリを入れます。パッケージ名は[ディストリビューションごとの表](./docs/usage.md#linux)にあります。Hyprland でログイン時に起動するには、`hyprland.conf` への追記が必要です。

`http://` の通信は暗号化されません。同じマシン・Tailscale・信頼できるネットワークの外では、`https://` の URL を使ってください。

### Windows

1. 下の表の zip をダウンロードして展開し、`gasho-senju.exe` を開きます。管理者としては実行しません。
2. 表示されたウィンドウに、Gasho サーバーの URL と登録コードを入力します。

登録が終わると、通知領域に常駐します。コード署名をしていないため、SmartScreen の警告が出ることがあります。対処は[Windows の手順](./docs/usage.md#windows)にあります。

### ファイルを直接ダウンロードする

最新のビルドは [GitHub Releases](https://github.com/4rtofl/Gasho.Senju/releases/latest) から取得できます。

| OS | ダウンロード | 備考 |
| --- | --- | --- |
| **macOS**（Apple シリコン） | [`gasho-senju-darwin-arm64.zip`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-darwin-arm64.zip) | macOS 14 以降。署名・Apple 公証済み |
| **Windows**（x64） | [`gasho-senju-windows-x64.zip`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-windows-x64.zip) | Windows 10（1703 以降）・11 |
| **Linux**（x86_64） | [`gasho-senju-linux-x64.tar.gz`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-linux-x64.tar.gz) | glibc 2.35 以降。Ubuntu 22.04 / Debian 12 以降など |

手動での登録と起動の手順は [docs/usage.md](./docs/usage.md#入れ方) にあります。

## ドキュメント

- [画面操作（Beta）](https://gasho.app/docs/screen/)：許可の設定、停止キー、記録の保存先
- [OS・環境ごとの詳しい使い方](./docs/usage.md)：[macOS](./docs/usage.md#使い方macos)・[Windows](./docs/usage.md#使い方windows)・[X11](./docs/usage.md#使い方linuxx11)・[Wayland](./docs/usage.md#使い方linuxwayland)・[Hyprland](./docs/usage.md#使い方linuxhyprland)
- [Gasho のクイックスタート](https://gasho.app/docs/)
- [よくある質問](https://gasho.app/faq/) / [トラブルシューティング](https://gasho.app/docs/troubleshooting/)

## 開発・コントリビュート

Issue の管理と、Gasho の全リポジトリに共通の決まりは [4rtofl/Gasho.Epic](https://github.com/4rtofl/Gasho.Epic) にあります。

- 貢献のルール・CI チェック：[CONTRIBUTING.md](./CONTRIBUTING.md)
- ソースからのビルド・コードの構成：[docs/development.md](./docs/development.md)
- リリース・署名・公証の運用：[docs/release.md](./docs/release.md)

## ライセンス

[Mozilla Public License 2.0 (MPL-2.0)](./LICENSE) で公開しています。ロゴなど、ほかのライセンスのファイルは [`REUSE.toml`](./REUSE.toml) に、ライセンスの本文は [`LICENSES/`](./LICENSES/) にあります。
