# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# gasho-senju の作り：共通の芯（core）、デスクトップごとの部品（desktop の下）、実行ファイル（senju）、試験のための仮の
# Gasho サーバー（testhub）、リリースのスクリプトと install の Worker。境界の理由は reasoning.k、守ることは intent.k。
#
# ワークスペースの crate には、中の component（ディレクトリを owns する）の子に、外の component `<id>_crate` を置く。
# AEL v0.3.0 は crate の名前をディレクトリ名から引き、`use gasho_senju_core::…` を外の crate の import と読むため
# （ref.decision("crate_alias_components")）。
import ael
import ael.impl
import ael.ref

# ---- 共通の芯 ----

ael.Component("core") {
    title = "共通の芯"
    statement = "どのデスクトップでも同じところを持つ。Gasho サーバーとのつなぎ、命令、止めるスイッチ、人を待つ状態、座標、画像、記録。"
    runtime = "in_process_rust_crate"
    satisfies = [ref.requirement("screen_for_sessions")]
    uses = [
        ael.Use(ref.component("gasho_protocol")) {purpose = "Gasho サーバーと交わす Senju の命令と答えの型"}
        ael.Use(ref.component("websocket_client")) {purpose = "Gasho サーバーの Senju の口に、外へ向けてつなぐ"}
        ael.Use(ref.component("http_client")) {purpose = "登録のコードを、端末の鍵に換える"}
    ]
    forbids = [
        ael.Forbid(ref.component("desktop")) {per = [ref.decision("core_and_desktop_parts")]}
        ael.Forbid(ref.component("testhub")) {per = [ref.decision("testhub_only_in_tests")]}
    ]
    preserves = [
        ref.invariant("stop_switch_refuses_commands")
        ref.invariant("needs_human_refuses_commands")
        ref.invariant("no_click_on_a_changed_screen")
        ref.invariant("no_command_of_a_dropped_connection")
        ref.invariant("records_without_images")
        ref.invariant("registration_for_its_owner_only")
    ]
}

ael.Component("core_crate") {
    title = "共通の芯の crate 名"
    statement = "共通の芯を、ほかの crate が package 名 gasho_senju_core で import するときの名前。"
    parent = ref.component("core")
    external = True
}

ael.Operation(ref.component("core"), "run_command") {
    title = "命令をする"
    statement = "Gasho サーバーから届いた命令を、止めるスイッチと人を待つ状態を確かめてから、デスクトップの部品にさせて答える。"
    description = "止まっているときと人を待つときは、デスクトップに何もさせずに断る。命令のあいだに人が触れて止まったら、した事によらず「止まった」と答える。命令と答えは、画像を除いて記録に残す。"
    errors = {
        stopped = "止めるスイッチが入っている。人が戻すまで、すべての命令を断る。エージェントはやり直さず、人に知らせる。"
        needs_human = "OS の問いやロック画面で、人を待っている。人が済ませると、次の命令から通る。"
        unsupported = "この版やこの画面ではできない命令。何もしない。"
    }
    preserves = [
        ref.invariant("stop_switch_refuses_commands")
        ref.invariant("needs_human_refuses_commands")
        ref.invariant("no_click_on_a_changed_screen")
        ref.invariant("records_without_images")
    ]
}

# ---- デスクトップごとの部品 ----

ael.Component("desktop") {
    title = "デスクトップの部品"
    statement = "撮る、入力を送る、文字を打つ、人の入力と止めるキーを見分ける、印を出すを、デスクトップごとに行う部品の束。"
    satisfies = [ref.requirement("every_desktop")]
    forbids = [
        ael.Forbid(ref.component("websocket_client")) {per = [ref.decision("only_core_reaches_the_server")]}
        ael.Forbid(ref.component("http_client")) {per = [ref.decision("only_core_reaches_the_server")]}
        ael.Forbid(ref.component("gasho_protocol")) {per = [ref.decision("only_core_reaches_the_server")]}
        ael.Forbid(ref.component("testhub")) {per = [ref.decision("testhub_only_in_tests")]}
    ]
    preserves = [ref.invariant("os_prompts_not_bypassed")]
}

ael.Component("x11") {
    title = "X11 の部品"
    statement = "X11 で、RandR で画面を知り、GetImage で撮り、XTest で送り、XInput2 で人の入力を見分ける。"
    parent = ref.component("desktop")
    runtime = "in_process_rust_crate"
    uses = [ael.Use(ref.component("core_crate")) {purpose = "Platform の trait を実装し、命令を受ける"}]
}

ael.Component("x11_crate") {
    title = "X11 の部品の crate 名"
    statement = "X11 の部品を、ほかの crate が package 名 gasho_senju_x11 で import するときの名前。"
    parent = ref.component("x11")
    external = True
}

ael.Component("wayland") {
    title = "Wayland の部品"
    statement = "Wayland で、ポータルを通す部品と、Hyprland のプロトコルを直に使う部品を束ねる crate。"
    parent = ref.component("desktop")
    runtime = "in_process_rust_crate"
}

