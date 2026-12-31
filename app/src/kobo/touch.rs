use super::device::SCREEN;
use lichess_ink::{Application, Gesture, InputToken, Interaction, Point, Screen};
use std::fs::File;
use std::io::{self, Error, Read};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

// Libra 2 revisions enumerate the touchscreen and keys in different orders.
// Some put power and page buttons on the same node, others split them.
struct Devices<T> {
    touch: Option<T>,
    // Group by node, so a combined device is sampled and drained only once.
    keys: [Option<Keys<T>>; 3],
}

impl<T> Default for Devices<T> {
    fn default() -> Self {
        Self {
            touch: None,
            keys: [None, None, None],
        }
    }
}

struct Keys<T> {
    file: T,
    power: bool,
    cover: bool,
    polled_pages: Option<u8>,
}

impl<T> Devices<T> {
    fn add(&mut self, device: T, axes: u64, keys: [u32; 8]) -> io::Result<()> {
        let has = |code: u16| keys[code as usize / 32] & (1 << (code % 32)) != 0;
        let pages = has(KEY_PAGE_PREVIOUS) && has(KEY_PAGE_NEXT);
        let power = has(KEY_POWER);
        let cover = has(KEY_SLEEP_COVER) || has(KEY_SLEEP_COVER_ALT);
        if (axes >> 53) & 3 == 3 {
            if pages || power || cover || self.touch.is_some() {
                return Err(Error::other("cannot isolate a single touchscreen"));
            }
            self.touch = Some(device);
        } else if pages || power || cover {
            let index = if pages {
                0
            } else if power {
                1
            } else {
                2
            };
            if self.keys[index].is_some() {
                return Err(Error::other("ambiguous key devices"));
            }
            self.keys[index] = Some(Keys {
                file: device,
                power,
                cover,
                polled_pages: None,
            });
        }
        Ok(())
    }

    fn validate(&self) -> io::Result<()> {
        if self.keys.iter().flatten().filter(|node| node.power).count() != 1 {
            return Err(Error::other("cannot isolate a power key"));
        }
        Ok(())
    }
}

fn capabilities(file: &File) -> io::Result<(u64, [u32; 8])> {
    let mut axes = 0u64;
    let mut keys = [0u32; 8];
    // SAFETY: EVIOCGBIT(EV_ABS, 8) and EVIOCGBIT(EV_KEY, 32) encode the
    // respective output buffer sizes. The key mask covers codes 0..=255.
    unsafe {
        if libc::ioctl(file.as_raw_fd(), 0x8008_4523u32 as _, &mut axes) < 0
            || libc::ioctl(file.as_raw_fd(), 0x8020_4521u32 as _, keys.as_mut_ptr()) < 0
        {
            return Err(Error::last_os_error());
        }
    }
    Ok((axes, keys))
}

const KEY_POWER: u16 = 116;
pub(super) const KEY_PAGE_PREVIOUS: u16 = 193;
pub(super) const KEY_PAGE_NEXT: u16 = 194;
const KEY_SLEEP_COVER: u16 = 59;
const KEY_SLEEP_COVER_ALT: u16 = 35;
// Firmware 4.38.23852 libnickel PowerKeyFilter starts a 750 ms timer for a
// held power key and calls N3PowerWorkflowManager::powerOff(false); releasing
// earlier calls toggleSleep. Match that threshold on the Kobo adapter.
const POWER_HOLD: Duration = Duration::from_millis(750);
// Nickel's libkeys grabs the keys node, so KEY_POWER events do not reach our
// fd. Sample the kernel key bitmap instead, which EVIOCGKEY reads regardless
// of another client's grab.
const POWER_POLL: Duration = Duration::from_millis(20);
const KEY_STATE_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PowerEvent {
    Sleep,
    PowerOff,
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Press(Point),
    Tap(Point),
    Drag { from: Point, at: Point },
    Drop { from: Point, at: Point },
    TouchCancel,
    Button(u16),
    Power(PowerEvent),
    Status,
    Account,
    Engine,
    Settings,
}

#[derive(Default)]
pub(super) struct Wakeups<'a> {
    pub(super) status: Option<&'a UnixStream>,
    pub(super) account: Option<&'a UnixStream>,
    pub(super) engine: Option<&'a UnixStream>,
    pub(super) settings: Option<&'a UnixStream>,
}

#[derive(Default)]
struct PowerButton {
    down: Option<Instant>,
    fired: bool,
}

impl PowerButton {
    fn update(&mut self, pressed: bool, now: Instant) -> Option<PowerEvent> {
        if pressed {
            let since = *self.down.get_or_insert(now);
            if !self.fired && now.saturating_duration_since(since) >= POWER_HOLD {
                self.fired = true;
                return Some(PowerEvent::PowerOff);
            }
            return None;
        }
        self.down.take()?;
        if std::mem::replace(&mut self.fired, false) {
            return None;
        }
        // A late observation of release must not turn a short press into a
        // shutdown. Only seeing the key still held through POWER_HOLD does.
        Some(PowerEvent::Sleep)
    }

    fn wait(&self, now: Instant) -> Duration {
        self.down
            .filter(|_| !self.fired)
            .map_or(POWER_POLL, |since| {
                POWER_HOLD
                    .saturating_sub(now.saturating_duration_since(since))
                    .min(POWER_POLL)
            })
            .max(Duration::from_millis(1))
    }
}

fn poll_timeout(now: Instant, power: Option<Duration>, deadline: Option<Instant>) -> i32 {
    let remaining = deadline.map(|end| end.saturating_duration_since(now));
    let Some(wait) = power.into_iter().chain(remaining).min() else {
        return -1;
    };
    wait.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32
}

fn key_state(file: &File) -> io::Result<[u8; KEY_STATE_BYTES]> {
    let mut bits = [0u8; KEY_STATE_BYTES];
    // SAFETY: EVIOCGKEY copies at most the 32-byte buffer and does not require
    // ownership of the device grab.
    let request = (2u32 << 30) | ((KEY_STATE_BYTES as u32) << 16) | ((b'E' as u32) << 8) | 0x18;
    if unsafe { libc::ioctl(file.as_raw_fd(), request as _, bits.as_mut_ptr()) } < 0 {
        return Err(Error::last_os_error());
    }
    Ok(bits)
}

fn held(bits: &[u8; KEY_STATE_BYTES], code: u16) -> bool {
    bits[code as usize / 8] & (1 << (code % 8)) != 0
}

// Both page keys occupy the same byte. Emit only rising edges, never repeats.
fn page_press(previous: &mut u8, bits: &[u8; KEY_STATE_BYTES]) -> Option<Event> {
    let current = bits[KEY_PAGE_PREVIOUS as usize / 8];
    let pressed = current & !*previous;
    *previous = current;
    [KEY_PAGE_PREVIOUS, KEY_PAGE_NEXT]
        .into_iter()
        .find(|code| pressed & (1 << (code % 8)) != 0)
        .map(Event::Button)
}

