use super::framebuffer::Framebuffer;
use lichess_ink::{Region, Screen, Surface};
use std::fs::File;
use std::io::{self, Error};
use std::os::fd::AsRawFd;
use std::time::Instant;

// Linux fb.h (32-bit ABI). Only use the existing portrait mode; never set
// rotation, bit depth or virtual offsets behind Nickel's back.
#[derive(Debug, PartialEq)]
struct Mode {
    stride: usize,
    bytes: usize,
    inverted: bool,
}

impl Mode {
    fn read(file: &File, screen: Screen) -> io::Result<Self> {
        let mut var = [0u32; 40];
        let mut fix = [0u32; 17];
        // SAFETY: FBIOGET_VSCREENINFO and FBIOGET_FSCREENINFO write 160
        // and 68 bytes respectively on the ARM32 target.
        unsafe {
            if libc::ioctl(file.as_raw_fd(), 0x4600, var.as_mut_ptr()) < 0
                || libc::ioctl(file.as_raw_fd(), 0x4602, fix.as_mut_ptr()) < 0
            {
                return Err(Error::last_os_error());
            }
        }
        let stride = fix[11] as usize;
        let bytes = var[6] as usize / 8;
        if var[0] as usize != screen.width
            || var[1] as usize != screen.height
            || var[4] != 0
            || var[5] != 0
            || !matches!(var[6], 8 | 16 | 32)
            || !matches!(var[34], 1 | 3)
            || !(screen.width * bytes..=8192).contains(&stride)
            || stride * screen.height > fix[5] as usize
        {
            return Err(Error::other(format!(
                "Unsupported framebuffer: {}x{}+{}+{} {}bpp rotation {} stride {stride}",
                var[0], var[1], var[4], var[5], var[6], var[34]
            )));
        }
        Ok(Self {
            stride,
            bytes,
            inverted: var[34] == 3,
        })
    }

    fn encode(&self, gray: &[u8], output: &mut [u8]) {
        let rows = output.len() / self.stride;
        let width = gray.len() / rows;
        for (src, row) in gray
            .chunks_exact(width)
            .zip(output.chunks_exact_mut(self.stride))
        {
            self.encode_row(src, row);
        }
    }

    fn encode_row(&self, src: &[u8], row: &mut [u8]) {
        match self.bytes {
            1 => row[..src.len()].copy_from_slice(src),
            2 => {
                for (&v, dst) in src.iter().zip(row.as_chunks_mut::<2>().0) {
                    let g = u16::from(v);
                    let rgb565 = (g >> 3) << 11 | (g >> 2) << 5 | (g >> 3);
                    dst.copy_from_slice(&rgb565.to_le_bytes());
                }
            }
            4 => {
                for (&v, dst) in src.iter().zip(row.as_chunks_mut::<4>().0) {
                    dst.copy_from_slice(&[v, v, v, 255]);
                }
            }
            _ => unreachable!(),
        }
    }
}

pub(super) struct Panel {
    fb: Framebuffer,
    screen: Screen,
    mode: Mode,
    saved: Vec<u8>,
    strip: Vec<u8>,
    #[cfg(feature = "development")]
    submissions: u64,
}

impl Panel {
    /// Allocates and faults the restore buffer while Nickel still runs, so the
    /// post-pause snapshot only copies into resident pages and the first Home
    /// frame can reach the panel sooner.
    pub(super) fn prefault_snapshot(screen: Screen) -> io::Result<Vec<u8>> {
        let file = File::options().read(true).write(true).open("/dev/fb0")?;
        let mode = Mode::read(&file, screen)?;
        let len = mode.stride * screen.height;
        let mut saved = vec![0u8; len];
        for page in saved.chunks_mut(4096) {
            // A non-zero sentinel keeps the allocation from sharing the zero
            // page; capture overwrites every byte once Nickel is paused.
            page[0] = 0xA5;
        }
        Ok(saved)
    }

    pub(super) fn open(screen: Screen, mut saved: Vec<u8>) -> io::Result<Self> {
        let file = File::options().read(true).write(true).open("/dev/fb0")?;
        let mode = Mode::read(&file, screen)?;
        diagnostic!("Framebuffer {mode:?}");
        let fb = Framebuffer::new(file, mode.stride * screen.height);
        #[cfg(feature = "development")]
        let start = Instant::now();
        fb.snapshot_into(&mut saved)?;
        diagnostic!(
            "Nickel snapshot {} bytes in {:?}",
            saved.len(),
            start.elapsed()
        );
        let strip = vec![255; mode.stride * 32];
        Ok(Self {
            fb,
            screen,
            mode,
            saved,
            strip,
            #[cfg(feature = "development")]
            submissions: 0,
        })
    }

