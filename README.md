# Gasho.Senju

[Gasho](https://github.com/4rtofl/Gasho.Epic) の gasho-senju です。GUI の機械に常駐して Gasho サーバー（gasho-hub）につながり、エージェントの求めに応じて、画面を撮り、マウスとキーボードの入力を送ります。Windows・macOS・Linux（X11 と Wayland）で動かします。

**作り始めたところです。** 設計と進め方は [4rtofl/Gasho.Epic#782](https://github.com/4rtofl/Gasho.Epic/issues/782) にあります。

## しくみ

- エージェントは、Gasho の MCP の道具（`gasho-daemon mcp` の `screen` の組）で、画面を撮り、押し、打ちます。呼び出しは、gasho-daemon から Gasho サーバーを通って gasho-senju に届きます
- 使ってよいかは Gasho が決めます。人は Gasho のアプリで、端末ごと・セッションごとに許します。Gasho サーバーも、許された命令だけを gasho-senju に渡します
- gasho-senju は手元には口を開けず、命令は Gasho サーバーからだけ受けます。止めるスイッチで、いつでも止められます
- OS の許可の問い（macOS の TCC、Windows の UAC、Wayland のポータルの同意など）は越えません。そこに来たら止まって、人を呼びます
