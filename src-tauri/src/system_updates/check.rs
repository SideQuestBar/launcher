// SPDX-License-Identifier: GPL-3.0-or-later
//! Which updates the operating system has pending, asked as the unprivileged
//! user the launcher runs as. Every package manager is pointed at a copy of
//! its metadata in the launcher's cache, so a check never touches - or locks -
//! the system's own databases. Installing is another matter: see the module.

use crate::util::sanitize_child_env;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Refreshing the metadata on a slow line; a check runs on its own thread.
const TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    /// Arch Linux, CachyOS, ….
    Arch,
    Fedora,
    /// Debian, Ubuntu, ….
    Debian,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub name: String,
    /// The installed version, when the package manager says.
    pub from: Option<String>,
    pub to: String,
    #[serde(default)]
    pub security: bool,
}

/// What a check found. `security` is `None` where the distro doesn't mark
/// security updates (Arch).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending {
    pub packages: Vec<Package>,
    pub security: Option<usize>,
}

/// `os_release` is the text of `/etc/os-release`.
fn family_of(os_release: &str, ostree: bool) -> Option<Family> {
    let field = |name: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
            .map(|v| v.trim_matches(['"', '\'']).to_lowercase())
            .unwrap_or_default()
    };
    let id = field("ID");
    // An image is replaced as a whole; there are no packages to upgrade.
    if ostree || id == "steamos" {
        return None;
    }
    let like = field("ID_LIKE");
    let is = |name: &str| id == name || like.split_whitespace().any(|l| l == name);
    if is("arch") {
        Some(Family::Arch)
    } else if is("debian") || is("ubuntu") {
        Some(Family::Debian)
    } else if is("fedora") {
        Some(Family::Fedora)
    } else {
        None
    }
}

/// This machine's distro family; `None` when its updates aren't supported.
pub fn family() -> Option<Family> {
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    family_of(&os_release, Path::new("/run/ostree-booted").exists())
}

/// Runs `cmd` to its end and returns its exit code and output. Unlike
/// [`crate::util::run_with_timeout`], copes with more output than a pipe holds.
fn run(cmd: &mut Command, timeout: Duration) -> Result<(i32, String), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    sanitize_child_env(cmd);
    let mut child = cmd
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{name} is not installed"),
            _ => format!("cannot run {name}: {e}"),
        })?;
    let pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut out);
        }
        String::from_utf8_lossy(&out).into_owned()
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} timed out"));
            }
            Err(e) => return Err(format!("{name}: {e}")),
        }
    };
    let output = reader.join().unwrap_or_default();
    Ok((status.code().unwrap_or(-1), output))
}

/// `checkupdates`: `mesa 1:26.2.1-1 -> 1:26.2.2-1`.
fn parse_checkupdates(output: &str) -> Vec<Package> {
    output
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (name, from, arrow, to) = (f.next()?, f.next()?, f.next()?, f.next()?);
            (arrow == "->").then(|| Package {
                name: name.into(),
                from: Some(from.into()),
                to: to.into(),
                security: false,
            })
        })
        .collect()
}

/// `apt-get -s upgrade`:
/// `Inst dpkg [1.22.6ubuntu6.6] (1.22.6ubuntu6.7 Ubuntu:24.04/noble-security [amd64])`,
/// without the `[…]` for a package that is new.
fn parse_apt(output: &str) -> Vec<Package> {
    output
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("Inst ")?;
            let (name, rest) = rest.split_once(' ')?;
            let (before, offered) = rest.split_once('(')?;
            let from = before.trim().trim_start_matches('[').trim_end_matches(']');
            let (to, origin) = offered.split_once(' ')?;
            Some(Package {
                name: name.into(),
                from: (!from.is_empty()).then(|| from.into()),
                to: to.into(),
                security: origin.contains("-security") || origin.contains("Debian-Security"),
            })
        })
        .collect()
}