#[derive(Debug, PartialEq)]
enum ContactEvent {
    Press(Point),
    Tap(Point),
    Drag { from: Point, at: Point },
    Drop { from: Point, at: Point },
    Cancel,
}

// Linux ARM32 evdev wire format, independent of libc time_t.
fn decode_event(event: &[u8]) -> (u16, u16, i32) {
    let kind = u16::from_le_bytes([event[8], event[9]]);
    let code = u16::from_le_bytes([event[10], event[11]]);
    let value = i32::from_le_bytes(event[12..].try_into().unwrap());
    (kind, code, value)
}

pub(super) struct Input {
    touch: File,
    keys: [Option<Keys<File>>; 3],
    power_button: PowerButton,
    contact: Contact,
    token: Option<InputToken>,
}

impl Input {
    pub(super) fn open() -> io::Result<Self> {
        let mut devices = Devices::default();
        for entry in std::fs::read_dir("/dev/input")? {
            let entry = entry?;
            if !entry.file_name().as_encoded_bytes().starts_with(b"event") {
                continue;
            }
            let path = entry.path();
            let probe = File::open(&path).and_then(|file| {
                let (axes, keys) = capabilities(&file)?;
                Ok((file, axes, keys))
            });
            match probe {
                Ok((file, axes, keys)) => {
                    diagnostic!("Input device: axes={axes:#018x} keys={keys:x?}");
                    devices.add(file, axes, keys)?;
                }
                Err(_err) => diagnostic!("Input probe failed: {:?}", _err.kind()),
            }
        }
        devices.validate()?;
        let touch = devices
            .touch
            .ok_or_else(|| Error::other("no multitouch device"))?;
        Ok(Self {
            touch,
            keys: devices.keys,
            power_button: PowerButton::default(),
            contact: Contact::default(),
            token: None,
        })
    }

    // While Nickel is connecting, observe without grabbing or consuming
    // events. New input belongs to Nickel and cancels a delayed takeover.
    pub(super) fn activity(&self, timeout: Duration) -> io::Result<bool> {
        self.activity_with(timeout, key_state)
    }

