// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju putting a newer version of itself in its place, when the Gasho server says so (`update`,
//! 4rtofl/Gasho.Epic#1979). It downloads that version's `manifest.json` and this machine's archive from where the
//! releases are published (`GASHO_SENJU_RELEASES`, else <https://gasho.4rtofl.org/senju>: the Gasho server gives no
//! URL), checks the archive's size and SHA-256 against the manifest as scripts/install.sh does, unpacks it beside the
//! one installed, checks that the new one starts on this machine and says that version (on macOS, its signature
//! first), and only then puts it where the one running is. Whoever runs gasho-senju starts it again ([`Place::restart`]).
//! Anything that fails before leaves what is installed as it was, and is told in `status` (`update.failed`).
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gasho_protocol::{Int, SenjuUpdateInfo, SenjuUpdateInfoFailed, SenjuUpdateInfoProgress, SenjuUpdateStep};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Where the releases are published, unless `GASHO_SENJU_RELEASES` says otherwise (scripts/install.sh).
pub const RELEASES: &str = "https://gasho.4rtofl.org/senju";
/// The environment variable that names another place: to try a release from elsewhere.
pub const RELEASES_ENV: &str = "GASHO_SENJU_RELEASES";
/// Set for the gasho-senju an update started: on Windows it waits for the one before to end.
pub const UPDATED_ENV: &str = "GASHO_SENJU_UPDATED";

/// The folder beside what is installed that an update works in: on the same file system, so that the new one is
/// moved into place, not copied.
const WORK: &str = ".gasho-senju-update";
/// The most an archive may weigh: some ten times what one does.
const MAX_ARCHIVE: u64 = 1 << 30;
const MANIFEST_WITHIN: Duration = Duration::from_secs(30);
const ARCHIVE_WITHIN: Duration = Duration::from_secs(300);
/// How long the new version has to say which version it is.
const SAYS_WITHIN: Duration = Duration::from_secs(60);

/// A version `x.y.z` of plain numbers, as scripts/release.ts makes them. Nothing else is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let mut numbers = [0u32; 3];
        let mut parts = text.split('.');
        for n in &mut numbers {
            let part = parts.next()?;
            let plain = (1..=9).contains(&part.len())
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            if !plain {
                return None;
            }
            *n = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Version(numbers))
    }
}

/// Where gasho-senju is installed, and how the one there is replaced and started again.
pub trait Place: Send + Sync + 'static {
    /// This machine as a release names it (`linux-x64`).
    fn platform(&self) -> String;

    /// A folder beside what is installed, for an update to work in: emptied before each.
    fn work(&self) -> PathBuf;

    /// Unpacks `archive` into the empty folder `into`: the program in it.
    fn unpack(&self, archive: &Path, into: &Path) -> Result<PathBuf, String>;

    /// What more the release unpacked in `unpacked` has to pass before any of it runs (macOS: its signature).
    fn check(&self, _unpacked: &Path) -> Result<(), String> {
        Ok(())
    }

    /// What `program` says its version is (`gasho-senju 1.2.3`): one that does not start on this machine says nothing.
    fn says(&self, program: &Path) -> Result<String, String> {
        says(program, SAYS_WITHIN)
    }

    /// Puts the release unpacked in `unpacked` where the one installed is. When it cannot, the one before is there.
    fn put(&self, unpacked: &Path) -> Result<(), String>;

    /// Starts what is installed now in place of this process, with `args`. `Ok`: it was started, and this process is
    /// to end (on Linux it has become the new one, and this never returns).
    fn restart(&self, args: &[String]) -> Result<(), String>;
}

/// A release that was downloaded, checked and unpacked: ready to be put in place.
#[derive(Debug)]
pub struct Ready {
    pub version: String,
    unpacked: PathBuf,
}

#[derive(Default)]
struct State {
    progress: Option<SenjuUpdateInfoProgress>,
    failed: Option<SenjuUpdateInfoFailed>,
}

