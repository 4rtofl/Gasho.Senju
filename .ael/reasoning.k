# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# 今の境界を決めた理由。決めた Issue は、各 Decision の description に書く。
import ael
import ael.ref

ael.Decision("core_and_desktop_parts") {
    title = "共通の芯とデスクトップの部品"
    statement = "どのデスクトップでも同じところは共通の芯に置き、デスクトップの部品は Platform の trait を実装するだけにする。"
    description = "4rtofl/Gasho.Epic#782 の「Senju」：Rust のリポジトリを 1 つ作り、共通の芯と OS ごとの部品に分ける。共通の芯は、どのデスクトップの部品も import しない。部品を選んで芯に渡すのは、実行ファイル（senju）だけ。"
    rationale = "止めるスイッチ、人を待つ状態、座標の換算、記録を 1 か所に置くと、デスクトップを足しても、断る・止まるの決まりが揃ったままになる。芯が部品を import すると、部品ごとの都合が芯に入り、ほかのデスクトップの断り方が変わる。"
    governs = [ref.component("core"), ref.component("desktop"), ref.component("senju")]
    motivated_by = [ref.requirement("every_desktop"), ref.invariant("stop_switch_refuses_commands"), ref.invariant("needs_human_refuses_commands")]
    rejected_alternatives = {
        repo_per_desktop = "デスクトップごとにリポジトリを分けると、Gasho サーバーとのつなぎと止めるスイッチを、それぞれに写すことになる。"
    }
}

ael.Decision("only_core_reaches_the_server") {
    title = "つなぐのは共通の芯だけ"
    statement = "Gasho サーバーにつなぎ、protocol の型を扱うのは共通の芯だけにし、デスクトップの部品と実行ファイルは直につながない。"
    description = "4rtofl/Gasho.Epic#782 の「守ること」：Senju は手元に口を開けず、命令は Hub からだけ受ける。WebSocket（tokio-tungstenite）と HTTP（ureq）の crate は、共通の芯と仮の Gasho サーバーだけが使う。デスクトップの部品は、protocol の型を共通の芯の再公開（gasho_senju_core::protocol）から読む。"
    rationale = "命令の入口が 1 つなら、止めるスイッチと人を待つ状態を確かめずに命令をする道ができない。デスクトップの部品が自分でつなぐと、その道の命令は芯の断りを通らない。"
    governs = [ref.component("core"), ref.component("desktop"), ref.component("senju")]
    motivated_by = [ref.constraint("outbound_only"), ref.invariant("stop_switch_refuses_commands")]
}

ael.Decision("testhub_only_in_tests") {
    title = "仮の Gasho サーバーは試験だけ"
    statement = "仮の Gasho サーバー（testhub）は試験だけが使い、共通の芯、デスクトップの部品、実行ファイルの本体は import しない。"
    description = "4rtofl/Gasho.Epic#782 の X11 の sub PR（4rtofl/Gasho.Senju#6）で、Xvfb の上の試験のために足した。Cargo.toml でも dev-dependencies にだけ置く。試験だけのファイルのうち、senju/tests/ は AEL が持ち主の検査から外し、core/src/*/tests.rs は例外のコンポーネント core_tests が持つ（decision.core_test_files_apart）。"
    rationale = "仮のサーバーは、登録の答えを試験の都合で返す。本体から使えると、本当の Gasho サーバーの確かめを通らない登録や命令が入り得る。"
    governs = [ref.component("testhub"), ref.component("core_tests"), ref.component("core"), ref.component("desktop"), ref.component("senju")]
}

ael.Decision("core_test_files_apart") {
    title = "共通の芯の試験のファイルを分ける"
    statement = "共通の芯のモジュールが #[cfg(test)] で読み込む試験だけのファイルは、共通の芯でなく、例外のコンポーネント core_tests に持たせる。"
    description = "4rtofl/Gasho.Epic#1200。core/src/hub.rs と core/src/senju.rs は、試験を #[cfg(test)] mod tests; で別のファイル（core/src/hub/tests.rs・core/src/senju/tests.rs）に置き、そこで仮の Gasho サーバー（gasho_senju_testhub）を使う。AEL v0.3.0 は、Cargo の tests/ の下は試験として持ち主の検査から外すが、src の下のこのファイルは本体と読むので、共通の芯が持つと、decision.testhub_only_in_tests の forbids に当たる。動くコードには入らない試験なので、破れでなく、設計として許す。"
    rationale = "共通の芯の本体が仮のサーバーを import すると落ちる forbids を、そのまま保つため。持ち主を分けないと、試験のファイルのために、共通の芯の forbids を外すか、Waiver で覆うことになる。"
    governs = [ref.component("core_tests"), ref.component("core")]
    assumes = [ref.assumption("ael_reads_cfg_test_files_as_production")]
    rejected_alternatives = {
        ael_ignore = "[ael] ignore で外すと、初めて .ael/ を入れたあと、ignore を変えるたびに ael diff が破る変更と数える。持ち主を決めておく方が、新しい試験のファイルにも同じ扱いが効く。"
        waiver = "Waiver は直すべき破れのためのもので、直す予定の無い試験のファイルには合わない。"
    }
}

