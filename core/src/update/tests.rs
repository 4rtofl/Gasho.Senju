// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn a_version_is_three_plain_numbers() {
    assert!(Version::parse("1.2.3") < Version::parse("1.2.10"));
    assert!(Version::parse("1.9.9") < Version::parse("2.0.0"));
    assert_eq!(Version::parse("0.1.0"), Version::parse("0.1.0"));
    assert!(Version::parse("0.1.0").is_some());
    for no in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "v1.2.3",
        "1.2.3-beta",
        "1.2.x",
        "01.2.3",
        "1..3",
        " 1.2.3",
        "1.2.3 ",
        "../1.2.3",
        "1.2.3/..",
        "+1.2.3",
        "1.2.-3",
    ] {
        assert_eq!(Version::parse(no), None, "{no:?}");
    }
}

#[test]
fn only_this_machines_archive_of_that_version_is_taken_from_the_manifest() {
    let sha = "a".repeat(64);
    let manifest = |file: &str, sha256: &str, size: u64| {
        serde_json::json!({
            "version": "1.2.3",
            "platforms": {
                "linux-x64": { "file": file, "sha256": sha256, "size": size },
                // Of a kind this version does not know: not looked at.
                "plan9": { "image": "gasho-senju.9" },
            },
            "more": true,
        })
        .to_string()
    };
    let good = manifest("gasho-senju-linux-x64.tar.gz", &sha, 10);
    assert_eq!(
        archive_of(&good, "1.2.3", "linux-x64"),
        Ok(Archive {
            file: "gasho-senju-linux-x64.tar.gz".into(),
            sha256: sha.clone(),
            size: 10
        })
    );
    // The manifest of another version, no archive for this machine, and what is no manifest.
    assert!(archive_of(&good, "1.2.4", "linux-x64").is_err());
    assert!(
        archive_of(&good, "1.2.3", "windows-x64")
            .unwrap_err()
            .contains("windows-x64")
    );
    assert!(archive_of(&good, "1.2.3", "plan9").is_err());
    assert!(archive_of("<html>", "1.2.3", "linux-x64").is_err());
    // A file that is no plain name of an archive, a SHA-256 that is none, a size beyond reason.
    for (file, sha256, size) in [
        ("../gasho-senju.tar.gz", sha.as_str(), 10),
        ("a/b.zip", sha.as_str(), 10),
        (".hidden.zip", sha.as_str(), 10),
        ("gasho-senju.exe", sha.as_str(), 10),
        ("gasho-senju.zip", "abc", 10),
        ("gasho-senju.zip", sha.as_str(), 0),
        ("gasho-senju.zip", sha.as_str(), MAX_ARCHIVE + 1),
    ] {
        assert!(
            archive_of(&manifest(file, sha256, size), "1.2.3", "linux-x64").is_err(),
            "{file} {sha256} {size}"
        );
    }
}

#[cfg(unix)]
fn script(dir: &Path, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("gasho-senju");
    fs::write(&program, text).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    program
}

#[cfg(unix)]
#[test]
fn a_program_says_its_version_only_when_it_starts_here() {
    let dir = tempfile::tempdir().unwrap();
    let program = script(
        dir.path(),
        "#!/bin/sh\n[ \"$1\" = version ] && echo 'gasho-senju 9.9.9'\n",
    );
    assert_eq!(says(&program, SAYS_WITHIN), Ok("gasho-senju 9.9.9".to_string()));
    // One that ends with an error, one that is no program, and one that does not answer.
    let program = script(dir.path(), "#!/bin/sh\necho 'gasho-senju 9.9.9'\nexit 3\n");
    assert!(says(&program, SAYS_WITHIN).unwrap_err().contains("起動しません"));
    fs::write(&program, "not a program").unwrap();
    assert!(says(&program, SAYS_WITHIN).unwrap_err().contains("起動しません"));
    let program = script(dir.path(), "#!/bin/sh\nexec sleep 30\n");
    let from = Instant::now();
    assert!(
        says(&program, Duration::from_millis(300))
            .unwrap_err()
            .contains("答えません")
    );
    assert!(from.elapsed() < Duration::from_secs(10));
}