/// The updates of one gasho-senju: whether it can be updated from Gasho, the one under way, and the last that failed.
pub struct Updater {
    /// Where it is installed, or why it cannot be updated from Gasho there, for people.
    place: Result<Box<dyn Place>, String>,
    releases: String,
    /// The version running.
    current: String,
    state: Mutex<State>,
}

fn now() -> Int {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    Int::from(i64::try_from(ms).unwrap_or(i64::MAX))
}

impl Updater {
    pub fn new(place: Result<Box<dyn Place>, String>, releases: &str, current: &str) -> Arc<Updater> {
        Arc::new(Updater {
            place,
            releases: releases.trim_end_matches('/').to_string(),
            current: current.to_string(),
            state: Mutex::default(),
        })
    }

    /// This gasho-senju's, where it is installed: the releases are `GASHO_SENJU_RELEASES`'s, else [`RELEASES`].
    pub fn here() -> Arc<Updater> {
        let releases = std::env::var(RELEASES_ENV)
            .ok()
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| RELEASES.to_string());
        let place = Installed::find().map(|p| Box::new(p) as Box<dyn Place>);
        if let Err(why) = &place {
            eprintln!("gasho-senju: it cannot be updated from Gasho here: {why}");
        }
        Updater::new(place, &releases, crate::VERSION)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What `status` says of the updates (`update`).
    pub fn info(&self) -> SenjuUpdateInfo {
        let s = self.state();
        SenjuUpdateInfo {
            can_update: self.place.is_ok(),
            reason: self.place.as_ref().err().cloned(),
            progress: s.progress.clone(),
            failed: s.failed.clone(),
            rolled_back: None,
        }
    }

    /// Takes the update to `version`, or says why not, for people: nothing is downloaded for one refused. Taken, it
    /// is under way (`progress`, step `install`) until [`Updater::install`] and [`Updater::put`] end.
    pub fn begin(&self, version: &str) -> Result<(), String> {
        if let Err(why) = &self.place {
            return Err(why.clone());
        }
        let Some(to) = Version::parse(version) else {
            return Err(format!(
                "「{version}」は、gasho-senju のバージョン（x.y.z）の形ではありません。"
            ));
        };
        if Version::parse(&self.current).is_some_and(|now| to <= now) {
            return Err(format!(
                "今の gasho-senju は {} です。同じか古いバージョン（{version}）には更新しません。",
                self.current
            ));
        }
        let mut s = self.state();
        if let Some(p) = &s.progress {
            return Err(format!(
                "{} への更新の途中です。終わってから、もう一度送ってください。",
                p.version
            ));
        }
        s.failed = None;
        s.progress = Some(SenjuUpdateInfoProgress {
            version: version.to_string(),
            step: SenjuUpdateStep::Install,
            at: now(),
        });
        Ok(())
    }

    /// The update under way did not end: nothing was changed. Told in `status` (`failed`) until the next one.
    pub fn fail(&self, version: &str, error: &str) {
        eprintln!("gasho-senju: the update to {version} failed: {error}");
        let mut s = self.state();
        s.progress = None;
        s.failed = Some(SenjuUpdateInfoFailed {
            version: version.to_string(),
            error: error.to_string(),
            at: now(),
        });
    }

    /// The update under way goes on to start gasho-senju again (step `restart`).
    pub fn restarting(&self, version: &str) {
        self.state().progress = Some(SenjuUpdateInfoProgress {
            version: version.to_string(),
            step: SenjuUpdateStep::Restart,
            at: now(),
        });
    }

    /// Downloads, checks and unpacks `version`, taken by [`Updater::begin`]. It may take minutes. When it fails,
    /// nothing was changed, and `status` tells why.
    pub fn install(&self, version: &str) -> Option<Ready> {
        match self.fetch(version) {
            Ok(ready) => Some(ready),
            Err(why) => {
                if let Ok(place) = &self.place {
                    let _ = fs::remove_dir_all(place.work());
                }
                self.fail(version, &why);
                None
            }
        }
    }