    pub(super) fn inverted(&self) -> bool {
        self.mode.inverted
    }

    fn check_mode(&self) -> io::Result<()> {
        if Mode::read(&self.fb.file, self.screen)? != self.mode {
            return Err(Error::other("Nickel changed the framebuffer mode"));
        }
        Ok(())
    }

    // Every startup region spans whole rows. Reuse a white strip for blank
    // paper instead of expanding millions of identical grayscale pixels.
    fn rows(&mut self, region: Region, gray: Option<&[u8]>) -> io::Result<()> {
        let stride = self.mode.stride;
        let width = self.screen.width;
        assert_eq!((region.x, region.right), (0, width));
        if let Some(pixels) = gray {
            assert_eq!(pixels.len(), region.height() * width);
        } else {
            self.strip.fill(255);
        }
        let used = width * self.mode.bytes;
        for y in (region.y..region.bottom).step_by(32) {
            let bottom = (y + 32).min(region.bottom);
            let offset = y * stride;
            let strip = &mut self.strip[..(bottom - y) * stride];
            if used < stride {
                for (row, saved) in strip
                    .chunks_exact_mut(stride)
                    .zip(self.saved[offset..bottom * stride].chunks_exact(stride))
                {
                    row[used..].copy_from_slice(&saved[used..]);
                }
            }
            if let Some(pixels) = gray {
                self.mode.encode(
                    &pixels[(y - region.y) * width..(bottom - region.y) * width],
                    strip,
                );
            }
            self.fb.write(offset, strip)?;
        }
        Ok(())
    }

    pub(super) fn home(&mut self, surface: &Surface) -> io::Result<()> {
        self.check_mode()?;
        #[cfg(feature = "development")]
        let start = Instant::now();
        self.write_home(surface)?;
        diagnostic!(
            "Home write {} bytes in {:?}",
            self.fb.transferred,
            start.elapsed()
        );
        // Home is the first presented frame; establish a clean display on entry.
        self.refresh(self.screen.bounds(), true)
    }

    fn write_home(&mut self, surface: &Surface) -> io::Result<()> {
        self.rows(self.screen.bounds(), Some(surface.pixels()))
    }

    #[cfg(test)]
    fn write_status(&mut self, surface: &Surface, strip: Region) -> io::Result<()> {
        self.rows(
            strip,
            Some(&surface.pixels()[..strip.bottom * strip.width()]),
        )
    }

    // The opening position is already in the framebuffer. Reuse it without
    // another render or transfer, checking for queued touches at submission.
    pub(super) fn clean_opening(
        &mut self,
        safe: impl FnOnce() -> io::Result<bool>,
    ) -> io::Result<()> {
        self.check_mode()?;
        if safe()? {
            self.refresh(self.screen.bounds(), true)?;
            diagnostic!("Opening board clean submitted; physical completion unverified");
        }
        Ok(())
    }

    pub(super) fn menu(
        &mut self,
        surface: &Surface,
        damage: &[Region],
        clean_if_safe: impl FnOnce() -> io::Result<bool>,
    ) -> io::Result<()> {
        if damage.is_empty() {
            return Ok(());
        }
        self.check_mode()?;
        for &region in damage {
            self.write_menu_region(surface, region)?;
        }
        // Recheck touch safety only here, after framebuffer writes and
        // immediately before choosing the panel waveform. Submission is not
        // completion: no cleaning debt is acknowledged by this path.
        submit_menu(
            self.screen.bounds(),
            damage,
            clean_if_safe,
            |region, clean| self.refresh(region, clean),
        )
    }

    fn write_menu_region(&mut self, surface: &Surface, region: Region) -> io::Result<()> {
        let width = self.screen.width;
        let pixels = surface.pixels();
        if region.width() == width || !self.fb.mapped() {
            // Keep transfers batched when falling back to framebuffer syscalls.
            return self.rows(
                Region {
                    x: 0,
                    right: width,
                    ..region
                },
                Some(&pixels[region.y * width..region.bottom * width]),
            );
        }

        // A mapped framebuffer can accept just the damaged columns, without
        // per-row system calls or converting the blank margins of a dialog.
        let bytes = self.mode.bytes;
        let row = &mut self.strip[..region.width() * bytes];
        for y in region.y..region.bottom {
            let start = y * width + region.x;
            self.mode
                .encode_row(&pixels[start..start + region.width()], row);
            self.fb
                .write(y * self.mode.stride + region.x * bytes, row)?;
        }
        Ok(())
    }