/// The release's archive of this machine with `program` in it (scripts/pack.ts), and the program's name.
#[cfg(target_os = "linux")]
fn archive(program: &[u8]) -> (&'static str, &'static str, Vec<u8>) {
    (
        "gasho-senju",
        "gasho-senju-linux-x64.tar.gz",
        gasho_senju_testhub::tar_gz("gasho-senju", program, 0o755),
    )
}

#[cfg(windows)]
fn archive(program: &[u8]) -> (&'static str, &'static str, Vec<u8>) {
    (
        "gasho-senju.exe",
        "gasho-senju-windows-x64.zip",
        gasho_senju_testhub::zip("gasho-senju.exe", program),
    )
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_release_is_unpacked_beside_the_program_and_put_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let (name, file, bytes) = archive(b"the new one");
    let program = dir.path().join(name);
    fs::write(&program, "the one before").unwrap();
    let place = Installed::of(&program).unwrap();
    // It works in a folder beside the program, which is not left there.
    let work = place.work();
    assert_eq!(work, dir.path().join(".gasho-senju-update"));
    assert!(!work.exists());

    let unpacked = work.join("release");
    fs::create_dir_all(&unpacked).unwrap();
    let downloaded = work.join(file);
    fs::write(&downloaded, bytes).unwrap();
    let new = place.unpack(&downloaded, &unpacked).unwrap();
    assert_eq!(new, unpacked.join(name));
    assert_eq!(fs::read(&new).unwrap(), b"the new one");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&new).unwrap().permissions().mode() & 0o777, 0o755);
    }
    assert_eq!(fs::read(&program).unwrap(), b"the one before", "not yet");
    place.put(&unpacked).unwrap();
    assert_eq!(fs::read(&program).unwrap(), b"the new one");

    // An archive that is none, and one without the program, are refused.
    let empty = work.join("empty");
    fs::create_dir_all(&empty).unwrap();
    fs::write(&downloaded, "not an archive").unwrap();
    assert!(place.unpack(&downloaded, &empty).is_err());
    #[cfg(target_os = "linux")]
    let other = gasho_senju_testhub::tar_gz("something-else", b"x", 0o755);
    #[cfg(windows)]
    let other = gasho_senju_testhub::zip("something-else.exe", b"x");
    let without = work.join("without");
    fs::create_dir_all(&without).unwrap();
    fs::write(&downloaded, other).unwrap();
    assert!(place.unpack(&downloaded, &without).unwrap_err().contains("ありません"));
    // What cannot be put in place leaves the one there.
    assert!(place.put(&without).is_err());
    assert_eq!(fs::read(&program).unwrap(), b"the new one");
}

#[cfg(target_os = "linux")]
#[test]
fn where_the_programs_folder_may_not_be_written_to_it_cannot_be_updated_from_gasho() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("bin");
    fs::create_dir(&folder).unwrap();
    let program = folder.join("gasho-senju");
    fs::write(&program, "the one before").unwrap();
    let mode = |m: u32| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    if File::create(folder.join("probe")).is_ok() {
        eprintln!("skipped: this user (root) may write to a folder that is read-only");
        mode(0o755);
        return;
    }
    let why = Installed::of(&program).err().expect("it cannot be updated there");
    mode(0o755);
    assert!(why.contains("書き込めない"), "{why}");
    assert!(why.contains(&folder.display().to_string()), "{why}");
    assert_eq!(fs::read(&program).unwrap(), b"the one before");
    assert!(!folder.join(".gasho-senju-update").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn outside_an_app_it_cannot_be_updated_from_gasho() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("gasho-senju");
    fs::write(&program, "the program alone").unwrap();
    let why = Installed::of(&program).err().expect("it cannot be updated there");
    assert!(why.contains("Gasho Senju.app"), "{why}");
}
