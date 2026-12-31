use super::wifi::Radio;
use lichess_ink::{StatusLine, device_status};
use std::io::{self, Error, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::time::Duration;

pub(super) fn sample(radio: &mut Radio) -> (StatusLine, bool) {
    let mut status = StatusLine {
        time: device_status::clock().map(|(h, m, _)| (h, m)),
        #[cfg(target_os = "linux")]
        battery: linux::battery(),
        #[cfg(target_os = "linux")]
        wifi: linux::wifi(),
        ..StatusLine::EMPTY
    };
    let (wifi, routed) = radio.reading(status.wifi);
    status.wifi = wifi;
    (status, routed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Update {
    pub(super) status: StatusLine,
    pub(super) routed: bool,
}

impl Update {
    fn disconnected(mut self, _err: io::Error) -> Self {
        diagnostic!("Status monitor unavailable: {:?}", _err.kind());
        self.status.wifi = None;
        self.routed = false;
        self
    }

    pub(super) fn start(self, radio: Radio) -> (Self, Option<Monitor>) {
        match Monitor::start(self.status, self.routed, radio) {
            Ok(monitor) => (self, Some(monitor)),
            Err(err) => (self.disconnected(err), None),
        }
    }

    pub(super) fn refresh(&mut self, monitor: &mut Option<Monitor>) {
        let Some(active) = monitor else { return };
        *self = match active.take() {
            Ok(update) => update,
            Err(err) => {
                *monitor = None;
                self.disconnected(err)
            }
        };
    }
}

pub(super) struct Monitor {
    pub(super) wake: UnixStream,
    rx: Receiver<Update>,
}

impl Monitor {
    fn start(initial: StatusLine, routed: bool, mut radio: Radio) -> io::Result<Self> {
        Self::observe(
            initial,
            routed,
            std::iter::repeat_with(move || {
                std::thread::sleep(Duration::from_secs(1));
                let (status, routed) = sample(&mut radio);
                Update { status, routed }
            }),
        )
    }

    fn observe(
        initial: StatusLine,
        initial_routed: bool,
        samples: impl Iterator<Item = Update> + Send + 'static,
    ) -> io::Result<Self> {
        let (wake, mut notify) = UnixStream::pair()?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("device-readings".into())
            .spawn(move || {
                let mut last = Update {
                    status: initial,
                    routed: initial_routed,
                };
                for next in samples {
                    if next == last {
                        continue;
                    }
                    match tx.try_send(next) {
                        Ok(()) => {
                            if notify.write_all(&[1]).is_err() {
                                break;
                            }
                            last = next;
                        }
                        Err(TrySendError::Full(_)) => continue,
                        Err(TrySendError::Disconnected(_)) => break,
                    }
                }
            })?;
        // The UI process lives for one session. Its exit cancels even a
        // blocked sysfs read without waiting for a join on the input path.
        Ok(Self { wake, rx })
    }

    fn take(&mut self) -> io::Result<Update> {
        self.wake.read_exact(&mut [0])?;
        self.rx.try_recv().map_err(Error::other)
    }
}

/// Approximate four signal bands. Quantizing avoids a redraw for every dBm.
#[cfg(any(target_os = "linux", test))]
fn wifi_strength(dbm: isize) -> Option<u8> {
    match dbm {
        -100..=-81 => Some(25),
        -80..=-71 => Some(50),
        -70..=-61 => Some(75),
        -60..=-1 => Some(100),
        _ => None,
    }
}

// Wireless Extensions prints a trailing dot on freshly updated values.
// The Libra 2's RTL8723DS can report either dBm or percent. With the dBm
// flag, Linux prints the unassociated driver's zero byte as 0 - 256.
#[cfg(any(target_os = "linux", test))]
fn wireless_signal(data: &str) -> Option<u8> {
    data.lines()
        .skip(2)
        .filter_map(|line| {
            let (name, fields) = line.split_once(':')?;
            if name.trim().is_empty() {
                return None;
            }
            let mut fields = fields.split_whitespace();
            let status = fields.next()?;
            u16::from_str_radix(status, 16).ok()?;
            let link = fields.next()?.trim_end_matches('.').parse::<u8>().ok()?;
            let level = fields.next()?.trim_end_matches('.').parse().ok()?;
            let percent = match level {
                -256 if link == 0 => 0,
                0..=100 => (level as u8).div_ceil(25) * 25,
                _ => wifi_strength(level)?,
            };
            Some(percent)
        })
        .max()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs;
    pub(super) fn battery() -> Option<u8> {
        fs::read_dir("/sys/class/power_supply")
            .ok()?
            .flatten()
            .find_map(|item| {
                let dir = item.path();
                if fs::read_to_string(dir.join("type")).ok()?.trim() != "Battery" {
                    return None;
                }
                fs::read_to_string(dir.join("capacity"))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
                    .filter(|&n| n <= 100)
            })
    }
    pub(super) fn wifi() -> Option<u8> {
        let data = fs::read_to_string("/proc/net/wireless").ok()?;
        wireless_signal(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wireless_level_accepts_both_realtek_units_and_unassociated_zero() {
        for (row, expected) in [
            ("wlan0: 0000 100. 76. 0.", Some(100)),
            ("eth0: 0000 99 52 0", Some(75)),
            ("eth0: 0000 70. -71. -95.", Some(50)),
            ("eth0: 0000 32 -85 -95", Some(25)),
            ("wlan0: 0000 0. 0. 0.", Some(0)),
            ("wlan0: 0000 0. -256. -256.", Some(0)),
            ("wlan0: 0000 70. 255. 0.", None),
            ("wlan0: 0000 70. bad 0.", None),
            ("", None),
        ] {
            let data = format!("Inter-| sta-| Quality\n face | tus | link level noise\n {row}");
            assert_eq!(wireless_signal(&data), expected, "{row}");
        }
    }
    #[test]
    fn monitor_eof_drops_its_descriptor_and_keeps_non_radio_readings() {
        let status = StatusLine {
            wifi: Some(75),
            battery: Some(42),
            time: Some((9, 15)),
            ..StatusLine::EMPTY
        };
        let mut last = Update {
            status,
            routed: true,
        };
        let mut monitor = Some(Monitor::observe(status, true, std::iter::empty()).unwrap());
        last.refresh(&mut monitor);
        assert!(monitor.is_none());
        assert!(!last.routed);
        assert_eq!(
            last.status,
            StatusLine {
                wifi: None,
                ..status
            }
        );
    }

    #[test]
    fn first_launch_offline_then_connected_notifies_once_per_change() {
        let (tx, rx) = mpsc::channel();
        let offline = StatusLine {
            wifi: Some(0),
            ..StatusLine::EMPTY
        };
        let connected = StatusLine {
            wifi: Some(75),
            ..offline
        };
        let mut monitor = Monitor::observe(offline, false, rx.into_iter()).unwrap();
        monitor
            .wake
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        tx.send(Update {
            status: offline,
            routed: false,
        })
        .unwrap();
        tx.send(Update {
            status: connected,
            routed: true,
        })
        .unwrap();
        assert_eq!(
            monitor.take().unwrap(),
            Update {
                status: connected,
                routed: true
            }
        );
        tx.send(Update {
            status: connected,
            routed: true,
        })
        .unwrap();
        tx.send(Update {
            status: offline,
            routed: false,
        })
        .unwrap();
        assert_eq!(
            monitor.take().unwrap(),
            Update {
                status: offline,
                routed: false
            }
        );
    }
}