    fn activity_with(
        &self,
        timeout: Duration,
        mut state: impl FnMut(&File) -> io::Result<[u8; KEY_STATE_BYTES]>,
    ) -> io::Result<bool> {
        let end = Instant::now() + timeout;
        let [pages, power, cover] = self
            .keys
            .each_ref()
            .map(|node| node.as_ref().map(|n| &n.file));
        let mut fds = [Some(&self.touch), pages, power, cover].map(|file| libc::pollfd {
            fd: file.map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        });
        loop {
            // Nickel's grab can hide events even before takeover. A held key
            // also vetoes launch when the press predates opening the node.
            for node in self.keys.iter().flatten() {
                let bits = state(&node.file)?;
                if [
                    KEY_POWER,
                    KEY_PAGE_PREVIOUS,
                    KEY_PAGE_NEXT,
                    KEY_SLEEP_COVER,
                    KEY_SLEEP_COVER_ALT,
                ]
                .into_iter()
                .any(|code| held(&bits, code))
                {
                    return Ok(true);
                }
            }
            let now = Instant::now();
            let ms = poll_timeout(now, Some(POWER_POLL), Some(end));
            // SAFETY: the input nodes stay open throughout this bounded poll.
            match unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) } {
                -1 => return Err(Error::last_os_error()),
                0 if now < end => continue,
                n => return Ok(n != 0),
            }
        }
    }

    /// Dense UI exits recheck touch safety after framebuffer writes. Never
    /// consumes pending input: an active contact or queued event vetoes the
    /// single full waveform so the next event loop iteration still sees it.
    pub(super) fn safe_for_ui_clean(&self) -> io::Result<bool> {
        if self.contact.start.is_some() || self.contact.id.is_some() {
            return Ok(false);
        }
        Ok(!self.activity(Duration::ZERO)?)
    }

    pub(super) fn begin_press(
        &mut self,
        app: &mut Application,
        screen: Screen,
        point: Point,
        inverted: bool,
    ) -> bool {
        let press = app.begin_press(screen, point);
        self.contact.button = press.button.map(|button| (button, inverted));
        self.contact.allow_drop = press.token.is_board();
        self.contact.preview =
            self.contact.allow_drop && app.navigation.shows_analysis() && app.analysis.annotating();
        self.token = Some(press.token);
        if self.contact.preview {
            return self.drag(app, screen, point, point);
        }
        self.contact.button.is_some()
    }

    pub(super) fn drag(
        &self,
        app: &mut Application,
        screen: Screen,
        from: Point,
        at: Point,
    ) -> bool {
        self.token.as_ref().is_some_and(|token| {
            app.deliver(&screen, token.clone(), Gesture::Drag { from, at })
                .interaction
                != Interaction::Ignored
        })
    }

    pub(super) fn cancel(&mut self, app: &mut Application) {
        self.token = None;
        app.cancel_contact();
    }

    pub(super) fn revalidate(&mut self, app: &mut Application, screen: Screen) {
        if self
            .token
            .as_ref()
            .is_some_and(|token| !app.press_valid(screen, token))
        {
            self.contact.cancelled = true;
            self.cancel(app);
        }
    }

    pub(super) fn deliver(
        &mut self,
        app: &mut Application,
        screen: Screen,
        event: Gesture,
    ) -> io::Result<Interaction> {
        let Some(token) = self.token.take() else {
            return Ok(Interaction::Ignored);
        };
        let outcome = app.deliver(&screen, token, event);
        if outcome.invalidates_input() {
            self.discard_pending_touches()?;
        }
        Ok(outcome.interaction)
    }

    pub(super) fn grab(&mut self) -> io::Result<()> {
        // SAFETY: EVIOCGRAB takes a scalar; closing this fd releases it.
        if unsafe { libc::ioctl(self.touch.as_raw_fd(), 0x4004_4590, 1) } < 0 {
            return Err(Error::last_os_error());
        }
        if let Some(node) = &mut self.keys[0] {
            let file = &node.file;
            // Probe for Nickel's exclusive grab. Leave an available node shared
            // so Nickel can still receive power presses on combined devices.
            // SAFETY: EVIOCGRAB takes a scalar on this live evdev descriptor.
            if unsafe { libc::ioctl(file.as_raw_fd(), 0x4004_4590, 1) } < 0 {
                let err = Error::last_os_error();
                if err.raw_os_error() != Some(libc::EBUSY) {
                    return Err(err);
                }
                node.polled_pages = Some(0);
                diagnostic!("Page buttons: exclusive grab detected, polling key state");
            } else {
                // SAFETY: release the grab acquired above on the same fd.
                if unsafe { libc::ioctl(file.as_raw_fd(), 0x4004_4590, 0) } < 0 {
                    return Err(Error::last_os_error());
                }
                diagnostic!("Page buttons: reading events");
            }
        } else {
            diagnostic!("Page buttons: no matching input device");
        }
        Ok(())
    }

    // Never replay touches across launch, reflow or history changes. Leave
    // queued hardware buttons alone so an exit request is still honored.
    pub(super) fn discard_pending_touches(&mut self) -> io::Result<()> {
        self.token = None;
        let mut fd = libc::pollfd {
            fd: self.touch.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut events = [0; 16 * 64];
        loop {
            // SAFETY: fd is live and poll receives exactly one descriptor.
            match unsafe { libc::poll(&mut fd, 1, 0) } {
                -1 => return Err(Error::last_os_error()),
                0 => break,
                _ if fd.revents != libc::POLLIN => {
                    return Err(Error::other("touchscreen disconnected"));
                }
                _ => {}
            }
            let len = self.touch.read(&mut events)?;
            if len == 0 {
                return Err(Error::other("touchscreen closed"));
            }
            for event in events[..len].as_chunks::<16>().0 {
                let (kind, code, value) = decode_event(event);
                self.contact.event(kind, code, value);
            }
        }
        // A still-held finger can send more position and pressure reports.
        // Keep its cancellation until release, including across a split report.
        self.contact.pressed = false;
        self.contact.cancelled |= self.contact.id.is_some()
            || self.contact.x.is_some()
            || self.contact.y.is_some()
            || self.contact.down.is_some();
        Ok(())
    }

    fn poll_keys(
        &mut self,
        mut state: impl FnMut(&File) -> io::Result<[u8; KEY_STATE_BYTES]>,
    ) -> io::Result<Option<Event>> {
        let mut page = None;
        for node in self.keys.iter_mut().flatten() {
            if !node.power && !node.cover && node.polled_pages.is_none() {
                continue;
            }
            let bits = state(&node.file)?;
            if node.power
                && let Some(event) = self
                    .power_button
                    .update(held(&bits, KEY_POWER), Instant::now())
            {
                return Ok(Some(Event::Power(event)));
            }
            if node.cover
                && let Some(code) = [KEY_SLEEP_COVER, KEY_SLEEP_COVER_ALT]
                    .into_iter()
                    .find(|&code| held(&bits, code))
            {
                return Ok(Some(Event::Button(code)));
            }
            if let Some(previous) = &mut node.polled_pages {
                page = page_press(previous, &bits);
            }
        }
        Ok(page)
    }

    #[cfg(test)]
    pub(super) fn next_event(
        &mut self,
        inverted: bool,
        guard: &UnixStream,
        wake: &UnixStream,
        account: Option<&UnixStream>,
    ) -> io::Result<Event> {
        self.poll(
            inverted,
            guard,
            Wakeups {
                status: Some(wake),
                account,
                ..Default::default()
            },
            None,
        )?
        .ok_or_else(|| Error::other("input poll timed out"))
    }

    pub(super) fn poll(
        &mut self,
        inverted: bool,
        guard: &UnixStream,
        wakes: Wakeups<'_>,
        wait: Option<Duration>,
    ) -> io::Result<Option<Event>> {
        let deadline = wait.map(|wait| Instant::now() + wait);
        loop {
            if let Some(event) = self.poll_keys(key_state)? {
                return Ok(Some(event));
            }
            let now = Instant::now();
            let timeout = poll_timeout(now, Some(self.power_button.wait(now)), deadline);
            let polled_pages = self.keys[0]
                .as_ref()
                .is_some_and(|n| n.polled_pages.is_some());
            let [pages, power, cover] = self
                .keys
                .each_mut()
                .map(|node| node.as_mut().map(|n| &mut n.file));
            let mut files = [pages, power, cover, Some(&mut self.touch)];
            // Negative fds are ignored for absent buttons. A status wakeup may
            // split a finger report, so contact state belongs to Input.
            let mut fds = [
                files[0].as_ref().map_or(-1, |f| f.as_raw_fd()),
                files[1].as_ref().map_or(-1, |f| f.as_raw_fd()),
                files[2].as_ref().map_or(-1, |f| f.as_raw_fd()),
                files[3].as_ref().unwrap().as_raw_fd(),
                guard.as_raw_fd(),
                wakes.status.map_or(-1, AsRawFd::as_raw_fd),
                wakes.account.map_or(-1, AsRawFd::as_raw_fd),
                wakes.engine.map_or(-1, AsRawFd::as_raw_fd),
                wakes.settings.map_or(-1, AsRawFd::as_raw_fd),
            ]
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            });
            // SAFETY: all descriptors and the array stay alive for the call.
            match unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } {
                -1 => return Err(Error::last_os_error()),
                0 if deadline.is_some_and(|end| Instant::now() >= end) => return Ok(None),
                0 => continue,
                _ => {}
            }
            if fds[4].revents != 0 {
                return Err(Error::other("display supervisor disconnected"));
            }
            if fds[5].revents != 0 {
                return Ok(Some(Event::Status));
            }
            for (fd, file) in fds.iter().zip(&mut files) {
                let Some(file) = file else { continue };
                if fd.revents == 0 {
                    continue;
                }
                if fd.revents != libc::POLLIN {
                    return Err(Error::other("input device disconnected"));
                }
                let mut event = [0; 16];
                file.read_exact(&mut event)?;
                let (kind, code, value) = decode_event(&event);
                if fd.fd != fds[3].fd {
                    if kind == 1 && code == KEY_POWER {
                        if matches!(value, 0 | 1)
                            && let Some(event) =
                                self.power_button.update(value == 1, Instant::now())
                        {
                            return Ok(Some(Event::Power(event)));
                        }
                        continue;
                    }
                    if polled_pages && matches!(code, KEY_PAGE_PREVIOUS | KEY_PAGE_NEXT) {
                        continue;
                    }
                    // Sleep cover, page back/forward. Other reports on a
                    // combined sensor node are not an exit request.
                    if kind == 1
                        && value == 1
                        && matches!(
                            code,
                            KEY_SLEEP_COVER
                                | KEY_SLEEP_COVER_ALT
                                | KEY_PAGE_PREVIOUS
                                | KEY_PAGE_NEXT
                        )
                    {
                        return Ok(Some(Event::Button(code)));
                    }
                } else if let Some(event) = self.contact.event(kind, code, value) {
                    let point = |at| screen_point(at, inverted);
                    return Ok(Some(match event {
                        ContactEvent::Press(at) => Event::Press(point(at)),
                        ContactEvent::Tap(at) => Event::Tap(point(at)),
                        ContactEvent::Drag { from, at } => Event::Drag {
                            from: point(from),
                            at: point(at),
                        },
                        ContactEvent::Drop { from, at } => Event::Drop {
                            from: point(from),
                            at: point(at),
                        },
                        ContactEvent::Cancel => Event::TouchCancel,
                    }));
                }
            }
            if fds[8].revents != 0 {
                return Ok(Some(Event::Settings));
            }
            if fds[6].revents != 0 {
                return Ok(Some(Event::Account));
            }
            if fds[7].revents != 0 {
                return Ok(Some(Event::Engine));
            }
            // Busy input can deliver records without completing an event.
            // Enforce positive time budgets even when poll never goes idle.
            if wait != Some(Duration::ZERO) && deadline.is_some_and(|end| now >= end) {
                return Ok(None);
            }
        }
    }
}