ael.Component("wayland_portal") {
    title = "Wayland のポータルの部品"
    statement = "RemoteDesktop と ScreenCast のポータルで同意を得て、PipeWire で撮り、入力を送り、日本語を貼る。"
    parent = ref.component("wayland")
    uses = [
        ael.Use(ref.component("core_crate")) {purpose = "Platform の trait を実装し、命令を受ける"}
        ael.Use(ref.component("x11_crate")) {purpose = "字と keysym の表（x11 の keysym）を、キーを送るときに使う"}
    ]
}

ael.Component("hyprland") {
    title = "Hyprland の部品"
    statement = "RemoteDesktop のポータルの無い Hyprland で、screencopy と仮想の入力のプロトコルを直に使って撮り、送る。"
    parent = ref.component("wayland")
    uses = [
        ael.Use(ref.component("core_crate")) {purpose = "Platform の trait を実装し、命令を受ける"}
        ael.Use(ref.component("wayland_portal")) {purpose = "止めるキーを GlobalShortcuts のポータルに頼み、.desktop のファイルを置く"}
    ]
}

ael.Component("wayland_crate") {
    title = "Wayland の部品の crate 名"
    statement = "Wayland の部品を、ほかの crate が package 名 gasho_senju_wayland で import するときの名前。"
    parent = ref.component("wayland")
    external = True
}

ael.Component("windows") {
    title = "Windows の部品"
    statement = "Windows で、DXGI で撮り、SendInput で送り、低レベルのフックで人の入力を見分け、通知領域に印とメニューを出す。"
    parent = ref.component("desktop")
    runtime = "in_process_rust_crate"
    uses = [ael.Use(ref.component("core_crate")) {purpose = "Platform の trait を実装し、命令を受ける"}]
}

ael.Component("windows_crate") {
    title = "Windows の部品の crate 名"
    statement = "Windows の部品を、ほかの crate が package 名 gasho_senju_windows で import するときの名前。"
    parent = ref.component("windows")
    external = True
}

ael.Component("macos") {
    title = "macOS の部品"
    statement = "macOS で、ScreenCaptureKit で撮り、CGEventPost で送り、event tap で人の入力を見分け、メニューバーに印を出す。"
    parent = ref.component("desktop")
    runtime = "in_process_rust_crate"
    uses = [ael.Use(ref.component("core_crate")) {purpose = "Platform の trait を実装し、命令を受ける"}]
}

ael.Component("macos_crate") {
    title = "macOS の部品の crate 名"
    statement = "macOS の部品を、ほかの crate が package 名 gasho_senju_macos で import するときの名前。"
    parent = ref.component("macos")
    external = True
}

# ---- 実行ファイル ----

ael.Component("senju") {
    title = "実行ファイル gasho-senju"
    statement = "引数と登録を読み、そのデスクトップの部品を選んで共通の芯を動かす、実行ファイル gasho-senju。"
    runtime = "rust_binary"
    satisfies = [ref.requirement("screen_for_sessions"), ref.requirement("every_desktop")]
    uses = [
        ael.Use(ref.component("core_crate")) {purpose = "登録、Gasho サーバーとのつなぎ、命令を任せる"}
        ael.Use(ref.component("x11_crate")) {purpose = "X11 のデスクトップで使う"}
        ael.Use(ref.component("wayland_crate")) {purpose = "Wayland と Hyprland のデスクトップで使う"}
        ael.Use(ref.component("windows_crate")) {purpose = "Windows で使い、通知領域のメニューを出す"}
        ael.Use(ref.component("macos_crate")) {purpose = "macOS で使う"}
    ]
    forbids = [
        ael.Forbid(ref.component("websocket_client")) {per = [ref.decision("only_core_reaches_the_server")]}
        ael.Forbid(ref.component("http_client")) {per = [ref.decision("only_core_reaches_the_server")]}
        ael.Forbid(ref.component("testhub")) {per = [ref.decision("testhub_only_in_tests")]}
    ]
}

# ---- 試験のための仮の Gasho サーバー ----

ael.Component("testhub") {
    title = "仮の Gasho サーバー"
    statement = "試験のために、登録と Senju の WebSocket の口だけを持つ、仮の Gasho サーバー。"
    runtime = "in_process_rust_crate"
    uses = [ael.Use(ref.component("websocket_client")) {purpose = "Senju の WebSocket の口を開く"}]
}

ael.Component("testhub_crate") {
    title = "仮の Gasho サーバーの crate 名"
    statement = "仮の Gasho サーバーを、試験が package 名 gasho_senju_testhub で import するときの名前。"
    parent = ref.component("testhub")
    external = True
}

# ---- 試験 ----