    fn fetch(&self, version: &str) -> Result<Ready, String> {
        let place = self.place.as_ref().map_err(|why| why.clone())?;
        let work = place.work();
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work)
            .map_err(|e| format!("{} を作れません（{e}）。何も変えていません。", work.display()))?;

        let url = format!("{}/{version}/manifest.json", self.releases);
        let text = get_text(&url)?;
        let archive = archive_of(&text, version, &place.platform())?;
        let file = work.join(&archive.file);
        let url = format!("{}/{version}/{}", self.releases, archive.file);
        let (size, sha256) = download(&url, &file, archive.size)?;
        if size != archive.size || !sha256.eq_ignore_ascii_case(&archive.sha256) {
            return Err(format!(
                "{} の SHA-256 が、公開されたもの（manifest.json）と違います。何も変えていません。",
                archive.file
            ));
        }
        let unpacked = work.join("release");
        fs::create_dir_all(&unpacked).map_err(|e| format!("{} を作れません（{e}）。", unpacked.display()))?;
        let program = place.unpack(&file, &unpacked)?;
        place.check(&unpacked)?;
        let said = place.says(&program)?;
        if said != format!("gasho-senju {version}") {
            return Err(format!(
                "落とした gasho-senju は「{said}」と答え、{version} ではありません。何も変えていません。"
            ));
        }
        Ok(Ready {
            version: version.to_string(),
            unpacked,
        })
    }

    /// Puts `ready` where the gasho-senju running is installed. When it cannot, the one before is there, and
    /// `status` tells why.
    pub fn put(&self, ready: &Ready) -> Result<(), String> {
        let put = match &self.place {
            Ok(place) => place.put(&ready.unpacked),
            Err(why) => Err(why.clone()),
        };
        put.inspect_err(|why| self.fail(&ready.version, why))
    }

    /// Starts the gasho-senju installed now in place of this one, with `args`. `Ok`: this process is to end.
    pub fn restart(&self, args: &[String]) -> Result<(), String> {
        match &self.place {
            Ok(place) => place.restart(args),
            Err(why) => Err(why.clone()),
        }
    }
}

/// An archive of a release, as `manifest.json` says it (scripts/pack.ts).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Archive {
    file: String,
    sha256: String,
    size: u64,
}

/// The archive of `platform` in the `manifest.json` of `version`.
fn archive_of(manifest: &str, version: &str, platform: &str) -> Result<Archive, String> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
        platforms: std::collections::BTreeMap<String, serde_json::Value>,
    }
    let m: Manifest = serde_json::from_str(manifest)
        .map_err(|e| format!("{version} の manifest.json が読めません（{e}）。何も変えていません。"))?;
    if m.version != version {
        return Err(format!(
            "{version} の manifest.json が、バージョン {} のものです。何も変えていません。",
            m.version
        ));
    }
    let Some(told) = m.platforms.get(platform) else {
        return Err(format!(
            "gasho-senju {version} には、この機械（{platform}）のリリースがありません。"
        ));
    };
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    Archive::deserialize(told)
        .ok()
        .filter(|a| {
            a.file.bytes().all(plain)
                && !a.file.starts_with('.')
                && (a.file.ends_with(".zip") || a.file.ends_with(".tar.gz"))
                && a.sha256.len() == 64
                && a.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                && (1..=MAX_ARCHIVE).contains(&a.size)
        })
        .ok_or_else(|| format!("{version} の manifest.json の {platform} の項目が読めません。何も変えていません。"))
}

fn agent(within: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(within))
        .build()
        .new_agent()
}

fn get_text(url: &str) -> Result<String, String> {
    let mut res = agent(MANIFEST_WITHIN)
        .get(url)
        .call()
        .map_err(|e| format!("{url} を落とせません（{e}）。何も変えていません。"))?;
    if !res.status().is_success() {
        return Err(format!(
            "{url} を落とせません（{}）。そのバージョンは公開されていないかもしれません。何も変えていません。",
            res.status().as_u16()
        ));
    }
    res.body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .map_err(|e| format!("{url} を読めません（{e}）。何も変えていません。"))
}