    pub(super) fn restore(&mut self, until: Instant) -> io::Result<()> {
        // A driver call may return after emergency recovery has resumed Nickel.
        // Never start another transfer or submit a waveform past that boundary.
        let check_deadline = || -> io::Result<()> {
            if Instant::now() >= until {
                Err(io::ErrorKind::TimedOut.into())
            } else {
                Ok(())
            }
        };
        self.check_mode()?;
        check_deadline()?;
        #[cfg(feature = "development")]
        let start = Instant::now();
        self.fb.write(0, &self.saved)?;
        diagnostic!(
            "Nickel restore write {} bytes in {:?}",
            self.saved.len(),
            start.elapsed()
        );
        check_deadline()?;
        self.refresh(self.screen.bounds(), true)
    }

    #[cfg(feature = "development")]
    pub(super) fn summary(&self) {
        diagnostic!(
            "UI framebuffer bytes={}, driver submissions={}, physical completion unverified",
            self.fb.transferred,
            self.submissions
        );
    }

    fn refresh(&mut self, region: Region, clean: bool) -> io::Result<()> {
        // Mk7 MXCFB_SEND_UPDATE_V2: GC16, ambient temperature, no marker.
        // Libra 2's wait ioctl can hang. Submission is not completion: this
        // submission-only path never acknowledges cleaning or accounts board debt.
        let mut update = [0u32; 18];
        update[..8].copy_from_slice(&[
            region.y as u32,
            region.x as u32,
            region.width() as u32,
            region.height() as u32,
            2,
            u32::from(clean),
            0,
            0x1000,
        ]);
        // SAFETY: the ioctl exchanges a 72-byte mxcfb_update_data structure.
        if unsafe { libc::ioctl(self.fb.file.as_raw_fd(), 0x4048_462e, update.as_mut_ptr()) } < 0 {
            let error = Error::last_os_error();
            diagnostic!("Refresh submission failed: {:?}", error.kind());
            return Err(error);
        }
        #[cfg(feature = "development")]
        {
            self.submissions += 1;
        }
        Ok(())
    }
}

