// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! When macOS waits for the person: its permissions that gasho-senju lacks, the lock screen, and the windows of its
//! questions (a permission's, the password's, System & App Protection Override's "Ask First", the periodic question
//! of the screen recording). gasho-senju never answers them: it stops and says what the person is to do
//! (4rtofl/Gasho.Epic#782「守ること」).

/// The processes whose windows are macOS's questions to the person. Their windows have the owner's name even without
/// the screen recording's permission (the windows' own names need it).
pub const ASKING: &[&str] = &[
    // The questions of the permissions (TCC) and the other alerts of the system (CFUserNotification).
    "UserNotificationCenter",
    // The password and the administrator's (authorization).
    "SecurityAgent",
    // The accessibility's question ("… would like to control this computer").
    "universalAccessAuthWarn",
    // Opening what was downloaded (Gatekeeper) and the like.
    "CoreServicesUIAgent",
    // The screen recording's questions of macOS 15 and later (ScreenCaptureKit's picker and its periodic question).
    "ScreenCaptureUI",
    "screencaptureui",
    "replayd",
];

/// What the person is told when gasho-senju may not record the screen.
pub const NO_SCREEN_RECORDING: &str = "gasho-senju に画面収録の許可がありません。システム設定の「プライバシーとセキュリティ」の画面収録の項目で「Gasho Senju」を入にして、メニューバーの印から gasho-senju を終わらせ、起動し直してください。";
/// … may not send input.
pub const NO_ACCESSIBILITY: &str = "gasho-senju にアクセシビリティの許可がありません。システム設定の「プライバシーとセキュリティ」>「アクセシビリティ」で「Gasho Senju」を入にしてください。";
pub const LOCKED: &str = "画面がロックされています。人がロックを解いてください。";
pub const NO_SESSION: &str =
    "ログインした画面がありません（ログイン画面か、ほかの人の画面に切り替わっています）。人が画面に戻ってください。";

/// The question of `owner` on the screen, for the person.
pub fn asking(owner: &str) -> String {
    format!(
        "macOS が人に問いを出しています（{owner} の窓。許可、パスワード、System & App Protection Override の Ask First、画面収録の定期的な確かめなど）。人が答えてください。"
    )
}

/// The first window of the windows on the screen (their owners) that is macOS's question.
pub fn asking_owner<'a>(owners: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    owners.into_iter().find(|o| ASKING.contains(o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_of_the_system_is_found_among_the_windows() {
        assert_eq!(
            asking_owner(["Finder", "Dock", "SecurityAgent", "UserNotificationCenter"]),
            Some("SecurityAgent")
        );
        assert_eq!(asking_owner(["Finder", "gasho-senju", "Terminal"]), None);
        assert!(asking("SecurityAgent").contains("SecurityAgent"));
    }
}