fn screen_point((x, y): Point, inverted: bool) -> Point {
    if inverted {
        (SCREEN.width - 1 - x, SCREEN.height - 1 - y)
    } else {
        (x, y)
    }
}

// Libra 2 reports tracking ID, swapped axes and pressure per contact.
// Only drawing requests motion reports. Moves commit on release.
#[derive(Default)]
struct Contact {
    x: Option<usize>,
    y: Option<usize>,
    id: Option<i32>,
    down: Option<bool>,
    start: Option<Point>,
    pressed: bool,
    button: Option<(lichess_ink::ButtonPress, bool)>,
    allow_drop: bool,
    preview: bool,
    swiped: bool,
    cancelled: bool,
}

impl Contact {
    fn event(&mut self, kind: u16, code: u16, value: i32) -> Option<ContactEvent> {
        match (kind, code) {
            (3, 53) => self.y = Some(value as usize),
            (3, 54) => self.x = Some(value as usize),
            (3, 57) if value >= 0 => {
                self.cancelled |= self.id.replace(value).is_some_and(|old| old != value);
            }
            (3, 57) => self.down = Some(false),
            (3, 58) | (1, 330) => self.down = Some(value > 0),
            (0, 3) => self.cancelled = true, // SYN_DROPPED
            (0, 0) => {
                let down = self.down.take();
                let mut press = None;
                if let Some((x, y)) = self.x.zip(self.y) {
                    self.cancelled |= x >= SCREEN.width || y >= SCREEN.height;
                    if !self.cancelled
                        && let Some((button, inverted)) = &mut self.button
                    {
                        self.cancelled = !button.update(Some(screen_point((x, y), *inverted)));
                    }
                    if down == Some(true) && self.start.is_none() {
                        self.start = Some((x, y));
                        if !self.cancelled {
                            self.pressed = true;
                            press = Some(ContactEvent::Press((x, y)));
                        }
                    }
                    if let Some((sx, sy)) = self.start {
                        self.swiped |= sx.abs_diff(x) > 24 || sy.abs_diff(y) > 24;
                        self.cancelled |= self.swiped && !self.allow_drop;
                    }
                }
                if press.is_some() {
                    return press;
                }
                if down == Some(false) {
                    let released = std::mem::take(self);
                    if !released.pressed {
                        return None;
                    }
                    return Some(if released.cancelled {
                        ContactEvent::Cancel
                    } else if released.swiped {
                        ContactEvent::Drop {
                            from: released.start?,
                            at: released.x.zip(released.y)?,
                        }
                    } else {
                        ContactEvent::Tap(released.x.zip(released.y)?)
                    });
                }
                if self.pressed && self.cancelled {
                    self.pressed = false;
                    return Some(ContactEvent::Cancel);
                }
                if self.pressed && self.preview && self.swiped {
                    return Some(ContactEvent::Drag {
                        from: self.start?,
                        at: self.x.zip(self.y)?,
                    });
                }
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lichess_ink::{Gesture, Navigation, NavigationAction, Page, Screen};

    fn fixture(touch: UnixStream, keys: Option<UnixStream>) -> Input {
        use std::os::fd::OwnedFd;
        Input {
            touch: File::from(OwnedFd::from(touch)),
            keys: [
                keys.map(|socket| Keys {
                    file: File::from(OwnedFd::from(socket)),
                    power: false,
                    cover: false,
                    polled_pages: None,
                }),
                None,
                None,
            ],
            power_button: PowerButton::default(),
            contact: Contact::default(),
            token: None,
        }
    }

    fn touch_input(
        contact: &mut Contact,
        id: i32,
        x: i32,
        y: i32,
        pressure: i32,
    ) -> Option<ContactEvent> {
        for (code, value) in [(57, id), (53, y), (54, x), (58, pressure)] {
            assert!(contact.event(3, code, value).is_none());
        }
        contact.event(0, 0, 0)
    }

    fn write_event(writer: &mut UnixStream, kind: u16, code: u16, value: i32) {
        use std::io::Write;
        let mut event = [0; 16];
        event[8..10].copy_from_slice(&kind.to_le_bytes());
        event[10..12].copy_from_slice(&code.to_le_bytes());
        event[12..].copy_from_slice(&value.to_le_bytes());
        writer.write_all(&event).unwrap();
    }

    #[test]
    fn quit_saves_the_latest_edit_while_account_io_is_busy() {
        use crate::{finish_settings, handoff::Exit, settings::Settings};
        use lichess_ink::account_io::Worker;
        use std::sync::mpsc;

        let path =
            std::env::temp_dir().join(format!("ink-quit-{}.toml", getrandom::u64().unwrap()));
        let mut settings = Settings::load_at(path.clone());
        // Hold the network worker during startup, without contacting a service.
        let (busy, ready) = mpsc::sync_channel(1);
        let (release, slow) = mpsc::sync_channel(1);
        let _account = Worker::start(path.with_extension("account"), false, move || {
            let _ = busy.try_send(());
            let _ = slow.recv_timeout(Duration::from_secs(5));
        })
        .unwrap();
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut app = Application::default();
        settings.apply(&mut app);
        app.game.preferences.blindfold = true;
        app.navigation.set_theme(lichess_ink::Theme::Dark);
        for seconds in [2, 6, 4] {
            let mut engine = app.analysis.settings();
            engine.search_secs = seconds;
            app.analysis.set_settings(engine);
            settings.observe(&app);
        }
        let (touch, _finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        assert_eq!(
            finish_settings(|| false, &mut settings, &mut input, &guard).unwrap(),
            Exit::Quit
        );
        assert!(settings.wake().is_none());
        let mut restored = Application::default();
        Settings::load_at(path.clone()).apply(&mut restored);
        assert_eq!(restored.analysis.settings().search_secs, 4);
        assert!(restored.game.preferences.blindfold);
        assert_eq!(restored.navigation.theme(), lichess_ink::Theme::Dark);
        release.send(()).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_grace_period_yields_to_power_cover_and_supervisor() {
        use crate::{finish_settings, handoff::Exit, settings::Settings};

        let path =
            std::env::temp_dir().join(format!("ink-power-{}.toml", getrandom::u64().unwrap()));
        let mut settings = Settings::load_at(path.clone());
        let mut app = Application::default();
        let mut options = app.analysis.options();
        options.show_gauge = !options.show_gauge;
        app.analysis.set_options(options);
        settings.observe(&app);

        let (touch, _finger) = UnixStream::pair().unwrap();
        let (buttons, mut key) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, Some(buttons));
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        // Even a ready acknowledgement loses to a power event.
        for (value, exit) in [(0, Exit::Sleep), (1, Exit::PowerOff)] {
            input.power_button.down = Some(Instant::now() - POWER_HOLD);
            write_event(&mut key, 1, KEY_POWER, value);
            assert_eq!(
                finish_settings(|| false, &mut settings, &mut input, &guard).unwrap(),
                exit
            );
        }
        write_event(&mut key, 1, KEY_SLEEP_COVER, 1);
        assert_eq!(
            finish_settings(|| false, &mut settings, &mut input, &guard).unwrap(),
            Exit::Quit
        );
        assert!(settings.wake().is_some());
        let (lost, supervisor) = UnixStream::pair().unwrap();
        drop(supervisor);
        assert!(finish_settings(|| false, &mut settings, &mut input, &lost).is_err());
        finish_settings(|| false, &mut settings, &mut input, &guard).unwrap();
        assert!(settings.wake().is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn launch_taps_cannot_exit_home_or_consume_its_first_tap() {
        use std::os::unix::net::UnixStream;
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let mut input = fixture(reader, None);
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        let (wake, _monitor) = UnixStream::pair().unwrap();
        let mut tap = |x: i32, y: i32| {
            for (kind, code, value) in [
                (3u16, 53u16, y),
                (3, 54, x),
                (3, 58, 5),
                (0, 0, 0),
                (3, 58, 0),
                (0, 0, 0),
            ] {
                write_event(&mut writer, kind, code, value);
            }
        };
        tap(632, 840);
        input.discard_pending_touches().unwrap();
        tap(80, 1679);
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Press((80, 1679))
        );
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Tap((80, 1679))
        );
    }

    #[cfg(feature = "development")]
    #[test]
    fn page_keys_discard_only_touches_crossing_a_history_change() {
        use crate::page_button;
        use lichess_ink::Application;
        use shakmaty::Square::{E2, E4};

        let (touch, mut finger) = UnixStream::pair().unwrap();
        let (pages, mut keys) = UnixStream::pair().unwrap();
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        let (wake, _monitor) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, Some(pages));
        let next = |input: &mut Input| {
            input
                .poll(
                    false,
                    &guard,
                    Wakeups {
                        status: Some(&wake),
                        ..Default::default()
                    },
                    Some(Duration::ZERO),
                )
                .unwrap()
        };
        let mut report = |x, y, pressure| {
            for (code, value) in [(53, y), (54, x), (58, pressure)] {
                write_event(&mut finger, 3, code, value);
            }
            write_event(&mut finger, 0, 0, 0);
        };
        let screen = Screen::new(1264, 1680);
        let mut app = Application {
            navigation: Navigation::from(Page::Analysis),
            ..Default::default()
        };
        for sq in [E2, E4] {
            let point = screen.for_analysis().square(sq).center();
            app.gesture(&screen, Gesture::Tap(point));
        }

        report(700, 300, 5);
        assert_eq!(next(&mut input), Some(Event::Press((700, 300))));
        input.begin_press(&mut app, screen, (700, 300), false);
        report(700, 450, 5);
        write_event(&mut keys, 1, KEY_PAGE_PREVIOUS, 1);
        write_event(&mut keys, 1, KEY_SLEEP_COVER, 1);
        let Some(Event::Button(code)) = next(&mut input) else {
            panic!("page key should precede queued motion");
        };
        assert!(page_button(&mut app, &mut input, code).unwrap());
        assert_eq!(app.analysis.board().progress(), (0, 1));
        assert_eq!(next(&mut input), Some(Event::Button(KEY_SLEEP_COVER)));
        assert!(
            !input
                .activity_with(Duration::ZERO, |_| Ok([0; KEY_STATE_BYTES]))
                .unwrap()
        );
        report(710, 600, 5);
        report(710, 600, 0);
        assert_eq!(next(&mut input), None);

        // A fresh tap survives a key at the history limit.
        report(1160, 1640, 5);
        assert_eq!(next(&mut input), Some(Event::Press((1160, 1640))));
        input.begin_press(&mut app, screen, (1160, 1640), false);
        report(1160, 1640, 0);
        assert!(page_button(&mut app, &mut input, KEY_PAGE_PREVIOUS).unwrap());
        assert_eq!(next(&mut input), Some(Event::Tap((1160, 1640))));
        input
            .deliver(&mut app, screen, Gesture::Tap((1160, 1640)))
            .unwrap();
        app.gesture(&screen, Gesture::Tap((1068, 1394)));
        assert!(app.analysis.modal_open());

        // A dialog blocks stepping even though a forward move exists.
        report(300, 600, 5);
        report(300, 600, 0);
        assert!(page_button(&mut app, &mut input, KEY_PAGE_NEXT).unwrap());
        assert_eq!(app.analysis.board().progress(), (0, 1));
        assert_eq!(next(&mut input), Some(Event::Press((300, 600))));
        assert_eq!(next(&mut input), Some(Event::Tap((300, 600))));
        app.gesture(&screen, Gesture::Tap((0, 0)));

        report(1160, 1640, 5);
        report(1160, 1640, 0);
        assert!(page_button(&mut app, &mut input, KEY_PAGE_NEXT).unwrap());
        assert_eq!(app.analysis.board().progress(), (1, 1));
        assert_eq!(next(&mut input), None);
        report(700, 300, 5);
        report(700, 300, 0);
        assert_eq!(next(&mut input), Some(Event::Press((700, 300))));
        assert_eq!(next(&mut input), Some(Event::Tap((700, 300))));
    }

    #[test]
    fn power_poll_ticks_do_not_consume_the_animation_deadline() {
        let start = Instant::now();
        let end = start + Duration::from_millis(80);
        assert_eq!(poll_timeout(start, None, None), -1);
        assert_eq!(poll_timeout(start, Some(Duration::MAX), None), i32::MAX);
        assert_eq!(poll_timeout(start, Some(POWER_POLL), None), 20);
        for ms in [0, 20, 40, 60] {
            let now = start + Duration::from_millis(ms);
            assert_eq!(poll_timeout(now, Some(POWER_POLL), Some(end)), 20);
            assert_eq!(poll_timeout(now, None, Some(end)), 80 - ms as i32);
        }
        assert_eq!(
            poll_timeout(end - Duration::from_nanos(1), Some(POWER_POLL), Some(end)),
            1
        );
        assert_eq!(poll_timeout(end, Some(POWER_POLL), Some(end)), 0);
    }

    #[test]
    fn ready_events_win_at_deadline_and_partial_reports_survive_it() {
        use std::io::Write;
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let mut input = fixture(reader, None);
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        let (wake, _monitor) = UnixStream::pair().unwrap();
        let (mut engine, mut engine_tx) = UnixStream::pair().unwrap();
        let next = |input: &mut Input, engine: &UnixStream| {
            input
                .poll(
                    false,
                    &guard,
                    Wakeups {
                        status: Some(&wake),
                        engine: Some(engine),
                        ..Default::default()
                    },
                    Some(Duration::ZERO),
                )
                .unwrap()
        };
        write_event(&mut writer, 3, 53, 820);
        assert_eq!(next(&mut input, &engine), None);
        engine_tx.write_all(&[1]).unwrap();
        assert_eq!(next(&mut input, &engine), Some(Event::Engine));
        engine.read_exact(&mut [0]).unwrap();
        write_event(&mut writer, 3, 54, 70);
        write_event(&mut writer, 3, 58, 5);
        write_event(&mut writer, 0, 0, 0);
        assert_eq!(next(&mut input, &engine), Some(Event::Press((70, 820))));
    }

    #[test]
    fn animation_timeout_returns_without_consuming_input() {
        let (reader, _writer) = UnixStream::pair().unwrap();
        let mut input = fixture(reader, None);
        let (guard, _supervisor) = UnixStream::pair().unwrap();
        let (wake, _monitor) = UnixStream::pair().unwrap();
        let started = Instant::now();
        assert_eq!(
            input
                .poll(
                    false,
                    &guard,
                    Wakeups {
                        status: Some(&wake),
                        ..Default::default()
                    },
                    Some(Duration::from_millis(12)),
                )
                .unwrap(),
            None
        );
        assert!(started.elapsed() >= Duration::from_millis(12));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn status_change_preserves_touch_and_non_button_input_does_not_exit() {
        use std::io::Write;
        let (touch, mut finger) = UnixStream::pair().unwrap();
        let (buttons, mut key) = UnixStream::pair().unwrap();
        let (guard, supervisor) = UnixStream::pair().unwrap();
        let (mut wake, mut updates) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, Some(buttons));
        send(&mut input.contact, 1, 80, 1679, 15);
        updates.write_all(&[1]).unwrap();
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Status
        );
        wake.read_exact(&mut [0]).unwrap();
        write_event(&mut key, 1, 1, 1);
        write_event(&mut finger, 3, 58, 0);
        write_event(&mut finger, 0, 0, 0);
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Tap((80, 1679))
        );
        write_event(&mut key, 1, 116, 1);
        write_event(&mut key, 1, 116, 0);
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Power(PowerEvent::Sleep)
        );
        write_event(&mut key, 1, 193, 1);
        assert_eq!(
            input.next_event(false, &guard, &wake, None).unwrap(),
            Event::Button(193)
        );
        drop(supervisor);
        assert!(input.next_event(false, &guard, &wake, None).is_err());
    }