/// Downloads `url` into `file`, giving up past `most` bytes: how many came, and their SHA-256.
fn download(url: &str, file: &Path, most: u64) -> Result<(u64, String), String> {
    let cannot = |e: &dyn std::fmt::Display| format!("{url} を落とせません（{e}）。何も変えていません。");
    let mut res = agent(ARCHIVE_WITHIN).get(url).call().map_err(|e| cannot(&e))?;
    if !res.status().is_success() {
        return Err(cannot(&res.status().as_u16()));
    }
    let mut out = File::create(file).map_err(|e| format!("{} に書けません（{e}）。", file.display()))?;
    let mut body = res.body_mut().with_config().limit(most + 1).reader();
    let (mut size, mut sha256) = (0u64, Sha256::new());
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(|e| cannot(&e))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > most {
            break;
        }
        sha256.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("{} に書けません（{e}）。", file.display()))?;
    }
    out.sync_all()
        .map_err(|e| format!("{} に書けません（{e}）。", file.display()))?;
    let hex = sha256.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((size, hex))
}

/// Runs `program version`, as install.sh does before it changes anything: what it says, within `within`.
fn says(program: &Path, within: Duration) -> Result<String, String> {
    let cannot = |why: String| format!("新しい gasho-senju が、この機械で起動しません（{why}）。何も変えていません。");
    let mut child = Command::new(program)
        .arg("version")
        .env_remove(UPDATED_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| cannot(e.to_string()))?;
    let end = Instant::now() + within;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(cannot(format!("{} 秒たっても答えません", within.as_secs())));
            }
            Err(e) => return Err(cannot(e.to_string())),
        }
    };
    if !status.success() {
        return Err(cannot(status.to_string()));
    }
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut said);
    }
    Ok(said.trim().to_string())
}

/// gasho-senju as install.sh and the person put it on this machine: the program on Linux and Windows, the app on macOS.
pub struct Installed {
    /// What an update replaces: the program, or on macOS the app it is in.
    target: PathBuf,
    /// macOS: the designated requirement of the app running, which the new one's signature has to meet (Developer ID
    /// and its team, macos/scripts/sign.sh).
    requirement: String,
}

impl Installed {
    /// Where this process's program is, or why it cannot be updated from Gasho there, for people.
    pub fn find() -> Result<Installed, String> {
        let program =
            std::env::current_exe().map_err(|e| format!("gasho-senju の入っている場所が分かりません（{e}）。"))?;
        Installed::of(&program)
    }

    /// For the program at `program`.
    pub fn of(program: &Path) -> Result<Installed, String> {
        if os::PLATFORM.is_none() {
            return Err(
                "この機械（OS と CPU）向けの gasho-senju のリリースが無いので、Gasho からは更新できません。".into(),
            );
        }
        let target = os::target(program)?;
        let folder = target
            .parent()
            .ok_or_else(|| format!("{} の入っているフォルダーが分かりません。", target.display()))?;
        // Whether an update can work beside it: what a start before left there goes, too.
        let work = folder.join(WORK);
        let probe = work.join("probe");
        let writable = fs::create_dir_all(&work)
            .and_then(|()| File::create(&probe))
            .and_then(|made| {
                drop(made);
                fs::remove_file(&probe)
            });
        let _ = fs::remove_dir_all(&work);
        if let Err(e) = writable {
            return Err(format!(
                "gasho-senju の入っているフォルダー（{}）に書き込めないので、Gasho からは更新できません（{e}）。この機械で、新しいバージョンを入れ直してください。",
                folder.display()
            ));
        }
        let requirement = os::requirement(&target)?;
        Ok(Installed { target, requirement })
    }
}

impl Place for Installed {
    fn platform(&self) -> String {
        os::PLATFORM.unwrap_or_default().to_string()
    }

    fn work(&self) -> PathBuf {
        self.target.with_file_name(WORK)
    }