/// Select the waveform submission after the damaged regions were transferred.
/// A clean changes only the submission from N partial regions to one full
/// update; the framebuffer writes and their order remain identical.
fn submit_menu(
    full: Region,
    damage: &[Region],
    clean_if_safe: impl FnOnce() -> io::Result<bool>,
    mut submit: impl FnMut(Region, bool) -> io::Result<()>,
) -> io::Result<()> {
    if damage.is_empty() {
        return Ok(());
    }
    if clean_if_safe()? {
        submit(full, true)
    } else {
        for &region in damage {
            submit(region, false)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lichess_ink::{Navigation, Page, StatusLine, account::PairingCard, navigation};

    #[test]
    fn home_matches_full_frame_with_and_without_status() {
        let path = std::env::temp_dir().join(format!("ink-panel-{}", std::process::id()));
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        for (width, height) in [(1264, 1680), (1072, 1448)] {
            let screen = Screen::new(width, height);
            let stride = width.next_multiple_of(32) * 4;
            let size = stride * height;
            file.set_len(size as u64).unwrap();
            let mut panel = Panel {
                fb: Framebuffer::new(file.try_clone().unwrap(), size),
                screen,
                mode: Mode {
                    stride,
                    bytes: 4,
                    inverted: false,
                },
                saved: vec![99; size],
                strip: vec![255; stride * 32],
                #[cfg(feature = "development")]
                submissions: 0,
            };
            for status in [
                StatusLine::EMPTY,
                StatusLine {
                    battery: Some(12),
                    ..StatusLine::EMPTY
                },
            ] {
                let mut home = Surface::default();
                home.menu(Page::Home, screen.with_status(status), |_| {});
                panel.write_home(&home).unwrap();
                let mut full = vec![99; size];
                panel.mode.encode(home.pixels(), &mut full);
                assert!(
                    panel.fb.snapshot().unwrap() == full,
                    "direct Home frame and row padding"
                );
                let screen = home.screen();
                let mut nav = Navigation::default();
                nav.pairing(PairingCard::new("ABCD123456").unwrap());
                for next in [nav, Navigation::default()] {
                    let mut damage = Vec::new();
                    home.menu(next, screen, |r| damage.push(r));
                    assert_eq!(damage.len(), 1);
                    assert_eq!(damage[0], navigation::page_bounds(screen));
                    panel.write_menu_region(&home, damage[0]).unwrap();
                    panel.mode.encode(home.pixels(), &mut full);
                    assert!(panel.fb.snapshot().unwrap() == full);
                }
                let screen = Screen::new(width, height);
                for wifi in [Some(0), Some(75), None] {
                    let old = home.screen().status_height();
                    let next = screen.with_status(StatusLine { wifi, ..status });
                    home.menu(Page::Home, next, |_| {});
                    let strip = Region {
                        bottom: old.max(next.status_height()),
                        ..screen.bounds()
                    };
                    panel.write_status(&home, strip).unwrap();
                    panel.mode.encode(home.pixels(), &mut full);
                    assert!(
                        panel.fb.snapshot().unwrap() == full,
                        "stale Wi-Fi after connection change"
                    );
                }
            }
        }
    }

    #[test]
    fn dense_exit_submits_one_full_clean_or_the_original_partials() {
        let screen = Screen::new(1264, 1680);
        let full = screen.bounds();
        let damage = [
            Region {
                x: 0,
                y: 100,
                right: 1264,
                bottom: 300,
            },
            Region {
                x: 200,
                y: 400,
                right: 900,
                bottom: 800,
            },
        ];
        let mut calls = Vec::new();
        submit_menu(
            full,
            &damage,
            || Ok(true),
            |region, clean| {
                calls.push((region, clean));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, [(full, true)]);

        calls.clear();
        submit_menu(
            full,
            &damage,
            || Ok(false),
            |region, clean| {
                calls.push((region, clean));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, [(damage[0], false), (damage[1], false)]);

        calls.clear();
        submit_menu(
            full,
            &[],
            || panic!("empty damage must not poll"),
            |region, clean| {
                calls.push((region, clean));
                Ok(())
            },
        )
        .unwrap();
        assert!(calls.is_empty());

        // A queued safety check error propagates without submitting a waveform.
        calls.clear();
        let error = submit_menu(
            full,
            &damage,
            || Err(Error::other("poll failed")),
            |region, clean| {
                calls.push((region, clean));
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(calls.is_empty());
        let error = submit_menu(
            full,
            &damage,
            || Ok(true),
            |_, _| Err(Error::other("submission failed")),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        let error = submit_menu(
            full,
            &damage,
            || Ok(false),
            |_, _| Err(Error::other("submission failed")),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
    }

    #[test]
    fn empty_menu_damage_performs_no_work_or_safety_poll() {
        let path = std::env::temp_dir().join(format!("ink-panel-empty-{}", std::process::id()));
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(1).unwrap();
        let screen = Screen::new(1264, 1680);
        let mut panel = Panel {
            fb: Framebuffer::new(file, 1),
            screen,
            mode: Mode {
                stride: screen.width * 4,
                bytes: 4,
                inverted: false,
            },
            saved: Vec::new(),
            strip: vec![255; screen.width * 4 * 32],
            #[cfg(feature = "development")]
            submissions: 0,
        };
        let mut surface = Surface::default();
        surface.menu(Page::Home, screen, |_| {});
        panel
            .menu(&surface, &[], || Err(Error::other("must not poll")))
            .unwrap();
    }

    #[test]
    fn native_rows_preserve_padding_and_partial_play_matches_full_image() {
        let screen = Screen::new(1264, 1680).with_status(StatusLine {
            battery: Some(0),
            ..StatusLine::EMPTY
        });
        let mut surface = Surface::default();
        let bar = navigation::bounds(screen);
        for bytes in [1, 2, 4] {
            let stride = bytes * 1280;
            let mode = Mode {
                stride,
                bytes,
                inverted: false,
            };
            let mut frame = vec![99; stride * screen.height];
            surface.menu(Page::Home, screen, |_| {});
            mode.encode(surface.pixels(), &mut frame);
            let mark = (bar.bottom - 1) * stride + 16 * bytes;
            assert_eq!(frame[mark], 0);
            let mut regions = Vec::new();
            surface.menu(Page::Play, screen, |region| regions.push(region));
            assert_eq!(regions.len(), 2);
            assert!(regions.contains(&bar));
            for region in regions {
                for (y, row) in (region.y..region.bottom).zip(region.rows(screen.width)) {
                    let at = y * stride + region.x * bytes;
                    mode.encode_row(
                        &surface.pixels()[row],
                        &mut frame[at..at + region.width() * bytes],
                    );
                }
            }
            assert_eq!(frame[mark], 255);
            assert_eq!(frame[mark + 72 * bytes], 0);
            assert_eq!(frame[stride - 1], 99);
            let mut full = vec![99; frame.len()];
            mode.encode(surface.pixels(), &mut full);
            assert_eq!(frame, full);
        }
    }
}
