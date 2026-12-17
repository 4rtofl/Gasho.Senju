<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# Gasho.Senju

[Gasho](https://github.com/4rtofl/Gasho.Epic) の gasho-senju です。GUI の機械に常駐して Gasho サーバー（gasho-hub）につながり、エージェントの求めに応じて、画面を撮り、マウスとキーボードの入力を送ります。Windows・macOS・Linux（X11 と Wayland）で動かします。

**作り始めたところです。** 今は Linux（X11）で動きます。設計と進め方は [4rtofl/Gasho.Epic#782](https://github.com/4rtofl/Gasho.Epic/issues/782) にあります。

## しくみ

- エージェントは、Gasho の MCP の道具（`gasho-daemon mcp` の `screen` の組）で、画面を撮り、押し、打ちます。呼び出しは、gasho-daemon から Gasho サーバーを通って gasho-senju に届きます
- 使ってよいかは Gasho が決めます。人は Gasho のアプリで、端末ごと・セッションごとに許します。Gasho サーバーも、許された命令だけを gasho-senju に渡します
- gasho-senju は手元には口を開けず、命令は Gasho サーバーからだけ受けます。止めるスイッチで、いつでも止められます
- OS の許可の問い（macOS の TCC、Windows の UAC、Wayland のポータルの同意など）は越えません。そこに来たら止まって、人を呼びます

## 使い方（Linux・X11）

```sh
cargo build --release --locked
# Gasho の設定画面で作った登録のコードで、Gasho サーバーに登録する
target/release/gasho-senju register --server http://<Gasho サーバー>:7740 --code <コード>
# デスクトップの中で動かす（Ctrl+C で終わる）
target/release/gasho-senju run
```

- 登録は `~/.config/gasho/senju.json`（`GASHO_SENJU_CONFIG`）に、受けた命令と答えの記録は `~/.local/state/gasho/senju.jsonl`（`GASHO_SENJU_LOG`）に残します。記録に画像は残しません
- 人がマウスかキーボードに触れると、止まります。止めるキー（`Ctrl+Alt+Shift+S`。`--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。止まっているあいだ、命令はすべて断ります
- 主な画面の右上に、gasho-senju の印（小さな四角）を出します。緑は命令を待っている、青は命令をこなしている、赤は止まっている、橙は人の操作を待っている、灰色は Gasho サーバーにつながっていない、です（`--no-mark` で出さない）
- 日本語など、キーボードに無い字は、空いたキーに一時的に割り当てて、100 ms の間隔で打ちます

## 作り

- `core/`：どの OS でも同じところ。Gasho サーバーとのつなぎ（登録・WebSocket・つなぎ直し）、命令、止めるスイッチ、「人の操作が要る」の状態、座標の換算、画像、記録
- `x11/`：X11 の部品。RandR で画面を、GetImage で撮り、XTest で送り、XInput2 で人の入力を見分ける
- `senju/`：実行ファイル `gasho-senju`
- `testhub/`：試験のための仮の Gasho サーバー