    fn unpack(&self, archive: &Path, into: &Path) -> Result<PathBuf, String> {
        let name = archive.file_name().unwrap_or_default().to_string_lossy().into_owned();
        os::unpack(archive, into).map_err(|e| format!("{name} を開けません（{e}）。何も変えていません。"))?;
        let program = os::program(into);
        if program.is_file() {
            Ok(program)
        } else {
            Err(format!("{name} に gasho-senju がありません。何も変えていません。"))
        }
    }

    fn check(&self, unpacked: &Path) -> Result<(), String> {
        os::check(unpacked, &self.requirement)
    }

    fn put(&self, unpacked: &Path) -> Result<(), String> {
        os::put(&os::new(unpacked), &self.target, &self.work()).map_err(|e| {
            format!(
                "新しい gasho-senju を {} に置けません（{e}）。前のバージョンのままです。",
                self.target.display()
            )
        })
    }

    fn restart(&self, args: &[String]) -> Result<(), String> {
        os::restart(&self.target, args)
            .map_err(|e| format!("置き換えた gasho-senju を起動できません（{e}）。この機械で起動し直してください。"))
    }
}

/// Moves what is installed aside (into the update's folder) and the new one into its place; when the new one cannot be
/// put there, the one before is moved back.
#[cfg(any(windows, target_os = "macos"))]
fn swap(new: &Path, target: &Path, work: &Path) -> std::io::Result<()> {
    let before = work.join("before");
    if before.is_dir() {
        fs::remove_dir_all(&before)?;
    } else if before.exists() {
        fs::remove_file(&before)?;
    }
    fs::rename(target, &before)?;
    fs::rename(new, target).inspect_err(|_| {
        if let Err(e) = fs::rename(&before, target) {
            eprintln!("gasho-senju: the version before is left in {}: {e}", before.display());
        }
    })
}

#[cfg(target_os = "linux")]
mod os {
    use std::fs;
    use std::io::{self, Read};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    #[cfg(target_arch = "x86_64")]
    pub const PLATFORM: Option<&str> = Some("linux-x64");
    #[cfg(not(target_arch = "x86_64"))]
    pub const PLATFORM: Option<&str> = None;

    pub fn target(program: &Path) -> Result<PathBuf, String> {
        Ok(program.to_path_buf())
    }

    pub fn requirement(_: &Path) -> Result<String, String> {
        Ok(String::new())
    }

    pub fn program(unpacked: &Path) -> PathBuf {
        unpacked.join("gasho-senju")
    }

    pub fn new(unpacked: &Path) -> PathBuf {
        program(unpacked)
    }

    pub fn check(_: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }

