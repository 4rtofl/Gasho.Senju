<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# Gasho.Senju

[Gasho](https://github.com/4rtofl/Gasho.Epic) の gasho-senju です。GUI の機械に常駐して Gasho サーバー（gasho-hub）につながり、エージェントの求めに応じて、画面を撮り、マウスとキーボードの入力を送ります。Windows・macOS・Linux（X11 と Wayland）で動かします。

**作り始めたところです。** 今は Linux（X11 と Wayland）・Windows・macOS で動きます。設計と進め方は [4rtofl/Gasho.Epic#782](https://github.com/4rtofl/Gasho.Epic/issues/782) にあります。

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

## 使い方（Linux・Wayland）

GNOME 45 以降（mutter と xdg-desktop-portal-gnome）と、KDE Plasma 6.1 以降（kwin と xdg-desktop-portal-kde）で動きます。画面は xdg-desktop-portal の ScreenCast と PipeWire で撮り、入力は RemoteDesktop のポータルで送ります。wlroots の系統（Sway など）は、RemoteDesktop のポータルが無いので対象外です（起動すると、理由を出して終わります）。

```sh
# 組み立てには、PipeWire の C ライブラリと clang が要る（Debian・Ubuntu なら）
sudo apt-get install libpipewire-0.3-dev clang libclang-dev
cargo build --release --locked
target/release/gasho-senju register --server http://<Gasho サーバー>:7740 --code <コード>
# デスクトップのセッションの中で動かす（Ctrl+C で終わる）
target/release/gasho-senju run
```

- X11 と Wayland は、起動したセッションで決まります。`XDG_SESSION_TYPE` が `wayland` で `WAYLAND_DISPLAY` があれば Wayland、`x11` で `DISPLAY` があれば X11 です。`XDG_SESSION_TYPE` が無いとき（それを持たないシェルから起動したとき）は、`WAYLAND_DISPLAY` があれば Wayland、無くて `DISPLAY` があれば X11 です。`--desktop x11|wayland` か `--display` で、ほかを選べます。Wayland のセッションの `DISPLAY`（Xwayland）を X11 で使うと、Xwayland の窓しか見えず、押せません
- 起動すると、`~/.local/share/applications/local.gasho.senju.desktop`（`$XDG_DATA_HOME`）を置き、ポータルにアプリの ID `local.gasho.senju` で名乗ります。デスクトップの問いと、共有中の表示には、この名前（Gasho Senju）が出ます
- 登録と記録の置き場は、X11 と同じです。ほかに、デスクトップの同意の restore token を `~/.local/state/gasho/senju-wayland.token`（`$XDG_STATE_HOME`）に残します（その人だけが読める）

### Wayland の同意と、gasho-senju が越えないもの

- 初めて起動すると、デスクトップが、gasho-senju に画面を見せて入力させてよいかを人に聞きます（GNOME は「リモートデスクトップ」の、KDE は「リモート コントロール」の問いの窓）。人が答えるまで、gasho-senju は「人の操作が要る」として命令を断り、人を呼びます（`needsHuman`）。gasho-senju は、この問いを越えません
- 人が許すと、gasho-senju は restore token を残し、次の起動からは聞かれずに戻ります（ポータルの `persist_mode` 2：人が取り消すまで）。もう一度聞かせるときは、token のファイルを消して起動し直します
- 人が断ると、命令を断ったままになります。許すときは、人が gasho-senju を起動し直して、問いに答えます
- 画面がロックされているあいだも、「人の操作が要る」として命令を断ります
- 止めるキー（`Ctrl+Alt+Shift+S`。`--stop-key` で変えられる）は、デスクトップの GlobalShortcuts のポータルに頼みます（GNOME 48 以降と KDE Plasma 6）。押すと止まり、止まっているあいだ命令をすべて断り、もう一度押すとまた動きます。初めて頼むとき、デスクトップがその組み合わせを使わせてよいかを人に聞きます（GNOME は GNOME 設定の窓、KDE はシステム設定のショートカットの画面）。人は、ほかの組み合わせを選べます。そのときは、選ばれた組み合わせが止めるキーになり、gasho-senju はそれを記録に書きます（`the stop key is ...`）。次からは、デスクトップが覚えた組み合わせを使います
- GlobalShortcuts のポータルが無いデスクトップ（GNOME 45〜47、古いポータル）や、人が組み合わせを断ったときは、止めるキーはありません。その理由を記録に書き、かわりに、次の「共有を止める」で止めます
- GNOME 48.0 の xdg-desktop-portal-gnome は、組み合わせを結べたときにも「失敗」と答えることがあります（上流の 27511907 で直りました）。そのときは、結ばれた組み合わせをポータルに問い直して使います
- デスクトップは、共有中であることを出します（GNOME は上のバーの印、KDE は通知）。人がそこで共有を止めると、gasho-senju は止まり、起動し直すまで、命令をすべて断ります
- 撮る絵には、矢印（ポインター）を入れないよう、ポータルに頼みます（ScreenCast の cursor mode を Hidden）。ただ、KDE は、頼んでも絵に矢印が入ることがあります。試験の画面（kwin の仮の出力）では入りました。そのときは、エージェントの見る絵に、矢印の形が写ります（X11 の絵には入りません）
- Wayland には、ほかのプログラムが全体の入力を見る仕組みがありません。そのため、人がマウスやキーボードに触れたら止まる働きはありません。印も出しません

### Wayland で日本語を打つ

ASCII の字（と改行・タブ）は、キーとして送ります。日本語など、キーボードに無い字を含む文は、クリップボードに置いて `Ctrl+V` で貼り、貼ったあとで、元のクリップボードの中身（すべての型）に戻します。キーとして送らないのは、GNOME の RemoteDesktop が、キーボードの配列に無い字（Unicode の keysym）をまだ送れないからです。

- クリップボードには、Wayland の wl_data_device で置きます。Wayland では、フォーカスのある窓しかクリップボードを変えられないので、置くときと戻すときに一瞬だけ、1×1 の透明な窓を出してフォーカスを取ります（`wl-copy` と同じ形）。そのあと、フォーカスは前の窓に戻ります
- ポータルの Clipboard（RemoteDesktop の上のクリップボード）は使いません。KDE Plasma 6.3 には、まだ無いからです
- `Ctrl+V` で貼れない所（`Ctrl+Shift+V` で貼る端末など）には、日本語を打てません

## 使い方（Windows）

Windows 10 1703 以降・Windows 11 で動きます。サービスにはせず、人がログオンしたセッションのプロセスとして動かします（入力はそのセッションの画面に届き、人がトレイの印を見て止めるキーを押せるように）。

```powershell
cargo build --release --locked
# Gasho の設定画面で作った登録のコードで、Gasho サーバーに登録する
target\release\gasho-senju.exe register --server http://<Gasho サーバー>:7740 --code <コード>
# ログオンしたまま動かす（Ctrl+C か、トレイの印の右クリックの「gasho-senju を終わる」で終わる）
target\release\gasho-senju.exe run
```

- ログオンのたびに動かすには、タスク スケジューラに、ログオン時に普通の権限で動くタスクとして登録します（`/rl limited`。管理者として動かさない）。gasho-senju は、管理者として（UAC で昇格して）起動されると、動かずに終わります

  ```powershell
  schtasks /create /tn gasho-senju /sc onlogon /rl limited /tr "\"C:\path\to\gasho-senju.exe\" run"
  ```

- 登録は `%APPDATA%\gasho\senju.json`（`GASHO_SENJU_CONFIG`）に、記録は `%LOCALAPPDATA%\gasho\senju.jsonl`（`GASHO_SENJU_LOG`）に残します。どちらも、その人のプロファイルの中なので、その人と管理者とシステムのほかは読めません
- 人がマウスかキーボードに触れると、止まります。止めるキー（`Ctrl+Alt+Shift+S`。`--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。止めるキーは、どの窓にも届きません。止まっているあいだ、命令はすべて断ります
- 通知領域（トレイ）に、gasho-senju の印（小さな四角）を出します。色は X11 の印と同じで、緑は命令を待っている、青は命令をこなしている、赤は止まっている、橙は人の操作を待っている、灰色は Gasho サーバーにつながっていない、です。印にポインターを載せると、今の状態を文で出します（`--no-mark` で出さない）。Windows 11 では、新しい印は「隠れているインジケーター」に入るので、設定の「個人用設定」→「タスク バー」→「その他のシステム トレイ アイコン」で gasho-senju をオンにすると、いつも見えます
- 画面は DXGI Desktop Duplication で撮り、入力は SendInput で送ります。字は KEYEVENTF_UNICODE で送るので、キーボードの配列や IME の状態によらず、日本語もそのまま打てます
- 画面ごとの拡大率（125 % など）があっても、gasho-senju は Per-Monitor DPI Aware v2 で動くので、座標は画面の画素のままです。拡大率は `SenjuScreen.scale` で知らせます

### Windows の許可と、gasho-senju が越えないもの

Windows には、macOS の画面収録のような許可の問いはありません。そのかわり、次のところに来ると、gasho-senju は「人の操作が要る」として止まり、命令を断って、人を呼びます（`needsHuman`）。人が済ませると、次の命令からまた通ります。

- ロック画面（`Win+L`、スクリーン セーバーのあとのロック）と、リモート デスクトップが切れたとき
- UAC の確認と Ctrl+Alt+Del の画面（安全なデスクトップ）
- 管理者の権限で動く窓（gasho-senju より高い整合性レベルのプロセスの窓）が前にあるとき、または押す所にあるとき。Windows も、この窓への入力を通しません（UIPI）。gasho-senju は uiAccess を使わず、この窓を操作しません

## 使い方（macOS）

macOS 14 以降で動きます（画面は ScreenCaptureKit で撮る）。`Gasho Senju.app` という .app にし、識別子 `org.4rtofl.gasho-senju` で署名します。リリースのものは Developer ID で署名し、Apple の公証を受けます（[4rtofl/Gasho.Senju#5](https://github.com/4rtofl/Gasho.Senju/issues/5)）。

### 入れ方

1. `Gasho Senju.app` を `/Applications` に置きます。版を上げるときも、同じ場所に置き換えます
2. ターミナルで、Gasho の設定画面で作った登録のコードで、Gasho サーバーに登録します（登録には許可は要りません）

   ```sh
   "/Applications/Gasho Senju.app/Contents/MacOS/gasho-senju" register --server http://<Gasho サーバー>:7740 --code <コード>
   ```

3. Finder で `Gasho Senju.app` を開くか、`open -a "Gasho Senju"` で起動します。オプションを渡すときは `open -a "Gasho Senju" --args run --stop-key ctrl+alt+shift+g` のようにします。ログインのたびに動かすには、システム設定の「一般」→「ログイン項目と機能拡張」の「ログイン時に開く」に `Gasho Senju` を足します
4. 初めて起動すると、macOS が画面収録とアクセシビリティの許可を聞きます。下の「macOS の許可」のとおりに許し、gasho-senju を終わらせて（メニューバーの印 →「gasho-senju を終わる」）、もう一度開きます

**gasho-daemon からも、ターミナルからも起動しないでください。** macOS は、画面収録とアクセシビリティの許可を、起動した側のプログラム（責任のあるプロセス）に与えます。gasho-daemon から起動すると、許可は gasho-daemon に付き、gasho-daemon が起動するエージェントのすべてが、Gasho の許可を通らずに画面を撮り、入力を送れるようになります。そのため gasho-senju は、LaunchServices（Finder・`open`・ログイン項目）から開かれたとき（親が launchd のとき）だけ動き、それ以外の起動では、理由を出して終わります。

- 登録は `~/.config/gasho/senju.json`（`GASHO_SENJU_CONFIG`）に、記録は `~/.local/state/gasho/senju.jsonl`（`GASHO_SENJU_LOG`）に残します
- 人がマウスかキーボードに触れると、止まります。止めるキー（`⌃⌥⇧S`、つまり Control+Option+Shift+S。`--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。止めるキーは、どのアプリにも届きません。止まっているあいだ、命令はすべて断ります
- メニューバーに、gasho-senju の印を出します。🟢 は命令を待っている、🔵 は命令をこなしている、🔴 は止まっている、🟠 は人の操作を待っている、⚪ は Gasho サーバーにつながっていない、です。印を押すと、今の状態と止めるキーが出て、「gasho-senju を終わる」で終われます（`--no-mark` で出さない）。Dock には出ません
- 入力は CGEventPost で送ります。字は Unicode のまま送る（CGEventKeyboardSetUnicodeString）ので、日本語もそのまま打てます。日本語の入力ソース（かな入力など）が選ばれていると、字が入力ソースを通って変わることがあるので、「ABC」などの英字の入力ソースにしておきます
- 座標は、画面の「ポイント」（Retina では画素の半分）で送り、スクリーンショットは画面の画素で撮ってから小さくします。拡大率は `SenjuScreen.scale` で知らせます

### macOS の許可

gasho-senju は、システム設定の「プライバシーとセキュリティ」で、次の 2 つを許されて動きます。どちらも、人が許します。gasho-senju は許可の問いを越えません。

- **画面収録**：画面を撮る。許したあとは、gasho-senju を開き直します
- **アクセシビリティ**：入力を送り、人の入力と止めるキーを見分ける（event tap）

次のところに来ると、gasho-senju は「人の操作が要る」として止まり、命令を断って、メニューバーの印を 🟠 にし、人を呼びます（`needsHuman`）。人が済ませると、次の命令からまた通ります。

- 画面収録かアクセシビリティの許可が無いとき
- 画面がロックされているとき、ログイン画面やほかの人の画面に切り替わっているとき
- macOS の問いの窓が出ているとき：許可やパスワードの問い、macOS 27.3 の System & App Protection Override で「Ask First」にしたアプリの問い、macOS 15 以降の画面収録の定期的な確かめ（画面への直接のアクセスを続けて許すかの問い）など

画面収録の定期的な確かめは、Apple の `com.apple.developer.persistent-content-capture`（申請して許されたアプリだけが使える）で止められますが、gasho-senju はまだ使っていません。確かめが出たら、人が「許可」を押すまで、gasho-senju は止まります。

版を上げても、許可はそのまま残ります。macOS は、許可を、アプリの識別子と署名の designated requirement で覚えるからです。Developer ID の署名の designated requirement は、識別子と Apple の開発者のチーム（Team ID）で決まり、証明書を作り直しても変わりません（`macos/scripts/sign.sh`）。

### 組み立てと署名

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
- `x11/`：X11 の部品。RandR で画面を、GetImage で撮り、XTest で送り、XInput2 で人の入力を見分ける
- `wayland/`：Wayland の部品。xdg-desktop-portal の RemoteDesktop と ScreenCast（D-Bus。ashpd）で同意を得て入力を送り、PipeWire で撮り、日本語は wl_data_device のクリップボードから貼る。止めるキーは GlobalShortcuts のポータルに頼む。`wayland/tests/` に試験の画面（コンテナーの中の GNOME と KDE）
- `windows/`：Windows の部品。DXGI Desktop Duplication で撮り、SendInput で送り、低レベルのフックで人の入力を見分ける。止めるキーはホットキー、印は通知領域のアイコン
- `macos/`：macOS の部品。ScreenCaptureKit で撮り、CGEventPost で送り、event tap で人の入力と止めるキーを見分ける。印はメニューバー。`macos/scripts/` に .app の組み立て・署名・公証、`macos/ci/` に CI の試験の準備
- `senju/`：実行ファイル `gasho-senju`
- `testhub/`：試験のための仮の Gasho サーバー