/// `name version` per line, from `dnf repoquery` and `rpm -qa`.
fn parse_rows(output: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = output
        .lines()
        .filter_map(|l| l.trim().split_once(' '))
        .map(|(name, version)| (name.to_string(), version.to_string()))
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

fn check_arch(cache: &Path) -> Result<Pending, String> {
    let (code, output) = run(
        Command::new("checkupdates")
            .arg("--nocolor")
            .env("CHECKUPDATES_DB", cache.join("pacman")),
        TIMEOUT,
    )
    .map_err(|e| match e.contains("not installed") {
        true => format!("{e} (package pacman-contrib)"),
        false => e,
    })?;
    match code {
        0 => Ok(Pending {
            packages: parse_checkupdates(&output),
            security: None,
        }),
        2 => Ok(Pending::default()),
        _ => Err("checkupdates cannot fetch the package databases".into()),
    }
}

fn check_debian(cache: &Path) -> Result<Pending, String> {
    let (lists, archives) = (cache.join("apt/lists"), cache.join("apt/cache"));
    for dir in [&lists.join("partial"), &archives.join("archives/partial")] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let apt = |args: &[&str]| {
        let mut cmd = Command::new("apt-get");
        cmd.arg("-o")
            .arg(format!("Dir::State::Lists={}", lists.display()))
            .arg("-o")
            .arg(format!("Dir::Cache={}", archives.display()))
            .args(["-o", "Debug::NoLocking=1"])
            .args(args);
        run(&mut cmd, TIMEOUT)
    };
    // By default, a mirror that can't be reached is only a warning.
    if apt(&["-q", "-o", "APT::Update::Error-Mode=any", "update"])?.0 != 0 {
        return Err("apt-get cannot fetch the package lists".into());
    }
    let (code, output) = apt(&["-s", "upgrade", "--with-new-pkgs"])?;
    if code != 0 {
        return Err("apt-get cannot work out the upgrade".into());
    }
    let packages = parse_apt(&output);
    Ok(Pending {
        security: Some(packages.iter().filter(|p| p.security).count()),
        packages,
    })
}

fn check_fedora() -> Result<Pending, String> {
    const FORMAT: &str = "%{name} %{evr}\n";
    let query = |extra: &[&str]| {
        let (code, output) = run(
            Command::new("dnf")
                .args(["-q", "repoquery", "--upgrades", "--queryformat", FORMAT])
                .args(extra),
            TIMEOUT,
        )?;
        match code {
            0 => Ok(parse_rows(&output)),
            _ => Err("dnf cannot fetch the package metadata".to_string()),
        }
    };
    let pending = query(&["--refresh"])?;
    if pending.is_empty() {
        return Ok(Pending {
            packages: Vec::new(),
            security: Some(0),
        });
    }
    let security = query(&["--security"])?;
    let installed: HashMap<String, String> = run(
        Command::new("rpm").args(["-qa", "--queryformat", "%{NAME} %{VERSION}-%{RELEASE}\n"]),
        TIMEOUT,
    )
    .map(|(_, output)| parse_rows(&output).into_iter().collect())
    .unwrap_or_default();
    let packages: Vec<Package> = pending
        .into_iter()
        .map(|(name, to)| Package {
            from: installed.get(&name).cloned(),
            security: security.iter().any(|(n, _)| *n == name),
            name,
            to,
        })
        .collect();
    Ok(Pending {
        security: Some(packages.iter().filter(|p| p.security).count()),
        packages,
    })
}

/// Asks the distro's mirrors what is pending. Takes seconds to minutes.
/// `cache` is a folder of the launcher's own.
pub fn pending(family: Family, cache: &Path) -> Result<Pending, String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    match family {
        Family::Arch => check_arch(cache),
        Family::Debian => check_debian(cache),
        Family::Fedora => check_fedora(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_family_comes_from_id_and_id_like() {
        let of = |text: &str| family_of(text, false);
        assert_eq!(of("ID=cachyos\nID_LIKE=arch\n"), Some(Family::Arch));
        assert_eq!(of("ID=arch\n"), Some(Family::Arch));
        assert_eq!(of("ID=ubuntu\nID_LIKE=debian\n"), Some(Family::Debian));
        assert_eq!(
            of("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            Some(Family::Debian)
        );
        assert_eq!(of("ID=fedora\n"), Some(Family::Fedora));
        assert_eq!(
            of("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"),
            None
        );
        assert_eq!(of(""), None);
    }

    #[test]
    fn image_based_systems_have_no_packages_to_upgrade() {
        assert_eq!(family_of("ID=steamos\nID_LIKE=arch\n", false), None);
        assert_eq!(family_of("ID=fedora\n", true), None);
    }

    #[test]
    fn checkupdates_lines_are_parsed_and_noise_is_not() {
        let got = parse_checkupdates("mesa 1:26.2.1-1 -> 1:26.2.2-1\n:: something else\n\n");
        assert_eq!(
            got,
            [Package {
                name: "mesa".into(),
                from: Some("1:26.2.1-1".into()),
                to: "1:26.2.2-1".into(),
                security: false,
            }]
        );
    }

    #[test]
    fn apt_simulation_names_versions_and_security() {
        let got = parse_apt(
            "NOTE: This is only a simulation!\n\
             Inst dpkg [1.22.6ubuntu6.6] (1.22.6ubuntu6.7 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])\n\
             Inst linux-image-6.8.0-90 (6.8.0-90.91 Ubuntu:24.04/noble-updates [amd64])\n\
             Inst openssl [3.5.1-1] (3.5.4-1~deb13u1 Debian-Security:13/stable-security [amd64])\n\
             Conf dpkg (1.22.6ubuntu6.7 Ubuntu:24.04/noble-updates [amd64])\n",
        );
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].from.as_deref(), Some("1.22.6ubuntu6.6"));
        assert_eq!(got[0].to, "1.22.6ubuntu6.7");
        assert!(got[0].security);
        assert_eq!(got[1].from, None);
        assert!(!got[1].security);
        assert!(got[2].security);
    }

    // By default `apt-get update` ends with 0 when it reaches no mirror at
    // all: the station then said "0 pending, checked just now".
    #[test]
    #[serial]
    fn a_check_without_a_network_is_an_error_on_debian() {
        let dir = tempfile::tempdir().unwrap();
        let apt = dir.path().join("apt-get");
        let offline = "#!/bin/sh\ncase \"$*\" in\n*Error-Mode=any*update) exit 100 ;;\nesac\n";
        std::fs::write(&apt, offline).unwrap();
        std::fs::set_permissions(&apt, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        std::env::set_var("PATH", format!("{}:{path}", dir.path().display()));
        let checked = check_debian(&dir.path().join("cache"));
        std::env::set_var("PATH", path);
        assert_eq!(
            checked.unwrap_err(),
            "apt-get cannot fetch the package lists"
        );
    }

    #[test]
    fn dnf_rows_are_sorted_and_deduplicated() {
        assert_eq!(
            parse_rows("zlib 1.3-2\nbash 5.3-1\nbash 5.3-1\n\nnoise\n"),
            [
                ("bash".to_string(), "5.3-1".to_string()),
                ("zlib".to_string(), "1.3-2".to_string())
            ]
        );
    }

    #[test]
    fn a_missing_program_and_large_output_are_handled() {
        let missing = run(&mut Command::new("no-such-program-xyz"), TIMEOUT);
        assert_eq!(missing.unwrap_err(), "no-such-program-xyz is not installed");
        // More than a pipe holds.
        let (code, out) = run(
            Command::new("sh").args(["-c", "head -c 300000 /dev/zero | tr '\\0' x; exit 3"]),
            TIMEOUT,
        )
        .unwrap();
        assert_eq!((code, out.len()), (3, 300_000));
        let slow = run(Command::new("sleep").arg("30"), Duration::from_millis(200));
        assert_eq!(slow.unwrap_err(), "sleep timed out");
    }
}
