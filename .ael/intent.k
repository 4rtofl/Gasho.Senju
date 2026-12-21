# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# gasho-senju が誰に何を約束し、何を必ず守るか（4rtofl/Gasho.Epic#782 の「Senju」と「守ること」）。
import ael
import ael.impl
import ael.ref

# ---- 要求 ----

ael.Requirement("screen_for_sessions") {
    title = "セッションに画面を渡す"
    statement = "Gasho のセッションが、Gasho サーバーを通して、GUI の機械の画面を撮り、押し、日本語を打てる。"
}

ael.Requirement("every_desktop") {
    title = "どのデスクトップでも"
    statement = "Windows、macOS、Linux の X11・Wayland・Hyprland で、同じ命令を同じ形で受けて答える。"
}

ael.Requirement("install_from_releases") {
    title = "リリースから入れる"
    statement = "人が、gasho.4rtofl.org/senju/ の install.sh か、リリースの成果物で、gasho-senju を入れられる。"
}

# ---- 守ること ----

ael.Constraint("outbound_only") {
    title = "手元に口を開けない"
    category = "security"
    statement = "gasho-senju は手元に口を開けず、命令は、登録した Gasho サーバーへ外向きにつないだ口からだけ受ける。"
    scope = [ref.component("core"), ref.component("desktop"), ref.component("senju")]
}

ael.Invariant("stop_switch_refuses_commands") {
    title = "止めるスイッチで断る"
    category = "safety"
    statement = "止めるスイッチが入っているあいだ、命令はすべて断られ、人が止めるキーなどで戻すまで続く。"
    description = "人がマウスかキーボードに触れたとき（触れて止まるデスクトップ）、止めるキー、デスクトップの共有を人が止めたときに入る。命令のあいだに入ったら、答えは「止まった」になる。止めるキーは、命令からは押せない。"
    scope = [ref.component("core")]
}

ael.Invariant("needs_human_refuses_commands") {
    title = "人を待つあいだ断る"
    category = "safety"
    statement = "デスクトップが人を待つあいだ（OS の問い、ロック画面など）、命令はすべて断られ、何をすればよいかを返す。"
    scope = [ref.component("core")]
}

ael.Invariant("os_prompts_not_bypassed") {
    title = "OS の問いを越えない"
    category = "security"
    statement = "デスクトップの部品は、OS の許可の問い（TCC、UAC、ポータルの同意）やロック画面を越えず、人を待つ状態にする。"
    scope = [ref.component("desktop")]
}

ael.Invariant("no_click_on_a_changed_screen") {
    title = "変わった所は押さない"
    category = "safety"
    statement = "最後に送った画面から、押す所のまわりが変わっていたら、押さずに、今の画面を返す。"
    scope = [ref.component("core")]
}

ael.Invariant("no_command_of_a_dropped_connection") {
    title = "切れた口の命令はしない"
    category = "safety"
    statement = "切れた接続で届いていた命令は、つなぎ直したあとの接続でしたり答えたりしない。"
    scope = [ref.component("core")]
}

ael.Invariant("records_without_images") {
    title = "記録に画像を残さない"
    category = "security"
    statement = "命令と答えの記録には、画面の画像を入れない。"
    scope = [ref.component("core")]
}

ael.Invariant("registration_for_its_owner_only") {
    title = "登録は持ち主だけが読む"
    category = "security"
    statement = "端末の鍵を含む登録のファイルは、その機械の持ち主だけが読める形で置く。"
    description = "Unix では mode 0600。Windows では、持ち主、管理者、システムだけが読めるプロファイルの中に置く。"
    scope = [ref.component("core")]
}

# ---- 結び ----

impl.Bind(ref.constraint("outbound_only")) {
    unverified = [impl.Gap {reason = "口を開けないことを確かめる試験は無い。AEL は crate の名前で import を見るので、tokio::net や std::net の TcpListener を core・デスクトップの部品・senju が使い始めても、ael check では落ちない。レビューで見る。"}]
}

impl.Bind(ref.invariant("stop_switch_refuses_commands")) {
    verified_by = [
        impl.symbol("the_stop_switch_refuses_every_command_until_the_person_starts_it_again", purpose = "止めるキーで止め、次の命令が Stopped で断られ、人がもう一度押すまで通らないことを見る")
        impl.symbol("the_persons_touch_stops_a_command_on_its_way", purpose = "命令のあいだに人が触れると、答えが止まったになることを見る")
        impl.symbol("the_desktop_tells_that_the_person_stopped_it", purpose = "デスクトップが人の止めたことを伝えると、命令が断られることを見る")
        impl.symbol("keys_go_down_in_order_and_up_the_other_way_round_but_not_the_stop_key", purpose = "止めるキーの組み合わせは、命令から押せないことを見る")
    ]
    unverified = [impl.Gap {reason = "人の入力を見分けて止まることは、X11・Windows・macOS の画面の試験（senju/tests）が見るが、Wayland と Hyprland には人の入力を見る仕組みが無く、止めるキーとデスクトップの共有の停止でしか止まらない。"}]
}

impl.Bind(ref.invariant("needs_human_refuses_commands")) {
    verified_by = [impl.symbol("while_the_desktop_waits_for_the_person_commands_are_refused", purpose = "デスクトップが人を待つと答えるあいだ、命令が needsHuman で断られ、済むと通ることを見る")]
}

impl.Bind(ref.invariant("os_prompts_not_bypassed")) {
    verified_by = [impl.symbol("on_a_wayland_desktop_it_waits_for_the_consent_captures_clicks_and_pastes_japanese", purpose = "Wayland で、同意の前は needsHuman で断ることを見る")]
    unverified = [impl.Gap {reason = "macOS の TCC、Windows の UAC とロック画面を越えないことは、CI では確かめきれない（CI の macOS は試験の準備として許可を書く）。実機で確かめる。"}]
}

impl.Bind(ref.invariant("no_click_on_a_changed_screen")) {
    verified_by = [impl.symbol("a_click_where_the_screen_changed_since_the_last_screenshot_is_not_made", purpose = "撮ったあとで押す所が変わると、押さずに今の画面を返すことを見る")]
}

impl.Bind(ref.invariant("no_command_of_a_dropped_connection")) {
    verified_by = [impl.symbol("a_command_of_a_connection_that_dropped_is_not_done_on_the_next", purpose = "切れる前に積んだ 20 の命令の答えが、つなぎ直した接続に 1 つも来ないことを見る")]
}

impl.Bind(ref.invariant("records_without_images")) {
    verified_by = [
        impl.symbol("commands_and_answers_are_recorded_without_images", purpose = "命令をしたあとの記録に、画像が無いことを見る")
        impl.symbol("answers_are_kept_without_their_images", purpose = "記録の行に、答えの画像が入らないことを見る")
    ]
}

impl.Bind(ref.invariant("registration_for_its_owner_only")) {
    verified_by = [impl.symbol("the_registration_is_kept_for_its_owner_only", purpose = "Unix で、登録のファイルの mode が 0600 になることを見る")]
    unverified = [impl.Gap {reason = "Windows で、登録のファイルを持ち主のプロファイルの中に置くことを確かめる試験は無い。"}]
}
