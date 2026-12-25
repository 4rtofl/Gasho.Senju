<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

# Gasho.Senju

[Gasho](https://github.com/4rtofl/Gasho.Epic) の gasho-senju です。GUI の機械に常駐して Gasho サーバー（gasho-hub）につながり、エージェントの求めに応じて、画面を撮り、マウスとキーボードの入力を送ります。Windows・macOS・Linux（X11 と Wayland）で動かします。

**作り始めたところです。** 今は Linux（X11 と Wayland）・Windows・macOS で動きます。設計と進め方は [4rtofl/Gasho.Epic#782](https://github.com/4rtofl/Gasho.Epic/issues/782) にあります。入れ方は下の「[入れ方](#入れ方)」に、配り方は「[リリース](#リリース)」にあります。

## しくみ

- エージェントは、Gasho の MCP の道具（`gasho-daemon mcp` の `screen` の組）で、画面を撮り、押し、打ちます。呼び出しは、gasho-daemon から Gasho サーバーを通って gasho-senju に届きます
- 使ってよいかは Gasho が決めます。人は Gasho のアプリで、端末ごと・セッションごとに許します。Gasho サーバーも、許された命令だけを gasho-senju に渡します
- gasho-senju は手元には口を開けず、命令は Gasho サーバーからだけ受けます。止めるスイッチで、いつでも止められます
- OS の許可の問い（macOS の TCC、Windows の UAC、Wayland のポータルの同意など）は越えません。そこに来たら止まって、人を呼びます

## 入れ方

macOS と Linux では、下の「[install.sh で入れる](#installsh-で入れるmacoslinux)」の 1 行で、置く・登録する・常駐させるまでを済ませられます。手で入れるときは、[GitHub Releases](https://github.com/4rtofl/Gasho.Senju/releases) か `https://gasho.4rtofl.org/senju/<版>/<ファイル>`（[infra/install](infra/install/README.md) の Worker。最新の版は `https://gasho.4rtofl.org/senju/latest.json` の `version`）から、機械の OS のものを取ってきます。

| OS | ファイル | 中身 |
|---|---|---|
| macOS 14 以降（Apple シリコン） | `gasho-senju-darwin-arm64.zip` | `Gasho Senju.app`（Developer ID で署名し、Apple の公証を受けたもの） |
| Linux（x86_64。glibc 2.35 以降） | `gasho-senju-linux-x64.tar.gz` | `gasho-senju` |
| Windows 10 1703 以降・11（x64） | `gasho-senju-windows-x64.zip` | `gasho-senju.exe` |

`manifest.json` に、ファイルごとの SHA-256 と大きさがあります。どのファイルも、GitHub Actions で組んだことを `gh attestation verify <ファイル> -R 4rtofl/Gasho.Senju` で確かめられます。

### 使う前に：Gasho の側

1. **Beta 機能 `senju` を On にします。** gasho-senju は Beta 機能「Senju で画面を見て操作する」（ID `senju`）で、Gasho サーバーは、チャネルが Beta で、この機能が On のときだけ、gasho-senju の接続を受けます。Gasho の設定の「Beta を有効にする」を On にし、サイドバーの「Beta 機能」で「Senju で画面を見て操作する」が On になっていることを確かめます（既定で On）。Off のときや Stable のときは、登録も接続も断られ、画面の道具も出ません
2. **登録のコードを作ります。** Gasho の「端末」の画面の「＋」（「端末を登録」）で、コードを発行します。下の install.sh と `gasho-senju register` は、`--code <コード>` のほかに、環境変数 `GASHO_SENJU_CODE` でもコードを受けます（両方あるときは `--code` を使う）

### Gasho サーバーの URL

登録には、Gasho サーバーの URL を渡します。

- `http://` の通信は暗号化されません。`http://` は、同じ機械（`localhost`・`127.0.0.1`・`[::1]`）、Tailscale の住所（`100.64.0.0/10`・`fd7a:115c:a1e0::/48`・`*.ts.net`）、信頼できる網の中だけで使います
- 外へ持ち出す機械は、Gasho サーバーの Tailscale の住所か、HTTPS の中継の `https://` の URL で登録します
- 同じ機械と Tailscale のほかの `http://` では、`gasho-senju register` と起動のたびに、注意を標準エラー出力に出します。起動のときの注意は、記録（`senju.jsonl`）にも `plain http` として残します。注意が出ても登録は通り、前からある登録もそのままつながります

つながらないとき、gasho-senju は、登録した URL の `/.well-known/gasho-hub` に、Gasho サーバーの今の URL を聞きます。自動で登録を替えるのは、gasho-daemon と同じく、同じホストの中（ポートの変更）と、`http://` から `https://` への変更だけです。転送（リダイレクト）も、同じ決まりで追います。

ほかのホスト、`https://` から `http://`、利用者名の入った URL には、自動では付いていきません。登録はそのままにして、登録し直しの案内を標準エラー出力と記録（`not followed`）に出します。Gasho サーバーを移したときは、新しい URL で登録し直します（`gasho-senju register`。Windows では、通知領域のメニューの「登録し直す...」でもできます）。

### install.sh で入れる（macOS・Linux）

上の「使う前に：Gasho の側」で作ったコードを渡して、GUI の機械のターミナルで流します。

```sh
curl -fsSL https://gasho.4rtofl.org/senju/install.sh | sh -s -- --server http://<Gasho サーバー>:7742 --code <コード>
```

install.sh は、最新のリリースのその機械のアーカイブを取り、`manifest.json` と同じ SHA-256 かを確かめて開き、`gasho-senju register` で登録します。登録が通ってから、install.sh を流した利用者が動かしている gasho-senju を止め、新しいものに置き換えます。同じ機械のほかの利用者の gasho-senju は、止めずに動かしておきます。登録が断られたときは、何も変えずに終わります。空きが無いなどで新しいものを置けなかったときは、理由を出して終わり、前の gasho-senju が動き続けます（macOS では、前のアプリを開き直します）。

| | macOS（Apple シリコン） | Linux（x86_64） |
|---|---|---|
| 置く場所 | `/Applications/Gasho Senju.app` | `~/.local/bin/gasho-senju` |
| すぐ動かす | `open -a` で開く（LaunchServices から開く。下の「[使い方（macOS）](#使い方macos)」） | デスクトップのセッションの中（`DISPLAY` か `WAYLAND_DISPLAY` がある）なら、そのセッションで起動する。SSH などデスクトップの外なら起動せず、次のログインを待つ |
| ログインのたびに動かす | LaunchAgent `~/Library/LaunchAgents/org.4rtofl.gasho-senju.login.plist` が `open -a` で開く | XDG の autostart `~/.config/autostart/local.gasho.senju.desktop` をデスクトップが起動する |

- `--name <名前>` で、Gasho の端末の一覧に出す名前を変えられます（省くと、macOS はコンピューターの名前、Linux はホスト名）
- コードを引数に書かずに渡すときは、`--code` のかわりに `GASHO_SENJU_CODE` を `sh` に付けます。install.sh は、コードを `gasho-senju register` だけに渡します

  ```sh
  curl -fsSL https://gasho.4rtofl.org/senju/install.sh | GASHO_SENJU_CODE=<コード> sh -s -- --server http://<Gasho サーバー>:7742
  ```

- `--server` とコードを省くと、前に登録した gasho-senju（`~/.config/gasho/senju.json`、`GASHO_SENJU_CONFIG`）を、登録はそのままで新しい版に置き換えます。登録が無ければ、何もせずに終わります
- macOS では、初めて開いたときに、画面収録とアクセシビリティの許可を聞かれます。「[macOS の許可](#macos-の許可)」のとおりに許し、メニューバーの印 →「gasho-senju を終わる」で終わらせて、`open -a "Gasho Senju"` でもう一度開きます。`/Applications` に書ける人（Mac の管理者）が流します
- Linux では、先に PipeWire のライブラリを入れておきます（下の「[Linux](#linux)」の表）。入っていないと、install.sh は何も変えずに終わります。Wayland では、初めての起動で、デスクトップが画面を見せて操作させてよいかを聞きます。Hyprland は XDG の autostart を読まないので、`~/.config/hypr/hyprland.conf` に `exec-once = ~/.local/bin/gasho-senju run` を足します
- Windows には install.sh がありません。下の「[Windows](#windows)」のとおりに入れます

### macOS

1. `gasho-senju-darwin-arm64.zip` を Finder で開き（ダブルクリック）、出てきた `Gasho Senju.app` を `/Applications` に移します。版を上げるときも、同じ場所に置き換えます。公証を受けているので、Gatekeeper は止めません（初めて開くときに、インターネットから取ってきたアプリを開いてよいかを一度だけ聞くので、「開く」を押します）
2. ターミナルで、Gasho サーバーに登録します（登録には、macOS の許可は要りません）

   ```sh
   "/Applications/Gasho Senju.app/Contents/MacOS/gasho-senju" register --server http://<Gasho サーバー>:7742 --code <コード>
   ```

3. Finder で `Gasho Senju.app` を開くか、`open -a "Gasho Senju"` で起動します（LaunchServices から開く）。**gasho-daemon からも、ターミナルからも起動しません**（下の「[使い方（macOS）](#使い方macos)」）
4. 初めて開くと、macOS が画面収録とアクセシビリティの許可を聞きます。人が「[macOS の許可](#macos-の許可)」のとおりに許し、gasho-senju を終わらせて（メニューバーの印 →「gasho-senju を終わる」）、もう一度開きます。版を上げても、許可は残ります

### Windows

1. `gasho-senju-windows-x64.zip` を展開し、`gasho-senju.exe` を、自分だけが書ける場所（例：`%LOCALAPPDATA%\Programs\gasho-senju\`）に置きます。Visual C++ の再頒布可能パッケージは要りません（C のランタイムを中に入れて組んでいる）
2. `gasho-senju.exe` は、コードの署名をしていません（Gasho.GPUI と同じ）。そのため、初めて開くときに、Microsoft Defender SmartScreen が「Windows によって PC が保護されました」と出すことがあります。出たら「詳細情報」→「実行」で開きます。この注意は、ブラウザーが付けるダウンロードの印（Mark of the Web）があるときに出るので、PowerShell の `Unblock-File <gasho-senju.exe のパス>` で印を外しても出なくなります。どちらも、取ってきたファイルが本物か（上の `gh attestation verify` と `manifest.json` の SHA-256）を確かめてからにします
3. `gasho-senju.exe` をダブルクリックします。登録のウィンドウが出るので、Gasho サーバーの URL（`http://<Gasho サーバー>:7742`）と、Gasho の「端末」の画面で作った登録のコードを入れて「登録する」を押します。登録できると、通知領域（タスク バーの右下）に常駐して、Gasho サーバーにつながります。**管理者として開きません。** 管理者として（UAC で昇格して）開くと、gasho-senju は理由を窓で出して終わります
4. ログオンのたびに動かすには、通知領域の gasho-senju のアイコンのメニューで「ログオン時に起動する」をオンにします（下の「[使い方（Windows）](#使い方windows)」）

### Linux

glibc 2.35 以降の x86_64 で動きます（Ubuntu 22.04 で組んでいる）。Ubuntu 22.04 以降、Debian 12 以降、Fedora 36 以降、Arch Linux などです。これより古い glibc の機械（Ubuntu 20.04、Debian 11 など）では動きません。

```sh
mkdir -p ~/.local/bin
tar -xzf gasho-senju-linux-x64.tar.gz -C ~/.local/bin
~/.local/bin/gasho-senju register --server http://<Gasho サーバー>:7742 --code <コード>
# デスクトップのセッションの中で動かす（Ctrl+C で終わる）
~/.local/bin/gasho-senju run
```

要るライブラリは、glibc のほかに PipeWire のライブラリ（`libpipewire-0.3.so.0`。0.3.48 以降）だけです。Wayland で画面を撮るのに使いますが、X11 で動かすときも、起動に要ります。

| ディストリビューション | 入れる package |
|---|---|
| Ubuntu 22.04・Debian 12 | `libpipewire-0.3-0`（`sudo apt-get install libpipewire-0.3-0`） |
| Ubuntu 24.04 以降・Debian 13 以降 | `libpipewire-0.3-0t64`（`sudo apt-get install libpipewire-0.3-0t64`） |
| Fedora | `pipewire-libs`（`sudo dnf install pipewire-libs`） |
| Arch Linux | `libpipewire`（`sudo pacman -S libpipewire`） |

- GNOME や KDE Plasma のデスクトップには、たいてい初めから入っています
- X11 だけの機械や、Xvfb のコンテナーでも、ライブラリだけを入れれば動きます。PipeWire のデーモン（`pipewire` のサービス）は要りません。X11 では PipeWire を使わないからです
- 入っていないと、gasho-senju は始まる前に、OS のローダーの次のエラーで終わります。上の表の package を入れると直ります

  ```text
  gasho-senju: error while loading shared libraries: libpipewire-0.3.so.0: cannot open shared object file: No such file or directory
  ```

X11 と Wayland のどちらで動くかは、起動したセッションで決まります。違いは次のとおりです（詳しくは、下の「[使い方（Linux・X11）](#使い方linuxx11)」と「[使い方（Linux・Wayland）](#使い方linuxwayland)」）。

| | X11 | Wayland（GNOME 45 以降・KDE Plasma 6.1 以降） | Wayland（Hyprland） |
|---|---|---|---|
| 画面と入力 | X サーバーから直に撮り、XTest で送る | xdg-desktop-portal の RemoteDesktop と ScreenCast で、PipeWire から撮る | `zwlr_screencopy_manager_v1` で撮り、`zwlr_virtual_pointer_manager_v1`・`zwp_virtual_keyboard_manager_v1` で送る |
| 初めての起動 | 問いは出ない | デスクトップが、画面を見せて操作させてよいかを人に聞く | RemoteDesktop の同意ダイアログは無い |
| 人が触れたら止まる | ある | 無い | 無い |
| 止めるキー | ある | GlobalShortcuts のポータルに頼む（GNOME 48 以降・KDE Plasma 6）。無いデスクトップでは、デスクトップの共有の表示で、人が共有を止める | xdg-desktop-portal-hyprland の GlobalShortcuts に頼む。無い場合は Ctrl+C か Gasho 側で止める |
| 印 | 主な画面の右上に出す | 出さない（デスクトップが共有中であることを出す） | 出さない |
| 日本語を打つ | 空いたキーに割り当てて打つ | クリップボードに置いて `Ctrl+V` で貼る | `ext_data_control_manager_v1` / `zwlr_data_control_manager_v1` でクリップボードに置いて `Ctrl+V` で貼る |

## 使い方（Linux・X11）

```sh
# Gasho の「端末」の画面で作った登録のコードで、Gasho サーバーに登録する
gasho-senju register --server http://<Gasho サーバー>:7742 --code <コード>
# デスクトップの中で動かす（Ctrl+C で終わる）
gasho-senju run
```

- 登録は `~/.config/gasho/senju.json`（`GASHO_SENJU_CONFIG`）に、受けた命令と答えの記録は `~/.local/state/gasho/senju.jsonl`（`GASHO_SENJU_LOG`）に残します。記録に画像は残しません
- 人がマウスかキーボードに触れると、止まります。止めるキー（`Ctrl+Alt+Shift+S`。`--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。押し続けても、1 回押したと数えます。止まっているあいだ、命令はすべて断ります
- 主な画面の右上に、gasho-senju の印（小さな四角）を出します。緑は命令を待っている、青は命令をこなしている、赤は止まっている、橙は人の操作を待っている、灰色は Gasho サーバーにつながっていない、です（`--no-mark` で出さない）
- キーボードの配列を 2 つ以上入れているときは、今使っている配列の字をキーとして打ちます。日本語や、ロシア語の配列を使っているときの英字など、今の配列に無い字は、空いたキーに一時的に割り当てて、100 ms の間隔で打ちます

## 使い方（Linux・Wayland）

GNOME 45 以降（mutter と xdg-desktop-portal-gnome）と、KDE Plasma 6.1 以降（kwin と xdg-desktop-portal-kde）で動きます。画面は xdg-desktop-portal の ScreenCast と PipeWire で撮り、入力は RemoteDesktop のポータルで送ります。wlroots の系統（Sway など）は、RemoteDesktop のポータルが無いので対象外です（起動すると、理由を出して終わります）。

```sh
gasho-senju register --server http://<Gasho サーバー>:7742 --code <コード>
# デスクトップのセッションの中で動かす（Ctrl+C で終わる）
gasho-senju run
```

- X11 と Wayland は、起動したセッションで決まります。`XDG_SESSION_TYPE` が `wayland` で `WAYLAND_DISPLAY` があれば Wayland、`x11` で `DISPLAY` があれば X11 です。`XDG_SESSION_TYPE` が無いとき（それを持たないシェルから起動したとき）は、`WAYLAND_DISPLAY` があれば Wayland、無くて `DISPLAY` があれば X11 です。`--desktop x11|wayland` か `--display` で、ほかを選べます。Wayland のセッションの `DISPLAY`（Xwayland）を X11 で使うと、Xwayland の窓しか見えず、押せません
- 起動すると、`~/.local/share/applications/local.gasho.senju.desktop`（`$XDG_DATA_HOME`）を置き、ポータルにアプリの ID `local.gasho.senju` で名乗ります。デスクトップの問いと、共有中の表示には、この名前（Gasho Senju）が出ます
- 登録と記録の置き場は、X11 と同じです。ほかに、デスクトップの同意の restore token を `~/.local/state/gasho/senju-wayland.token`（`$XDG_STATE_HOME`）に残します（その人だけが読める）

### Wayland の同意と、gasho-senju が越えないもの

- 初めて起動すると、デスクトップが、gasho-senju に画面を見せて入力させてよいかを人に聞きます（GNOME は「リモートデスクトップ」の、KDE は「リモート コントロール」の問いの窓）。人が答えるまで、gasho-senju は「人の操作が要る」として命令を断り、人を呼びます（`needsHuman`）。gasho-senju は、この問いを越えません
- 人が許すと、gasho-senju は restore token を残し、次の起動からは聞かれずに戻ります（ポータルの `persist_mode` 2：人が取り消すまで）。もう一度聞かせるときは、token のファイルを消して起動し直します
- 人が断ると、命令を断ったままになります。許すときは、人が gasho-senju を起動し直して、問いに答えます
- 画面がロックされているあいだも、「人の操作が要る」として命令を断ります。GNOME は、ロックすると共有のセッションを閉じます。gasho-senju は、人がロックを解くのを待ち、restore token で共有を開き直します。起動し直す必要はありません
- 動いているあいだに画面の構成（解像度・拡大率・向き・並び・枚数）が変わると、gasho-senju は restore token で共有を開き直し、変わったあとの画面を撮って押します。開き直しているあいだは命令を断り、変わる前の絵は返しません。人が選んだ画面が無くなったときなど、デスクトップが同意を戻せないと、もう一度人に聞きます。そのときは、起動したときと同じように人を待ちます
- 止めるキー（`Ctrl+Alt+Shift+S`。`--stop-key` で変えられる）は、デスクトップの GlobalShortcuts のポータルに頼みます（GNOME 48 以降と KDE Plasma 6）。押すと止まり、止まっているあいだ命令をすべて断り、もう一度押すとまた動きます。初めて頼むとき、デスクトップがその組み合わせを使わせてよいかを人に聞きます（GNOME は GNOME 設定の窓、KDE はシステム設定のショートカットの画面）。人は、ほかの組み合わせを選べます。そのときは、選ばれた組み合わせが止めるキーになり、gasho-senju はそれを記録に書きます（`the stop key is ...`）。次からは、デスクトップが覚えた組み合わせを使います
- ポータル（xdg-desktop-portal と、その裏の xdg-desktop-portal-gnome・-kde）が、更新や異常終了で起動し直すと、gasho-senju は止めるキーを頼み直し、restore token で共有を開き直します。xdg-desktop-portal が落ちて 1 秒たっても戻らないときは、gasho-senju が D-Bus に起動を頼みます。10 秒待っても起動しないときと、止めるキーを頼み直せなかったときは、起動したときと同じく、その理由を記録に書き（`no stop key (...)`）、次にポータルが起動したときに頼み直します。ポータルが止まっているあいだは、止めるキーは使えません
- 人が初めの問いで断ったら（GNOME の窓を閉じたときも）、gasho-senju を起動し直すまで、もう頼みません。問いの途中でポータルが落ちたときは、断ったとはみなさず、頼み直します
- GlobalShortcuts のポータルが無いデスクトップ（GNOME 45〜47、古いポータル）や、人が組み合わせを断ったときは、止めるキーはありません。その理由を記録に書き、かわりに、次の「共有を止める」で止めます
- GNOME 48.0 の xdg-desktop-portal-gnome は、組み合わせを結べたときにも「失敗」と答えることがあります（上流の 27511907 で直りました）。そのときは、結ばれた組み合わせをポータルに問い直して使います
- デスクトップは、共有中であることを出します（GNOME は上のバーの印、KDE は通知）。人がそこで共有を止めると、gasho-senju は止まり、起動し直すまで、命令をすべて断ります
- 撮る絵には、矢印（ポインター）を入れないよう、ポータルに頼みます（ScreenCast の cursor mode を Hidden）。ただ、KDE は、頼んでも絵に矢印が入ることがあります。試験の画面（kwin の仮の出力）では入りました。そのときは、エージェントの見る絵に、矢印の形が写ります（X11 の絵には入りません）
- Wayland には、ほかのプログラムが全体の入力を見る仕組みがありません。そのため、人がマウスやキーボードに触れたら止まる働きはありません。印も出しません

### Wayland で日本語を打つ

ASCII の字（と改行・タブ）は、キーとして送ります。日本語など、キーボードに無い字を含む文は、クリップボードに置いて `Ctrl+V` で貼り、貼ったあとで、元のクリップボードの中身（すべての型）に戻します。キーとして送らないのは、GNOME の RemoteDesktop が、キーボードの配列に無い字（Unicode の keysym）をまだ送れないからです。

- クリップボードには、Wayland の wl_data_device で置きます。Wayland では、フォーカスのある窓しかクリップボードを変えられないので、置くときと戻すときに一瞬だけ、1×1 の透明な窓を出してフォーカスを取ります（`wl-copy` と同じ形）。そのあと、フォーカスは前の窓に戻ります
- ポータルの Clipboard（RemoteDesktop の上のクリップボード）は使いません。KDE Plasma 6.3 には、まだ無いからです
- 元の中身を 1 つも読めないとき（中身を渡すのが遅いアプリからコピーしたとき、32 MiB より大きいとき）と、読んでいるあいだに人が新しくコピーしたときは、クリップボードを置き換えずに、命令を断ります。貼っているあいだにほかのアプリがクリップボードに置いたものは、元の中身で上書きしません
- 元の中身に戻すのは、貼る先が文を読んでから 0.2 秒あとです。読まれないときは、2 秒待って戻します。`wl-clip-persist` のように、置いた文を同じ中身で置き直すプログラムが動いていると、貼る先が読んだことが分からないので、いつも 2 秒待ちます
- コンポジターとの接続が切れたとき（kwin が落ちて起動し直したときなど）は、次に日本語を打つときに、つなぎ直します
- `Ctrl+V` で貼れない所（`Ctrl+Shift+V` で貼る端末など）には、日本語を打てません

## 使い方（Linux・Hyprland）

Hyprland（Omarchy 等）の `xdg-desktop-portal-hyprland` には `RemoteDesktop` ポータルが無いので、Hyprland がネイティブに公開している Wayland プロトコル（`zxdg_output_manager_v1`・`zwlr_screencopy_manager_v1`・`zwlr_virtual_pointer_manager_v1`・`zwp_virtual_keyboard_manager_v1`・`ext_data_control_manager_v1` / `zwlr_data_control_manager_v1`）を直接使います。

```sh
gasho-senju register --server http://<Gasho サーバー>:7742 --code <コード>
# Hyprland のセッションの中で動かす（Ctrl+C で終わる）
gasho-senju run
```

- `HYPRLAND_INSTANCE_SIGNATURE` または `XDG_CURRENT_DESKTOP` に `Hyprland` が含まれていて、`RemoteDesktop` ポータルが無い環境では、自動でこのバックエンドを使います。`--desktop hyprland` で明示指定もできます（従来のポータル実装を強制するときは `--desktop wayland`）
- 登録（`~/.config/gasho/senju.json`）と記録（`~/.local/state/gasho/senju.jsonl`）の置き場は X11・Wayland と同じです
- 仮想キーボードには US QWERTY の最小 XKB keymap を渡し、`libxkbcommon` などの追加ライブラリは要りません
- ASCII の字（と改行・タブ）はキーとして送り、日本語などそれ以外の字を含む文は `ext_data_control_manager_v1`（無ければ `zwlr_data_control_manager_v1`）でクリップボードに置いて `Ctrl+V` で貼り、貼ったあとに元の中身（すべての型、最大 32 MiB）へ戻します。窓を出さず、フォーカスも奪いません。元の中身を読みきれないときと、読んでいるあいだに人が新しくコピーしたときは、置き換えずに命令を断り、貼っているあいだにほかのアプリがクリップボードに置いたものは上書きしません。戻すまでの待ち時間と、接続が切れたあとのつなぎ直しは、GNOME・KDE と同じです（上の「Wayland で日本語を打つ」）。文を置いてから `Ctrl+V` を送るまでに 0.1 秒待ち、クリップボードの履歴を取るプログラムの読み取りを、貼る先のものと数えないようにします。`Ctrl+V` で貼れない端末などには日本語を打てません

### Hyprland の安全設計と制約

- Hyprland には `RemoteDesktop` ポータルの同意ダイアログが無いため、gasho-senju を起動するとそのまま操作を受け付けられる状態になります。使うかどうかは、Gasho 側の端末・セッションの許可と、このプロセスの起動・停止で制御します
- 画面がロックされているあいだ（systemd-logind の `LockedHint`、または `org.freedesktop.ScreenSaver` / `org.gnome.ScreenSaver` の `GetActive` が真のとき）は、「人の操作が要る」として全命令を断り、ロック解除や認証の操作を越えません
- 止めるキー（既定 `Ctrl+Alt+Shift+S`、`--stop-key` で変更可）は、`xdg-desktop-portal-hyprland` の `GlobalShortcuts` ポータル（`local.gasho.senju:stop`）に頼みます。Hyprland 側で `bind = CTRL ALT SHIFT, S, global, local.gasho.senju:stop` のように割り当てると、押下で全命令を断り、再押下で再開します（`xdg-desktop-portal-hyprland` がキー表記を空で返すため、`--stop-key` の組み合わせを命令から押せないよう保持します）。`GlobalShortcuts` が無い・拒否されたときは記録に残し（`no stop key (...)`）、Ctrl+C か Gasho 側で止めます。xdg-desktop-portal か `xdg-desktop-portal-hyprland` が起動し直すと、頼み直します。xdg-desktop-portal が落ちたまま戻らないときは、GNOME・KDE と同じく、gasho-senju が D-Bus に起動を頼みます
- 90 度・270 度に回した画面（反転を含む）は、人が見る向きの絵で返します。Hyprland 0.56 までは回す前の絵を渡すので、絵の縦横が画面と逆のときだけ回します
- wlroots 系プロトコルでは他のクライアントの物理入力を監視できないため、人がマウスやキーボードに触れたときの自動停止はありません。共有中の印も出しません
- 他の wlroots 系コンポジタは動作保証の対象外です

## 使い方（Windows）

Windows 10 1703 以降・Windows 11 で動きます。サービスにはせず、人がログオンしたセッションのプロセスとして動かします（入力はそのセッションの画面に届き、人が通知領域のアイコンを見て止めるキーを押せるように）。

### ダブルクリックで開く

`gasho-senju.exe` をダブルクリックすると、コンソールの窓は出さずに、通知領域に常駐します。

- 登録が無ければ、先に「gasho-senju を登録する」のウィンドウを出します。欄は「Gasho サーバーの URL」「登録のコード」「名前」（既定はコンピューターの名前）です。Tab で欄とボタンを移り、Enter で登録し、Esc でやめます。登録できないときは、ウィンドウの中に理由を出し、入れた内容を残したまま、もう一度登録できます。「やめる」で閉じると、gasho-senju は終わります
- 登録のウィンドウは、Gasho のほかの画面と同じ [EGPUI](https://github.com/4rtofl/EGPUI) で描き、同じ `gasho-senju.exe` の別のプロセスで動きます。このプロセスが落ちても、常駐している gasho-senju（止めるキー、Gasho サーバーとの接続）はそのまま動きます。画面を描けないなどでウィンドウを開けないときは、理由と、コマンド（下の `gasho-senju.exe register`）での登録方法を知らせます
- 登録があれば、そのまま常駐して Gasho サーバーにつながります
- gasho-senju は、1 つの登録につき、この機械で 1 つだけ動きます（リモート デスクトップなど、ほかのセッションも含めて）。もう動いているときに開くと、2 つ目は動かず、動いている方が「gasho-senju はもう動いています」と通知で知らせます。同じ登録で 2 つつなぐと、Gasho サーバーが片方を置き換えるからです
- 常駐のあいだに、Gasho サーバーが「この登録を知らない」と答えたときは、通知で知らせて、登録のウィンドウをもう一度出します。止めるキーを変える窓が開いていれば、それが閉じたあとに出します。ほかの所で同じ登録の gasho-senju がつながって置き換えられたときは、通知で知らせて、つながらないまま待ちます。メニューの「つなぎ直す」で、またつなぎます
- Windows 11 では、新しいアイコンは「隠れているインジケーター」（`^`）に入ります。設定の「個人用設定」→「タスク バー」→「その他のシステム トレイ アイコン」で gasho-senju をオンにすると、いつも見えます

### 通知領域のアイコンとメニュー

アイコンは、gasho-senju の状態を色で出します（小さな四角）。色は X11 の印と同じで、緑は命令を待っている、青は命令をこなしている、赤は止まっている、橙は人の操作を待っている、灰色は Gasho サーバーにつながっていない、です。ポインターを載せると、今の状態と止めるキーを文で出します。

アイコンをクリック（右でも左でも）すると、メニューが出ます。上から次のとおりです。

- 今の状態（押せない行）：「Gasho サーバーにつながっています」「Gasho サーバーにつながっていません」に、止まっているときは「・止まっています（理由）」、人の操作を待っているときは「・人の操作を待っています」が付きます
- 「止める」／「再開する」：止めるキーと同じです。止まっているあいだ、命令はすべて断ります。メニューで「再開する」を押すと、そのあと 3 秒は、人がマウスに触れても止まりません（メニューを押した手がまだマウスにあるため）
- 「止めるキーを変える...（今のキー）」：窓の欄で、新しい組み合わせを押して「変える」を押します。Ctrl か Alt と、ほかのキー 1 つの組み合わせにします（Shift も足せます）。ほかのプログラムが使っている組み合わせは選べません。変えられなかったときは、それまでの止めるキーのままです。Win キーを含む組み合わせは、この窓では選べません（`--stop-key` では使えます）
- 「印を出す」：オフにすると、アイコンは状態の色を出さない、灰色の枠だけの形になります（メニューのために、アイコンは残ります）
- 「人が触れたら止まる」：オフにすると、人がマウスやキーボードに触れても止まりません。止めるキーとメニューでは止まります
- 「ログを書く」：受けた命令と答えの記録（下の「ファイル」）を書くかどうかです
- 「ログオン時に起動する」：オンにすると、`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` に `Gasho Senju` の名前で、この `gasho-senju.exe` のパスを書きます。管理者の権限は要りません。ログオンのあと、普通の権限で、ダブルクリックしたときと同じように常駐します。exe を別の場所に移したら、移した方でオンにし直します
- 「つなぎ直す」：ほかの gasho-senju に置き換えられて、つながっていないときだけ出ます
- 「登録し直す...」：登録のウィンドウを出します。新しい登録のコードで登録できたら、新しい登録でつなぎ直します。できるまでは、今の登録のままです
- 「gasho-senju を終わる」

メニューで変えた設定（止めるキー、印、人が触れたら止まる、ログ）は、登録と同じフォルダーの `senju-settings.json`（`%APPDATA%\gasho\senju-settings.json`。`GASHO_SENJU_SETTINGS` で変えられる）に残し、次の起動でも使います。「ログオン時に起動する」は、Run の値そのものが設定です。

### コンソールから使う

PowerShell などのコンソールから引数を付けて起動すると、今までどおり、そのコンソールに出力を書きます（`gasho-senju.exe` は GUI の exe ですが、起動したコンソールにつなぎます）。

```powershell
# Gasho の「端末」の画面で作った登録のコードで、Gasho サーバーに登録する
gasho-senju.exe register --server http://<Gasho サーバー>:7742 --code <コード>
# 動かす（Ctrl+C か、メニューの「gasho-senju を終わる」で終わる）
gasho-senju.exe run
gasho-senju.exe version
```

- GUI の exe なので、PowerShell と cmd は、gasho-senju が終わるのを待たずに、次のプロンプトを出します。出力は、プロンプトのあとに出ます。終わるまで待たせるときは、`gasho-senju.exe version | Out-Host` のようにパイプでつなぐか、`Start-Process -Wait -NoNewWindow gasho-senju.exe -ArgumentList version` で起動します
- `run` でも、通知領域のアイコンとメニューは同じです。設定のファイルも読みます。起動の引数（`--stop-key`、`--no-mark`、`--no-touch-stop`、`--log`・`--no-log`）があれば、その起動では引数を使います。メニューで変えると、ファイルに残します
- `run` は、誤りがあると、そのまま誤りを書いて終わります（登録が無い、Gasho サーバーが登録を知らない、ほかの gasho-senju に置き換えられた、など）。コンソールの無いところ（タスク スケジューラ、ショートカット）から `run` で起動したときは、誤りを窓で出します
- 引数なしで起動すると、ダブルクリックと同じく常駐します
- 画像の最大の大きさ（`--max-image`）と、押す所の画面が変わったら押さない守り（`--no-guard`）は、メニューに出さず、引数だけで変えます

### ファイル

- 登録は `%APPDATA%\gasho\senju.json`（`GASHO_SENJU_CONFIG`）に、設定は同じフォルダーの `senju-settings.json`（`GASHO_SENJU_SETTINGS`）に、記録は `%LOCALAPPDATA%\gasho\senju.jsonl`（`GASHO_SENJU_LOG`）に残します。どれも、その人のプロファイルの中なので、その人と管理者とシステムのほかは読めません

### 動き

- 人がマウスかキーボードに触れると、止まります（メニューの「人が触れたら止まる」か `--no-touch-stop` でオフにできる）。止めるキー（`Ctrl+Alt+Shift+S`。メニューか `--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。止めるキーは、どの窓にも届きません。止まっているあいだ、命令はすべて断ります
- 画面は DXGI Desktop Duplication で撮り、入力は SendInput で送ります。字は KEYEVENTF_UNICODE で送るので、キーボードの配列や IME の状態によらず、日本語もそのまま打てます
- 英字の無い配列（ロシア語・ギリシャ語など）でも、止めるキーと、Ctrl・Alt・Win と組み合わせた英字・数字（`ctrl+c`、`super+r`）は、人が押したときと同じキーになります。それらを押さない `c` だけのキーは、その配列では違う字が入るので断り、`type_text` で打つよう答えます
- 画面ごとの拡大率（125 % など）があっても、gasho-senju は Per-Monitor DPI Aware v2 で動くので、座標は画面の画素のままです。拡大率は `SenjuScreen.scale` で知らせます

### Windows の許可と、gasho-senju が越えないもの

Windows には、macOS の画面収録のような許可の問いはありません。そのかわり、次のところに来ると、gasho-senju は「人の操作が要る」として止まり、命令を断って、人を呼びます（`needsHuman`）。人が済ませると、次の命令からまた通ります。

- ロック画面（`Win+L`、スクリーン セーバーのあとのロック）と、リモート デスクトップが切れたとき
- UAC の確認と Ctrl+Alt+Del の画面（安全なデスクトップ）
- 管理者の権限で動く窓（gasho-senju より高い整合性レベルのプロセスの窓）が前にあるとき、または押す所かスクロールする所にあるとき。Windows も、この窓への入力を通しません（UIPI）。gasho-senju は uiAccess を使わず、この窓を操作しません

## 使い方（macOS）

macOS 14 以降で動きます（画面は ScreenCaptureKit で撮る）。`Gasho Senju.app` という .app にし、識別子 `org.4rtofl.gasho-senju` で署名します。リリースのものは Developer ID で署名し、Apple の公証を受けます（下の「[リリース](#リリース)」）。

### 入れて起動する

1. `Gasho Senju.app` を `/Applications` に置きます。版を上げるときも、同じ場所に置き換えます
2. ターミナルで、Gasho の「端末」の画面で作った登録のコードで、Gasho サーバーに登録します（登録には許可は要りません）

   ```sh
   "/Applications/Gasho Senju.app/Contents/MacOS/gasho-senju" register --server http://<Gasho サーバー>:7742 --code <コード>
   ```

3. Finder で `Gasho Senju.app` を開くか、`open -a "Gasho Senju"` で起動します。オプションを渡すときは `open -a "Gasho Senju" --args run --stop-key ctrl+alt+shift+g` のようにします。ログインのたびに動かすには、システム設定の「一般」→「ログイン項目と機能拡張」の「ログイン時に開く」に `Gasho Senju` を足します
4. 初めて起動すると、macOS が画面収録とアクセシビリティの許可を聞きます。下の「macOS の許可」のとおりに許し、gasho-senju を終わらせて（メニューバーの印 →「gasho-senju を終わる」）、もう一度開きます

**gasho-daemon からも、ターミナルからも起動しないでください。** macOS は、画面収録とアクセシビリティの許可を、起動した側のプログラム（責任のあるプロセス）に与えます。gasho-daemon から起動すると、許可は gasho-daemon に付き、gasho-daemon が起動するエージェントのすべてが、Gasho の許可を通らずに画面を撮り、入力を送れるようになります。そのため gasho-senju は、LaunchServices（Finder・`open`・ログイン項目）から開かれたとき（親が launchd のとき）だけ動き、それ以外の起動では、理由を出して終わります。

- 登録は `~/.config/gasho/senju.json`（`GASHO_SENJU_CONFIG`）に、記録は `~/.local/state/gasho/senju.jsonl`（`GASHO_SENJU_LOG`）に残します
- 人がマウスかキーボードに触れると、止まります。止めるキー（`⌃⌥⇧S`、つまり Control+Option+Shift+S。`--stop-key` で変えられる）でも止まり、止まっているときに人が押すと、また動きます。止めるキーは、どのアプリにも届きません。止まっているあいだ、命令はすべて断ります
- メニューバーに、gasho-senju の印を出します。🟢 は命令を待っている、🔵 は命令をこなしている、🔴 は止まっている、🟠 は人の操作を待っている、⚪ は Gasho サーバーにつながっていない、です。印を押すと、今の状態と止めるキーが出て、「gasho-senju を終わる」で終われます（`--no-mark` で出さない）。Dock には出ません
- Gasho の画面で登録を取り消したときと、同じ登録の gasho-senju がほかの所でつながったときは、終わります。Finder やログイン時に開いたときは、終わる理由と次にすることを窓に出し、窓を閉じると終わります。`open --stderr <ファイル>` で開いたときは、窓を出さず、そのファイルに理由を書きます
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

手元で組んで試すときの手順です。リリースでは、`scripts/native.ts` が同じことをします（下の「[リリース](#リリース)」）。

```sh
cargo build --release --locked
macos/scripts/bundle.sh target/release/gasho-senju dist          # dist/Gasho Senju.app
macos/scripts/sign.sh "dist/Gasho Senju.app"                      # Developer ID で署名する（下）
macos/scripts/notarize.sh "dist/Gasho Senju.app" dist/gasho-senju-macos.zip   # 公証し、staple する
```

- `sign.sh` は、`APPLE_DEVELOPER_ID_P12`（Developer ID Application の証明書と秘密鍵の .p12 を base64 にしたもの）と `APPLE_DEVELOPER_ID_PASSWORD`（そのパスワード）があれば Developer ID で、hardened runtime と時刻印を付けて署名します。`APPLE_TEAM_ID` があれば、署名のチームがそれであることも確かめます。無いときは、`GASHO_SENJU_SIGNING_P12`・`GASHO_SENJU_SIGNING_PASSWORD`（`macos/scripts/sign.sh key <dir>` で作る、自分で署名した証明書）で署名します。この署名は、その証明書でだけ許可が残り、Gatekeeper は通りません（試すとき用）
- `notarize.sh` は、`APPLE_NOTARY_KEY`（App Store Connect API の鍵 .p8 の中身）・`APPLE_NOTARY_KEY_ID`・`APPLE_NOTARY_ISSUER_ID` で `notarytool` に出し、受けた公証を `stapler` で .app に付けます。`APPLE_NOTARY_KEY` が無いときは、何もせずに終わります

## 組み立て（ソースから）

リリースを使わずに、ソースから組むこともできます。

```sh
# Linux では、Wayland の部品のために、PipeWire の C ライブラリと clang が要る（Debian・Ubuntu なら）
sudo apt-get install libpipewire-0.3-dev clang libclang-dev
cargo build --release --locked
target/release/gasho-senju version
```

macOS では、できた `target/release/gasho-senju` を `.app` にして署名してから使います（上の「[組み立てと署名](#組み立てと署名)」）。

## リリース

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
- `scripts/pack.ts` が `dist/release/` に、上の「[入れ方](#入れ方)」の 3 つのアーカイブと `manifest.json`（版と、ファイルごとの名前・SHA-256・大きさ）と `install.sh`（`scripts/install.sh` に、版と macOS・Linux のアーカイブの SHA-256 を書き込んだもの）を作り、`scripts/check-release.ts` が大きさ・SHA-256・中身（.app の識別子・版・署名・staple した ticket）と `install.sh` を確かめます
- アーカイブには provenance（artifact attestations）を付けます
- 公開したリリースは、`https://gasho.4rtofl.org/senju/` の Worker（[infra/install](infra/install/README.md)）が返します。`/senju/install.sh`・`/senju/latest.json` が最新のリリースのもの、`/senju/<版>/install.sh`・`/senju/<版>/manifest.json`・`/senju/<版>/<アーカイブ>` がその版のものです

### macOS の署名と公証の secret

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

### PR での試し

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

## 作り

- `core/`：どの OS でも同じところ。Gasho サーバーとのつなぎ（登録・WebSocket・つなぎ直し）、命令、止めるスイッチ、「人の操作が要る」の状態、座標の換算、画像、記録
- `x11/`：X11 の部品。RandR で画面を、GetImage で撮り、XTest で送り、XInput2 で人の入力を見分ける
- `wayland/`：Wayland の部品。xdg-desktop-portal の RemoteDesktop と ScreenCast（D-Bus。ashpd）で同意を得て入力を送り、PipeWire で撮り、日本語は wl_data_device のクリップボードから貼る。画面の構成が変わったことは、映像の終わりと wl_output・xdg_output で知る。止めるキーは GlobalShortcuts のポータルに頼み、ポータルが起動し直したこと（D-Bus の名前の持ち主が替わったこと）を知ると頼み直し、落ちたまま戻らなければ起動させる。`wayland/src/hyprland/` に Hyprland 向けのネイティブ Wayland プロトコル実装（screencopy・virtual pointer・virtual keyboard・data-control）を置く。`wayland/tests/` に、試験の画面（コンテナーの中の GNOME と KDE）と、仮のコンポジターや仮のポータルを相手にする、クリップボード・止めるキー・画面の構成の試験
- `windows/`：Windows の部品。DXGI Desktop Duplication で撮り、SendInput で送り、低レベルのフックで人の入力を見分ける。止めるキーはホットキー、印は通知領域のアイコンで、そのメニューで設定を変える（`app.rs`・`settings.rs`・`stop_key.rs`）。登録のウィンドウ（`register.rs`・`theme.rs`）は、egpui と gpui で描く。この 2 つは Windows のものにだけ入り（`scripts/dependencies.test.ts` が確かめる）、exe のマニフェスト（Per-Monitor DPI v2・asInvoker・Common Controls 6）も gpui が埋め込む
- `macos/`：macOS の部品。ScreenCaptureKit で撮り、CGEventPost で送り、event tap で人の入力と止めるキーを見分ける。印はメニューバー。`macos/scripts/` に .app の組み立て・署名・公証、`macos/ci/` に CI の試験の準備
- `senju/`：実行ファイル `gasho-senju`
- `testhub/`：試験のための仮の Gasho サーバー
- `scripts/`：リリースの組み立て・詰め・公開（Node.js）
