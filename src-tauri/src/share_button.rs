// SPDX-License-Identifier: GPL-3.0-or-later
//! The Share button of Xbox controllers as the screenshot button.
//!
//! xpadneo doesn't report Share on the gamepad device (so gilrs never sees
//! it): it sends `KEY_F12` from a separate "<controller> Keyboard" input
//! device. The machine setup hides that device from the desktop
//! (`LIBINPUT_IGNORE_DEVICE`, so F12 never reaches Steam or the game) and tags
//! it `uaccess` so the session user can read it; this thread reads it
//! directly from `/dev/input`. Devices are rescanned every few seconds, since
//! controllers come and go. Only active with player sign-in enabled.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RESCAN_EVERY: Duration = Duration::from_secs(3);
const EV_KEY: u16 = 1;
const KEY_F12: u16 = 88;

/// Same match as the setup script's udev rule (`*Controller Keyboard`).
pub fn is_share_keyboard(name: &str) -> bool {
    name.trim_end().ends_with("Controller Keyboard")
}

/// (type, code, value) of one `struct input_event`.
pub fn parse_event(buf: &[u8]) -> Option<(u16, u16, i32)> {
    let off = std::mem::size_of::<libc::timeval>();
    if buf.len() < off + 8 {
        return None;
    }
    let u16_at = |i: usize| u16::from_ne_bytes([buf[i], buf[i + 1]]);
    let value = i32::from_ne_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]);
    Some((u16_at(off), u16_at(off + 2), value))
}

/// A press (not the release or key-repeat) of the Share key.
pub fn is_share_press(event: (u16, u16, i32)) -> bool {
    event == (EV_KEY, KEY_F12, 1)
}

/// `/dev/input/eventN` of every Share keyboard currently connected.
fn share_devices(sys: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(sys) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let node = e.file_name().to_string_lossy().into_owned();
            if !node.starts_with("event") {
                return None;
            }
            let name = std::fs::read_to_string(e.path().join("device/name")).ok()?;
            is_share_keyboard(&name).then(|| PathBuf::from("/dev/input").join(node))
        })
        .collect()
}

pub fn spawn(app: tauri::AppHandle, shutdown: Arc<AtomicBool>) {
    let open: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
    let spawned = std::thread::Builder::new()
        .name("share-button".into())
        .spawn(move || {
            log::info!(
                "share button: watching for a \"… Controller Keyboard\" input device (xpadneo)"
            );
            let mut denied: HashSet<PathBuf> = HashSet::new();
            while !shutdown.load(Ordering::Relaxed) {
                for dev in share_devices(Path::new("/sys/class/input")) {
                    if crate::util::lock_or_recover(&open).contains(&dev) {
                        continue;
                    }
                    match std::fs::File::open(&dev) {
                        Ok(file) => {
                            log::info!("share button: reading {}", dev.display());
                            denied.remove(&dev);
                            crate::util::lock_or_recover(&open).insert(dev.clone());
                            read_device(file, dev, app.clone(), Arc::clone(&open));
                        }
                        Err(e) => {
                            if denied.insert(dev.clone()) {
                                log::warn!(
                                    "share button: cannot read {} ({e}) - the controller udev \
                                     rule of setup-machine.sh grants access to it",
                                    dev.display()
                                );
                            }
                        }
                    }
                }
                std::thread::sleep(RESCAN_EVERY);
            }
        });
    if let Err(e) = spawned {
        log::error!("share button: cannot spawn the reader thread: {e}");
    }
}

fn read_device(
    mut file: std::fs::File,
    dev: PathBuf,
    app: tauri::AppHandle,
    open: Arc<Mutex<HashSet<PathBuf>>>,
) {
    let _ = std::thread::Builder::new()
        .name("share-button-dev".into())
        .spawn(move || {
            let mut buf = vec![0u8; std::mem::size_of::<libc::input_event>()];
            while file.read_exact(&mut buf).is_ok() {
                if parse_event(&buf).is_some_and(is_share_press) {
                    log::info!("share button: pressed on {}", dev.display());
                    crate::remote::request_screenshot(&app);
                }
            }
            log::info!("share button: {} disconnected", dev.display());
            crate::util::lock_or_recover(&open).remove(&dev);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut buf = vec![0u8; std::mem::size_of::<libc::timeval>()];
        buf.extend_from_slice(&kind.to_ne_bytes());
        buf.extend_from_slice(&code.to_ne_bytes());
        buf.extend_from_slice(&value.to_ne_bytes());
        buf
    }

    #[test]
    fn decodes_input_events() {
        assert_eq!(
            std::mem::size_of::<libc::input_event>(),
            event(0, 0, 0).len()
        );
        assert_eq!(parse_event(&event(1, 88, 1)), Some((1, 88, 1)));
        assert_eq!(parse_event(&[0u8; 4]), None);
    }

    #[test]
    fn only_a_share_press_counts() {
        assert!(is_share_press((EV_KEY, KEY_F12, 1)));
        assert!(!is_share_press((EV_KEY, KEY_F12, 0)), "release");
        assert!(!is_share_press((EV_KEY, KEY_F12, 2)), "auto-repeat");
        assert!(!is_share_press((EV_KEY, 87, 1)), "F11");
        assert!(!is_share_press((4, KEY_F12, 1)), "EV_MSC");
    }

    #[test]
    fn matches_the_xpadneo_keyboard_device() {
        assert!(is_share_keyboard("Xbox Wireless Controller Keyboard\n"));
        assert!(!is_share_keyboard("Xbox Wireless Controller"));
        assert!(!is_share_keyboard("AT Translated Set 2 keyboard"));
    }

    #[test]
    fn finds_share_keyboards_in_sysfs() {
        let dir = tempfile::TempDir::new().unwrap();
        for (node, name) in [
            ("event3", "Xbox Wireless Controller Keyboard\n"),
            ("event4", "Xbox Wireless Controller\n"),
            ("input9", "Xbox Wireless Controller Keyboard\n"),
        ] {
            let d = dir.path().join(node).join("device");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("name"), name).unwrap();
        }
        assert_eq!(
            share_devices(dir.path()),
            [PathBuf::from("/dev/input/event3")]
        );
    }
}
