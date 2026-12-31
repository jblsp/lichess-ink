//! NickelMenu requests a silent connection, but returns before association
//! and DHCP. Keep Nickel running until the reader has a route or time runs out;
//! pausing it mid-workflow leaves its wireless state inconsistent for the next
//! launch.
use super::touch::Input;
use std::fs;
use std::io::{self, BufRead};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(6);
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Sleeping,
    Down,
    Associated,
    Routed,
    Unknown,
}

// Kobo's DHCP client adds an IPv4 default route on INTERFACE. Do not count
// a USB route, a local subnet, a rejected route or signal bars alone.
fn default_route(routes: &str, interface: &str) -> bool {
    routes.lines().any(|line| {
        let mut fields = line.split_ascii_whitespace();
        fields.next() == Some(interface)
            && fields.next() == Some("00000000")
            && fields.nth(1).and_then(|s| u16::from_str_radix(s, 16).ok())
                .is_some_and(|flags| flags & 0x201 == 1) // UP, not REJECT
            && fields.nth(3) == Some("00000000")
    })
}

fn airplane_mode(settings: impl BufRead) -> bool {
    let mut preferences = false;
    for line in settings.lines().map_while(Result::ok) {
        let line = line.trim();
        if line.starts_with('[') {
            preferences = line == "[ApplicationPreferences]";
        } else if preferences && let Some(value) = line.strip_prefix("AIRPLANE_MODE=") {
            return value.eq_ignore_ascii_case("true");
        }
    }
    false
}

pub(super) struct Radio {
    interface: String,
    state_path: String,
    #[cfg(feature = "development")]
    last: Option<Link>,
}

impl Radio {
    pub(super) fn new() -> Self {
        let interface = std::env::var("INTERFACE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                // The verified Libra 2 uses wlan0 for RTL8723DS; earlier Kobo
                // drivers name their wireless interface eth0.
                if std::path::Path::new("/sys/class/net/eth0").is_dir() {
                    "eth0"
                } else {
                    "wlan0"
                }
                .into()
            });
        let state_path = format!("/sys/class/net/{interface}/operstate");
        Self {
            interface,
            state_path,
            #[cfg(feature = "development")]
            last: None,
        }
    }

    fn link(&mut self) -> Link {
        let state = fs::read_to_string(&self.state_path);
        let link = match state.as_deref().map(str::trim) {
            Err(err)
                if err.kind() == io::ErrorKind::NotFound
                    && std::path::Path::new("/sys/class/net/lo").is_dir() =>
            {
                Link::Sleeping
            }
            Ok("down" | "lowerlayerdown" | "notpresent") => Link::Down,
            Ok("up" | "unknown")
                if fs::read_to_string("/proc/net/route")
                    .is_ok_and(|data| default_route(&data, &self.interface)) =>
            {
                Link::Routed
            }
            Ok("up") => Link::Associated,
            _ => Link::Unknown,
        };
        #[cfg(feature = "development")]
        if self.last != Some(link) {
            diagnostic!("Wi-Fi link: {link:?}");
            self.last = Some(link);
        }
        link
    }

    pub(super) fn reading(&mut self, signal: Option<u8>) -> (Option<u8>, bool) {
        let link = self.link();
        (indicator(link, signal), link == Link::Routed)
    }

    pub(super) fn prepare(&mut self, input: &Input, start: Instant) -> io::Result<bool> {
        let outcome = wait_for_route(
            start + LIMIT,
            || self.link(),
            || {
                fs::File::open("/mnt/onboard/.kobo/Kobo/Kobo eReader.conf")
                    .is_ok_and(|file| airplane_mode(io::BufReader::new(file)))
            },
            |timeout| input.activity(timeout),
        )?;
        diagnostic!("Wi-Fi handoff: {outcome:?}");
        // Nickel remains in charge of any gesture that arrived during the
        // wait, including the final route lookup.
        Ok(outcome != Outcome::Cancelled && !input.activity(Duration::ZERO)?)
    }
}