ael.Component("tests") {
    title = "試験"
    statement = "共通の芯の通しの試験と、gasho-senju を画面で動かす試験。仮の Gasho サーバーを使ってよいのは、ここだけ。"
    description = "各 crate のファイルの中の #[cfg(test)] の試験は、その crate のコンポーネントが持つ。ここは、試験だけのファイル（core/src/<mod>/tests.rs、senju/tests/、wayland/tests/ の試験の画面）を持つ。"
    uses = [
        ael.Use(ref.component("testhub_crate")) {purpose = "仮の Gasho サーバーを立て、登録と命令を送る"}
        ael.Use(ref.component("core")) {purpose = "共通の芯の中を、親のモジュールから試す"}
        ael.Use(ref.component("x11_crate")) {purpose = "X11 の試験の窓で、keysym を字に戻す"}
        ael.Use(ref.component("wayland_crate")) {purpose = "Wayland の試験で、app ID を読む"}
        ael.Use(ref.component("windows_crate")) {purpose = "Windows の試験で、登録のときの窓を探す"}
    ]
}

# ---- 配る ----

ael.Component("release_scripts") {
    title = "リリースのスクリプト"
    statement = "3 つの OS で組んだものを詰めて確かめ、Gasho.Epic の main の gitlink から、タグとリリースを出す。"
    runtime = "nodejs_script"
    satisfies = [ref.requirement("install_from_releases")]
}

ael.Component("install_worker") {
    title = "install の Worker"
    statement = "gasho.4rtofl.org/senju/ で、リリースの成果物と install.sh を返す Cloudflare の Worker。"
    runtime = "cloudflare_worker"
    satisfies = [ref.requirement("install_from_releases")]
}

# ---- 外の依存 ----

ael.Component("gasho_protocol") {
    title = "Gasho の protocol"
    statement = "Gasho サーバーと Senju が交わす型。今は Gasho.Daemon の protocol から、rev を決めて取る。"
    external = True
}

ael.Component("websocket_client") {
    title = "WebSocket の crate"
    statement = "Gasho サーバーにつなぐ WebSocket の crate、tokio-tungstenite。"
    external = True
}

ael.Component("http_client") {
    title = "HTTP の crate"
    statement = "登録のコードを Gasho サーバーで端末の鍵に換える HTTP の crate、ureq。"
    external = True
}

# ---- 持ち主と結び ----

impl.Bind(ref.component("core")) {owns = [impl.glob("core/**")]}
impl.Bind(ref.component("core_crate")) {packages = ["gasho_senju_core"]}
impl.Bind(ref.component("core").operation("run_command")) {
    code = [
        impl.symbol("Senju::run", file = "core/src/senju.rs", purpose = "命令を受け、答えと記録を返す入口")
        impl.symbol("Senju::refusal", file = "core/src/senju.rs", purpose = "止まっているときと人を待つときに、断る答えを作る")
    ]
    verified_by = [
        impl.symbol("the_stop_switch_refuses_every_command_until_the_person_starts_it_again")
        impl.symbol("while_the_desktop_waits_for_the_person_commands_are_refused")
        impl.symbol("what_it_cannot_read_or_do_is_refused_as_unsupported")
    ]
}
impl.Bind(ref.component("x11")) {owns = [impl.glob("x11/**")]}
impl.Bind(ref.component("x11_crate")) {packages = ["gasho_senju_x11"]}
impl.Bind(ref.component("wayland_portal")) {owns = [impl.glob("wayland/src/*.rs")]}
impl.Bind(ref.component("hyprland")) {owns = [impl.glob("wayland/src/hyprland/**")]}
impl.Bind(ref.component("wayland_crate")) {packages = ["gasho_senju_wayland"]}
impl.Bind(ref.component("windows")) {owns = [impl.glob("windows/**")]}
impl.Bind(ref.component("windows_crate")) {packages = ["gasho_senju_windows"]}
impl.Bind(ref.component("macos")) {owns = [impl.glob("macos/**")]}
impl.Bind(ref.component("macos_crate")) {packages = ["gasho_senju_macos"]}
impl.Bind(ref.component("senju")) {owns = [impl.glob("senju/**")]}
impl.Bind(ref.component("testhub")) {owns = [impl.glob("testhub/**")]}
impl.Bind(ref.component("tests")) {
    owns = [
        impl.glob("core/src/*/tests.rs", purpose = "共通の芯のモジュールの、仮の Gasho サーバーを使う試験")
        impl.glob("senju/tests/**", purpose = "gasho-senju を X11・Wayland・Windows・macOS の画面で動かす試験")
        impl.glob("wayland/tests/**", purpose = "Wayland の試験の画面（コンテナーの GNOME と KDE）")
    ]
}
impl.Bind(ref.component("testhub_crate")) {packages = ["gasho_senju_testhub"]}
impl.Bind(ref.component("release_scripts")) {owns = [impl.glob("scripts/**")]}
impl.Bind(ref.component("install_worker")) {owns = [impl.glob("infra/install/**")]}
impl.Bind(ref.component("gasho_protocol")) {packages = ["gasho_protocol"]}
impl.Bind(ref.component("websocket_client")) {packages = ["tokio_tungstenite"]}
impl.Bind(ref.component("http_client")) {packages = ["ureq"]}