    #[test]
    fn reconnect_observes_touch_and_power_without_consuming_them() {
        use std::io::Write;
        let (touch, mut finger) = UnixStream::pair().unwrap();
        let (power, mut key) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, Some(power));
        let active = |input: &Input| {
            input
                .activity_with(Duration::ZERO, |_| Ok([0; KEY_STATE_BYTES]))
                .unwrap()
        };
        assert!(!active(&input));
        finger.write_all(&[1]).unwrap();
        assert!(active(&input));
        input.touch.read_exact(&mut [0]).unwrap();
        assert!(!active(&input));
        key.write_all(&[1]).unwrap();
        assert!(active(&input));
        input.keys[0]
            .as_mut()
            .unwrap()
            .file
            .read_exact(&mut [0])
            .unwrap();
        assert!(!active(&input));
    }

    #[test]
    fn preflight_and_polling_see_grabbed_combined_and_separate_cover_nodes() {
        for code in [KEY_SLEEP_COVER, KEY_SLEEP_COVER_ALT] {
            for combined in [false, true] {
                let mut keys = [0; 8];
                keys[code as usize / 32] = 1 << (code % 32);
                let mut devices = Devices::default();
                let (touch, _finger) = UnixStream::pair().unwrap();
                let (cover, _key) = UnixStream::pair().unwrap();
                if combined {
                    keys[6] = 0b110;
                    keys[3] = 1 << 20;
                }
                devices
                    .add(File::from(std::os::fd::OwnedFd::from(cover)), 0, keys)
                    .unwrap();
                assert_eq!(devices.validate().is_ok(), combined);
                let mut input = fixture(touch, None);
                input.keys = devices.keys;
                let mut bits = [0; KEY_STATE_BYTES];
                for key in [KEY_POWER, KEY_PAGE_PREVIOUS, KEY_PAGE_NEXT, code] {
                    bits.fill(0);
                    bits[key as usize / 8] = 1 << (key % 8);
                    assert!(input.activity_with(Duration::ZERO, |_| Ok(bits)).unwrap());
                }
                assert_eq!(
                    input.poll_keys(|_| Ok(bits)).unwrap(),
                    Some(Event::Button(code))
                );
            }
        }
    }

    #[test]
    fn local_game_uses_full_board_mapping_and_cancels_a_held_takeback() {
        use shakmaty::Square::{E2, E4};
        let (touch, _finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        let s = Screen::new(1264, 1680);
        let mut app = lichess_ink::Application {
            navigation: Page::OverTheBoard.into(),
            ..Default::default()
        };
        let (x, y) = lichess_ink::navigation::content_bounds(s).center();
        // Enable the clock, enter 1 and tap the same field to dismiss the pad.
        use lichess_ink::keyboard::{Key, Keyboard};
        let panel = Keyboard::number_pad().panel(s);
        let one = panel.key_region(Key::Char('1')).unwrap().center();
        for point in [
            (x, y - 88),
            (x + 208, y - 96),
            one,
            (x + 208, y - 96),
            (x + 260, y + 100), // Black
            (x - 100, y + 100), // White
            (x, y + 216),
        ] {
            input.begin_press(&mut app, s, point, false);
            input.deliver(&mut app, s, Gesture::Tap(point)).unwrap();
        }
        assert!(app.game.timed());
        let from = s.for_game().square(E2).center();
        let at = s.for_game().square(E4).center();
        input.begin_press(&mut app, s, from, false);
        assert!(input.drag(&mut app, s, from, at));
        input
            .deliver(&mut app, s, Gesture::Drop { from, at })
            .unwrap();
        assert_eq!(app.game.board().progress(), (1, 1));
        let undo = (s.width / 8, s.height - 39);
        assert!(input.begin_press(&mut app, s, undo, false));
        input.cancel(&mut app);
        input.deliver(&mut app, s, Gesture::Tap(undo)).unwrap();
        assert_eq!(app.game.board().progress(), (1, 1));
        assert!(input.begin_press(&mut app, s, undo, false));
        assert!(crate::page_button(&mut app, &mut input, KEY_PAGE_PREVIOUS).unwrap());
        assert_eq!(app.game.board().progress(), (0, 1));
        assert!(crate::page_button(&mut app, &mut input, KEY_PAGE_NEXT).unwrap());
        input.deliver(&mut app, s, Gesture::Tap(undo)).unwrap();
        assert_eq!(app.game.board().progress(), (1, 1));
        input.begin_press(&mut app, s, undo, false);
        input.deliver(&mut app, s, Gesture::Tap(undo)).unwrap();
        assert_eq!(app.game.board().progress(), (0, 0));
        let mut tap = |app: &mut Application, point| {
            input.begin_press(app, s, point, false);
            input.deliver(app, s, Gesture::Tap(point)).unwrap();
        };
        tap(&mut app, (s.width - 50, s.height - 39));
        tap(&mut app, (s.width - 50, s.height - 367));
        let center = s.content_bounds().center();
        tap(&mut app, (center.0, center.1 + 10));
        assert!(app.game.preferences.flip_pieces_after_move);
        tap(&mut app, (center.0, center.1 + 74));
        assert!(app.game.preferences.blindfold);
        tap(&mut app, from);
        tap(&mut app, (s.width - 50, s.height - 39));
        tap(&mut app, (s.width - 50, s.height - 207));
        assert!(app.game.finished());
        let actions =
            [lichess_ink::dialog::Action::new("", lichess_ink::dialog::ActionStyle::Quiet); 4];
        let dialog = lichess_ink::dialog::Dialog::new("Draw").actions(&actions);
        tap(&mut app, dialog.close_bounds(s).unwrap().center());
        tap(&mut app, from);
        tap(&mut app, dialog.action_bounds(s, 2).unwrap().center());
        assert!(!app.game.finished());
        tap(&mut app, (s.width - 50, s.height - 39));
        tap(&mut app, (s.width - 50, s.height - 207));
        tap(&mut app, dialog.action_bounds(s, 3).unwrap().center());
        assert_eq!(app.navigation.page(), Page::Play);
    }

    #[test]
    fn page_keys_outside_boards_never_quit_or_discard_a_touch() {
        let (touch, _finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        let mut app = lichess_ink::Application::default();
        send(&mut input.contact, 1, 80, 1679, 15);
        for code in [KEY_PAGE_PREVIOUS, KEY_PAGE_NEXT] {
            assert!(crate::page_button(&mut app, &mut input, code).unwrap());
        }
        assert_eq!(send(&mut input.contact, 1, 80, 1679, 0), Some((80, 1679)));
        assert!(!crate::page_button(&mut app, &mut input, KEY_SLEEP_COVER).unwrap());
    }

    #[test]
    fn ui_clean_rejects_active_or_pending_input_without_consuming_it() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let (touch, mut finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        assert!(input.safe_for_ui_clean().unwrap());
        finger.write_all(&[1]).unwrap();
        assert!(!input.safe_for_ui_clean().unwrap());
        // The pending event was observed, not drained.
        input.touch.read_exact(&mut [0]).unwrap();
        assert!(input.safe_for_ui_clean().unwrap());
        send(&mut input.contact, 1, 80, 1679, 15);
        assert!(!input.safe_for_ui_clean().unwrap());
        // Releasing the active contact makes a clean eligible, while any
        // pending input still vetoes it without being consumed.
        send(&mut input.contact, 1, 80, 1679, 0);
        assert!(input.safe_for_ui_clean().unwrap());
        finger.write_all(&[1]).unwrap();
        assert!(!input.safe_for_ui_clean().unwrap());
        input.touch.read_exact(&mut [0]).unwrap();
        assert!(input.safe_for_ui_clean().unwrap());
    }

    #[test]
    fn grabbed_page_buttons_step_once_per_press() {
        let mut previous = 0;
        let mut bits = [0; KEY_STATE_BYTES];
        for (state, expected) in [
            (0, None),
            (2, Some(193)),
            (2, None),
            (0, None),
            (2, Some(193)),
            (4, Some(194)),
            (4, None),
            (0, None),
        ] {
            bits[24] = state;
            assert_eq!(
                page_press(&mut previous, &bits),
                expected.map(Event::Button)
            );
        }
    }

    #[test]
    fn finds_touch_and_exit_keys_on_both_libra_revisions() {
        let mt = (1 << 53) | (1 << 54);
        let mut pages = [0; 8];
        pages[6] = 0b110;
        let mut power = [0; 8];
        power[3] = 1 << 20;
        let mut combined = pages;
        combined[3] = power[3];

        let mut old = Devices::default();
        old.add("event0", 0, combined).unwrap();
        old.add("event1", mt, [0; 8]).unwrap();
        assert_eq!(old.touch, Some("event1"));
        assert_eq!(old.keys[0].as_ref().unwrap().file, "event0");
        old.validate().unwrap();

        let mut new = Devices::default();
        new.add("event4", 0, power).unwrap();
        new.add("event0", mt, [0; 8]).unwrap();
        new.add("event1", 7, [0; 8]).unwrap();
        new.add("event3", 0, pages).unwrap();
        assert_eq!(new.touch, Some("event0"));
        assert_eq!(new.keys[0].as_ref().unwrap().file, "event3");
        assert_eq!(new.keys[1].as_ref().unwrap().file, "event4");
        new.validate().unwrap();
        assert!(new.add("event5", mt, [0; 8]).is_err());
    }

    #[test]
    fn power_button_short_press_sleeps_and_kobo_hold_powers_off() {
        let start = Instant::now();
        let mut button = PowerButton::default();
        assert_eq!(button.update(true, start), None);
        assert_eq!(
            button.update(false, start + Duration::from_millis(400)),
            Some(PowerEvent::Sleep)
        );
        assert_eq!(
            button.update(false, start + Duration::from_millis(500)),
            None
        );

        let start = Instant::now();
        assert_eq!(button.update(true, start), None);
        assert_eq!(
            button.update(true, start + POWER_HOLD - Duration::from_millis(1)),
            None
        );
        assert_eq!(
            button.update(true, start + POWER_HOLD),
            Some(PowerEvent::PowerOff)
        );
        assert_eq!(
            button.update(true, start + POWER_HOLD + Duration::from_millis(1)),
            None
        );
        assert_eq!(
            button.update(false, start + POWER_HOLD + Duration::from_millis(2)),
            None
        );

        let start = Instant::now();
        assert_eq!(button.update(true, start), None);
        assert_eq!(
            button.update(false, start + POWER_HOLD),
            Some(PowerEvent::Sleep)
        );
    }

    fn send(contact: &mut Contact, id: i32, x: i32, y: i32, pressure: i32) -> Option<Point> {
        for (code, value) in [(57, id), (53, y), (54, x), (58, pressure)] {
            assert!(
                !matches!(contact.event(3, code, value), Some(ContactEvent::Tap(_))),
                "tap cannot commit before release"
            );
        }
        match contact.event(0, 0, 0) {
            Some(ContactEvent::Tap(point)) => Some(point),
            _ => None,
        }
    }

    #[test]
    fn touch_down_presses_before_release_and_swipes_cancel() {
        let mut contact = Contact::default();
        assert_eq!(
            touch_input(&mut contact, 1, 1085, 1632, 15),
            Some(ContactEvent::Press((1085, 1632)))
        );
        assert_eq!(
            touch_input(&mut contact, 1, 1085, 1632, 0),
            Some(ContactEvent::Tap((1085, 1632)))
        );

        let mut contact = Contact::default();
        assert_eq!(
            touch_input(&mut contact, 1, 1085, 1632, 15),
            Some(ContactEvent::Press((1085, 1632)))
        );
        assert_eq!(
            touch_input(&mut contact, 1, 1200, 1632, 15),
            Some(ContactEvent::Cancel)
        );
        assert_eq!(touch_input(&mut contact, 1, 1200, 1632, 0), None);

        let mut contact = Contact::default();
        assert_eq!(
            touch_input(&mut contact, 1, 1085, 1632, 15),
            Some(ContactEvent::Press((1085, 1632)))
        );
        for (code, value) in [(57, 2), (53, 1632), (54, 1085), (58, 15)] {
            assert!(contact.event(3, code, value).is_none());
        }
        assert_eq!(contact.event(0, 0, 0), Some(ContactEvent::Cancel));
        assert_eq!(touch_input(&mut contact, 1, 1085, 1632, 0), None);
    }

    #[test]
    fn replacing_the_pairing_card_cancels_a_held_reader_button() {
        use lichess_ink::account::PairingCard;
        let screen = Screen::new(1264, 1680);
        let mut app = Application::default();
        app.navigation
            .pairing(PairingCard::new("K0B0123ABC").unwrap());
        let (touch, _finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        let at = (632, 1601);
        assert_eq!(
            touch_input(&mut input.contact, 1, 632, 1601, 10),
            Some(ContactEvent::Press(at))
        );
        assert!(input.begin_press(&mut app, screen, at, false));
        app.navigation
            .pairing(PairingCard::new("ABCD123XYZ").unwrap());
        let new_card = app.navigation.clone();
        input.revalidate(&mut app, screen);
        assert!(input.token.is_none());
        assert_eq!(
            touch_input(&mut input.contact, 1, 632, 1601, 0),
            Some(ContactEvent::Cancel)
        );
        assert_eq!(
            input.deliver(&mut app, screen, Gesture::Tap(at)).unwrap(),
            Interaction::Ignored
        );
        assert_eq!(app.navigation, new_card);
    }

    #[cfg(feature = "development")]
    #[test]
    fn reader_tap_uses_the_release_square_even_below_the_swipe_threshold() {
        let screen = Screen::new(1264, 1680);
        let mut app = Application {
            navigation: Page::Analysis.into(),
            ..Default::default()
        };
        let (touch, _finger) = UnixStream::pair().unwrap();
        let mut input = fixture(touch, None);
        let square = screen.for_analysis().tile(4, 6);
        let at = (square.right - 1, square.center().1);
        let end = (at.0 + 1, at.1);
        let report = |c: &mut Contact, (x, y): Point, pressure| {
            touch_input(c, 1, x as i32, y as i32, pressure)
        };
        assert_eq!(
            report(&mut input.contact, at, 10),
            Some(ContactEvent::Press(at))
        );
        input.begin_press(&mut app, screen, at, false);
        assert_eq!(
            report(&mut input.contact, end, 0),
            Some(ContactEvent::Tap(end))
        );
        assert_eq!(
            input.deliver(&mut app, screen, Gesture::Tap(end)).unwrap(),
            Interaction::Ignored
        );
    }

    #[test]
    fn leaving_quit_by_one_pixel_cancels_before_release_in_both_mappings() {
        let s = Screen::new(1264, 1680);
        let x = 1208;
        let y = lichess_ink::navigation::bounds(s).y + 16;
        for inverted in [false, true] {
            let mut app = Application::default();
            let mut contact = Contact::default();
            let start = screen_point((x, y), inverted);
            let outside = screen_point((x, y - 1), inverted);
            let send = |contact: &mut Contact, (x, y): Point, pressure| {
                touch_input(contact, 1, x as i32, y as i32, pressure)
            };
            assert_eq!(
                send(&mut contact, start, 15),
                Some(ContactEvent::Press(start))
            );
            let button = app.begin_press(s, (x, y)).button.unwrap();
            contact.button = Some((button, inverted));
            assert_eq!(send(&mut contact, outside, 15), Some(ContactEvent::Cancel));
            assert_eq!(send(&mut contact, start, 0), None);
        }
    }

    #[test]
    fn annotation_motion_previews_until_release() {
        let mut c = Contact::default();
        let from = (711, 1187);
        let at = (711, 871);
        assert_eq!(
            touch_input(&mut c, 1, 711, 1187, 15),
            Some(ContactEvent::Press(from))
        );
        c.allow_drop = true;
        c.preview = true;
        assert_eq!(
            touch_input(&mut c, 1, 711, 871, 15),
            Some(ContactEvent::Drag { from, at })
        );
        assert_eq!(
            touch_input(&mut c, 1, 711, 871, 0),
            Some(ContactEvent::Drop { from, at })
        );
        assert!(!c.preview);
    }

    #[test]
    fn board_swipes_commit_on_release_unless_interrupted() {
        for interrupted in [false, true] {
            let mut contact = Contact::default();
            let from = (711, 1187);
            let at = (711, 871);
            assert_eq!(
                touch_input(&mut contact, 1, 711, 1187, 15),
                Some(ContactEvent::Press(from))
            );
            contact.allow_drop = true;
            assert_eq!(touch_input(&mut contact, 1, 711, 871, 15), None);
            if interrupted {
                assert_eq!(
                    touch_input(&mut contact, 2, 711, 871, 15),
                    Some(ContactEvent::Cancel)
                );
            }
            assert_eq!(
                touch_input(&mut contact, 1, 711, 871, 0),
                (!interrupted).then_some(ContactEvent::Drop { from, at })
            );
        }
    }

    #[test]
    fn only_completed_taps_switch_tabs_at_the_portrait_edge() {
        let screen = Screen::new(1264, 1680);
        let mut nav = Navigation::default();
        let mut c = Contact::default();
        assert_eq!(send(&mut c, 1, 88, 1679, 0), None);
        for (x, page) in [(88, Page::Play), (87, Page::Home)] {
            assert_eq!(send(&mut c, 1, x, 1679, 15), None);
            let point = send(&mut c, 1, x, 1679, 0).unwrap();
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(point)),
                Some(NavigationAction::PageChanged)
            );
            assert_eq!(nav.page(), page);
        }
        for (id, x) in [(2, 88), (1, 168), (1, -1)] {
            send(&mut c, 1, 88, 1679, 15);
            send(&mut c, id, x, 1679, 15);
            assert_eq!(send(&mut c, 1, 88, 1679, 0), None);
        }
        for (x, y, action) in [
            (940, 1632, Some(NavigationAction::SignIn)),
            (1085, 1632, Some(NavigationAction::OverlayChanged)),
            (1202, 1542, None),
            (1202, 1632, Some(NavigationAction::Quit)),
        ] {
            assert_eq!(send(&mut c, 1, x, y, 15), None);
            let point = send(&mut c, 1, x, y, 0).unwrap();
            assert_eq!(nav.gesture(&screen, Gesture::Tap(point)), action);
            nav.clear_overlay();
        }
    }
}