ael.Assumption("ael_reads_cfg_test_files_as_production") {
    title = "AEL は試験のファイルを本体と読む"
    statement = "AEL は、src の下に #[cfg(test)] mod tests; で読み込む別のファイルを、試験でなく本体のファイルと読む。"
    description = "AEL がこのファイルを試験と見分けるようになったら、core_tests を外し、共通の芯の owns を core/src/** に戻す。"
    if_broken = "このファイルは持ち主の検査から外れ、core_tests の owns は何にも当たらなくなる（bind/broken-anchor）。"
}

ael.Decision("protocol_from_daemon") {
    title = "protocol は Gasho.Daemon から"
    statement = "Gasho サーバーと交わす型は、Gasho.Daemon の protocol を rev で決めて取り、このリポジトリでは書かない。"
    description = "4rtofl/Gasho.Epic#782：protocol の型は、今の置き場の Gasho.Daemon から取る。4rtofl/Gasho.Hub#2 で Gasho.Hub に移す予定。版は Cargo.toml の gasho-protocol の rev に 1 つだけ書く。"
    rationale = "型を写すと、Gasho サーバーと gasho-daemon と gasho-senju で形がずれ、命令や答えが読めなくなる。"
    governs = [ref.component("gasho_protocol"), ref.component("core")]
    motivated_by = [ref.requirement("screen_for_sessions")]
}

ael.Decision("wayland_paste_japanese") {
    title = "Wayland の日本語は貼る"
    statement = "Wayland では ASCII の字だけをキーで送り、日本語などはクリップボードに置いて貼り、元の中身に戻す。"
    description = "4rtofl/Gasho.Epic#782 の Wayland の sub PR（4rtofl/Gasho.Senju#11）。キーと字の表は X11 の部品の keysym を使う（wayland_portal から x11 への依存は、このため）。"
    rationale = "GNOME の RemoteDesktop は、キーボードの配列に無い字（Unicode の keysym）をまだ送れない。"
    governs = [ref.component("wayland_portal"), ref.component("x11")]
    motivated_by = [ref.requirement("every_desktop")]
    rejected_alternatives = {
        portal_clipboard = "ポータルの Clipboard は、KDE Plasma 6.3 にまだ無い。"
    }
}

ael.Decision("hyprland_native_protocols") {
    title = "Hyprland はプロトコルを直に使う"
    statement = "RemoteDesktop のポータルが無い Hyprland では、screencopy、仮想のポインターとキーボード、data-control のプロトコルを直に使う。"
    description = "4rtofl/Gasho.Epic#1078（4rtofl/Gasho.Senju#19）。ポータルの同意の問いが無いので、使うかは Gasho の端末とセッションの許可と、プロセスの起動・停止で決める。ロック画面のあいだは、人を待つ状態にする。"
    rationale = "xdg-desktop-portal-hyprland には RemoteDesktop のポータルが無く、ポータルの部品では撮れず、送れない。"
    governs = [ref.component("hyprland")]
    motivated_by = [ref.requirement("every_desktop"), ref.invariant("os_prompts_not_bypassed")]
}

ael.Decision("crate_alias_components") {
    title = "crate 名の外の component"
    statement = "ワークスペースの crate ごとに、package 名を packages に持つ外の component を、その crate の component の子に置く。"
    description = "4rtofl/Gasho.Epic#1200。AEL v0.3.0 は、ワークスペースの crate の名前を、Cargo.toml の package 名でなくディレクトリ名から引く（0xff-ai/ael#138）。ここの crate はディレクトリ名（core、x11 など）と package 名（gasho-senju-core など）が違うので、use gasho_senju_core::… は外の crate の import と読まれ、中の component の forbids に当たらない。外の component は packages を持てるので、それを中の component の子にし、forbids は親を指したままにする。子孫への依存は arch/forbidden-dep で落ちる。"
    rationale = "コードの crate の名前を変えずに、crate の間の禁じた依存を ael check で落とすため。"
    governs = [
        ref.component("core_crate"), ref.component("x11_crate"), ref.component("wayland_crate")
        ref.component("windows_crate"), ref.component("macos_crate"), ref.component("testhub_crate")
    ]
    assumes = [ref.assumption("ael_reads_directory_names")]
    rejected_alternatives = {
        rename_directories = "ディレクトリを package 名に合わせて動かすと、CI、リリースのスクリプト、README の置き場がすべて変わる。設計を書く Issue でコードは変えない。"
        top_level_externals = "外の component を親の無い所に置くと、forbids に中と外の 2 つを並べる必要があり、片方を書き忘れても落ちない。"
    }
}

ael.Assumption("ael_reads_directory_names") {
    title = "AEL はディレクトリ名で引く"
    statement = "AEL は、ワークスペースの crate の名前を、Cargo.toml の package 名でなく、ディレクトリ名から引く。"
    description = "AEL が Cargo の package 名を読むようになったら、crate 名の外の component（*_crate）を外す（0xff-ai/ael#138。main では 0xff-ai/ael#149 で直ったが、v0.3.0 には入っていない）。"
    if_broken = "package 名で中の component に結ばれるようになり、*_crate の外の component は何にも当たらなくなる。境界は中の component の forbids で落ち続けるが、外の component が残ったままでは、読む人が迷う。"
}