// Nickel can unload the module. On this verified reader that means off,
// unlike a missing signal reading on an associated interface.
fn indicator(link: Link, signal: Option<u8>) -> Option<u8> {
    match link {
        Link::Sleeping | Link::Down => Some(0),
        _ => signal,
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Ready,
    AirplaneMode,
    Offline,
    Cancelled,
}

fn wait_for_route(
    deadline: Instant,
    mut link: impl FnMut() -> Link,
    airplane_mode: impl FnOnce() -> bool,
    mut interrupted: impl FnMut(Duration) -> io::Result<bool>,
) -> io::Result<Outcome> {
    if link() == Link::Routed {
        return Ok(Outcome::Ready);
    }
    if airplane_mode() {
        return Ok(Outcome::AirplaneMode);
    }
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Outcome::Offline);
        }
        if interrupted(Duration::ZERO)? {
            return Ok(Outcome::Cancelled);
        }
        if link() == Link::Routed {
            return Ok(Outcome::Ready);
        }
        if interrupted(left.min(POLL))? {
            return Ok(Outcome::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_live_default_route_on_the_kobo_radio_counts() {
        let route = "wlan0\t00000000 0101A8C0 0003 0 0 100 00000000 0 0 0";
        assert!(default_route(route, "wlan0"));
        assert!(!default_route(route, "eth0"));
        assert!(!default_route(&route.replace("0003", "0203"), "wlan0"));
        assert!(!default_route(&route.replace("0003", "0000"), "wlan0"));
        assert!(!default_route(
            &route.replace("100 00000000", "100 00FFFFFF"),
            "wlan0"
        ));
        assert!(!default_route("wlan0 00000000", "wlan0"));
    }

    #[test]
    fn respects_kobo_airplane_preference_only() {
        assert!(airplane_mode(
            &b"[ApplicationPreferences]\r\nAIRPLANE_MODE=true\r\n"[..]
        ));
        assert!(!airplane_mode(
            &b"[Other]\nAIRPLANE_MODE=true\n[ApplicationPreferences]\nAIRPLANE_MODE=false"[..]
        ));
    }

    #[test]
    fn waits_past_association_for_dhcp_but_not_after_cancel_or_expiry() {
        let mut states = [Link::Sleeping, Link::Down, Link::Associated, Link::Routed].into_iter();
        let end = Instant::now() + LIMIT;
        assert_eq!(
            wait_for_route(end, || states.next().unwrap(), || false, |_| Ok(false)).unwrap(),
            Outcome::Ready
        );
        assert!(states.next().is_none());
        assert_eq!(
            wait_for_route(end, || Link::Down, || false, |_| Ok(true)).unwrap(),
            Outcome::Cancelled
        );
        assert_eq!(
            wait_for_route(
                Instant::now(),
                || Link::Down,
                || false,
                |_| panic!("expired")
            )
            .unwrap(),
            Outcome::Offline
        );
    }

    #[test]
    fn connected_and_airplane_launches_do_not_wait() {
        let end = Instant::now() + LIMIT;
        assert_eq!(
            wait_for_route(
                end,
                || Link::Routed,
                || panic!("already connected"),
                |_| panic!("wait")
            )
            .unwrap(),
            Outcome::Ready
        );
        assert_eq!(
            wait_for_route(end, || Link::Sleeping, || true, |_| panic!("wait")).unwrap(),
            Outcome::AirplaneMode
        );
    }

    #[test]
    fn sleeping_radio_is_off_but_missing_signal_is_not_disconnection() {
        assert_eq!(indicator(Link::Sleeping, None), Some(0));
        assert_eq!(indicator(Link::Down, Some(75)), Some(0));
        assert_eq!(indicator(Link::Unknown, None), None);
        assert_eq!(indicator(Link::Associated, None), None);
        assert_eq!(indicator(Link::Routed, Some(75)), Some(75));
    }
}