    /// The release's .tar.gz has the program at its top (scripts/pack.ts): files and folders alone, of plain names.
    pub fn unpack(archive: &Path, into: &Path) -> io::Result<()> {
        let refused = |name: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("it has a link, or a path that leaves the archive: {name}"),
            )
        };
        let file = io::BufReader::new(fs::File::open(archive)?);
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in archive.entries()? {
            let mut entry = entry?;
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let path = name.strip_suffix('/').unwrap_or(&name);
            let path = path.strip_prefix("./").unwrap_or(path);
            if path.is_empty() || path == "." {
                continue;
            }
            let plain = |part: &str| !matches!(part, "" | "." | "..") && !part.contains(['\\', '\0']);
            if !path.split('/').all(plain) {
                return Err(refused(&name));
            }
            let to = into.join(path.split('/').collect::<PathBuf>());
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                fs::create_dir_all(&to)?;
            } else if kind.is_file() {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mode = entry.header().mode()?;
                let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf)?;
                io::Write::write_all(&mut out, &buf)?;
                out.set_permissions(fs::Permissions::from_mode(mode & 0o755))?;
                out.sync_all()?;
            } else {
                return Err(refused(&name));
            }
        }
        Ok(())
    }

    /// Over the one running, as install.sh does: the process keeps the file it was started from.
    pub fn put(new: &Path, target: &Path, _work: &Path) -> io::Result<()> {
        fs::set_permissions(new, fs::Permissions::from_mode(0o755))?;
        fs::rename(new, target)
    }

    /// This process becomes the new one, in the same desktop session, with the same environment.
    pub fn restart(target: &Path, args: &[String]) -> io::Result<()> {
        Err(Command::new(target).args(args).exec())
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// The app in the release's .zip (macos/scripts/bundle.sh).
    const APP: &str = "Gasho Senju.app";

    #[cfg(target_arch = "aarch64")]
    pub const PLATFORM: Option<&str> = Some("darwin-arm64");
    #[cfg(not(target_arch = "aarch64"))]
    pub const PLATFORM: Option<&str> = None;

    /// The app `program` is in (<app>/Contents/MacOS/gasho-senju).
    pub fn target(program: &Path) -> Result<PathBuf, String> {
        let app = program
            .parent()
            .filter(|p| p.ends_with("Contents/MacOS"))
            .and_then(Path::parent)
            .and_then(Path::parent)
            .filter(|p| p.extension().is_some_and(|e| e == "app"));
        let Some(app) = app else {
            return Err("gasho-senju がアプリ（Gasho Senju.app）の中に無いので、Gasho からは更新できません。".into());
        };
        if app.components().any(|c| c.as_os_str() == "AppTranslocation") {
            return Err("macOS が Gasho Senju.app を読み取り専用の写しから動かしているので、Gasho からは更新できません。アプリケーションフォルダに移して、開き直してください。".into());
        }
        Ok(app.to_path_buf())
    }

    fn codesign(args: &[&str], app: &Path) -> io::Result<std::process::Output> {
        Command::new("/usr/bin/codesign")
            .args(args)
            .arg(app)
            .stdin(Stdio::null())
            .output()
    }

    /// The designated requirement of `app`'s signature (`codesign -d -r-`: "designated => …").
    pub fn requirement(app: &Path) -> Result<String, String> {
        let cannot = |why: String| {
            format!(
                "この Gasho Senju.app の署名を読めないので、新しいバージョンの署名を確かめられず、Gasho からは更新できません（{why}）。"
            )
        };
        let out = codesign(&["-d", "-r-"], app).map_err(|e| cannot(e.to_string()))?;
        let said = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        said.lines()
            .find_map(|l| l.strip_prefix("designated => "))
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .ok_or_else(|| cannot("署名に designated requirement がありません".into()))
    }

    pub fn program(unpacked: &Path) -> PathBuf {
        new(unpacked).join("Contents/MacOS/gasho-senju")
    }

    pub fn new(unpacked: &Path) -> PathBuf {
        unpacked.join(APP)
    }

    /// The new app is signed, whole, and by whoever signed the one running: it meets that one's designated
    /// requirement (Developer ID and its team in a release).
    pub fn check(unpacked: &Path, requirement: &str) -> Result<(), String> {
        let test = format!("-R={requirement}");
        let out = codesign(&["--verify", "--deep", "--strict", &test], &new(unpacked));
        match out {
            Ok(out) if out.status.success() => Ok(()),
            Ok(out) => Err(format!(
                "落とした Gasho Senju.app の署名が、今のものと同じ署名者（Developer ID のチーム）のものではありません（{}）。何も変えていません。",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(e) => Err(format!(
                "落とした Gasho Senju.app の署名を確かめられません（{e}）。何も変えていません。"
            )),
        }
    }

    /// ditto keeps the app as it was signed (install.sh).
    pub fn unpack(archive: &Path, into: &Path) -> io::Result<()> {
        let out = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .args([archive, into])
            .stdin(Stdio::null())
            .output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
    }

    pub fn put(new: &Path, target: &Path, work: &Path) -> io::Result<()> {
        super::swap(new, target, work)
    }

    /// Opened by LaunchServices, as install.sh and the LaunchAgent open it: macOS keeps its permissions for the app
    /// opened so. `open` gives the app none of this process's environment: what gasho-senju reads of it is passed.
    pub fn restart(target: &Path, args: &[String]) -> io::Result<()> {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-n");
        for (name, value) in std::env::vars() {
            if name.starts_with("GASHO_SENJU_") && name != "GASHO_SENJU_CODE" {
                open.arg("--env").arg(format!("{name}={value}"));
            }
        }
        open.arg(target);
        if !args.is_empty() {
            open.arg("--args").args(args);
        }
        let out = open.stdin(Stdio::null()).output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
    }
}

#[cfg(windows)]
mod os {
    use std::fs;
    use std::io::{self, BufReader};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    #[cfg(target_arch = "x86_64")]
    pub const PLATFORM: Option<&str> = Some("windows-x64");
    #[cfg(not(target_arch = "x86_64"))]
    pub const PLATFORM: Option<&str> = None;

    pub fn target(program: &Path) -> Result<PathBuf, String> {
        Ok(program.to_path_buf())
    }

    pub fn requirement(_: &Path) -> Result<String, String> {
        Ok(String::new())
    }

    pub fn program(unpacked: &Path) -> PathBuf {
        unpacked.join("gasho-senju.exe")
    }

    pub fn new(unpacked: &Path) -> PathBuf {
        program(unpacked)
    }

    pub fn check(_: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }

    /// The release's .zip has the program at its top (scripts/pack.ts): files and folders alone, of plain names.
    pub fn unpack(archive: &Path, into: &Path) -> io::Result<()> {
        let refused = |name: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("it has a link, or a path that leaves the archive: {name}"),
            )
        };
        let mut zip = zip::ZipArchive::new(BufReader::new(fs::File::open(archive)?))?;
        for at in 0..zip.len() {
            let mut entry = zip.by_index(at)?;
            let name = entry.name()?.into_owned();
            let path = name.strip_suffix('/').unwrap_or(&name);
            let plain = |part: &str| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\0']);
            let kind = entry.unix_mode().unwrap_or_default() & 0o170000;
            if !path.split('/').all(plain) || entry.is_symlink() || !matches!(kind, 0 | 0o100000 | 0o040000) {
                return Err(refused(&name));
            }
            let to = into.join(path.split('/').collect::<PathBuf>());
            if entry.is_dir() {
                fs::create_dir_all(&to)?;
                continue;
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
            io::copy(&mut entry, &mut out)?;
            out.sync_all()?;
        }
        Ok(())
    }

    /// Windows lets a program that runs be moved, not written over: the one running goes into the update's folder,
    /// which the next start empties.
    pub fn put(new: &Path, target: &Path, work: &Path) -> io::Result<()> {
        super::swap(new, target, work)
    }

    /// A new process in this one's session, which waits for this one to end (`GASHO_SENJU_UPDATED`): one gasho-senju
    /// runs for a registration.
    pub fn restart(target: &Path, args: &[String]) -> io::Result<()> {
        Command::new(target)
            .args(args)
            .env(super::UPDATED_ENV, "1")
            .stdin(Stdio::null())
            .spawn()
            .map(drop)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod os {
    use std::io;
    use std::path::{Path, PathBuf};

    pub const PLATFORM: Option<&str> = None;

    pub fn target(program: &Path) -> Result<PathBuf, String> {
        Ok(program.to_path_buf())
    }

    pub fn requirement(_: &Path) -> Result<String, String> {
        Ok(String::new())
    }

    pub fn program(unpacked: &Path) -> PathBuf {
        unpacked.join("gasho-senju")
    }

    pub fn new(unpacked: &Path) -> PathBuf {
        program(unpacked)
    }

    pub fn check(_: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }

    pub fn unpack(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::other("no release for this machine"))
    }

    pub fn put(_: &Path, _: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::other("no release for this machine"))
    }

    pub fn restart(_: &Path, _: &[String]) -> io::Result<()> {
        Err(io::Error::other("no release for this machine"))
    }
}

#[cfg(test)]
mod tests;
