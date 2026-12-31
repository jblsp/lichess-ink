//! One independent writer starts on the first edit. An active save owns a
//! snapshot, and further edits coalesce on the event loop until it replies.
mod file;

use lichess_ink::{AnalysisSettings, Application, OtbPreferences, Theme, cloud::EngineSettings};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::mpsc::{self, SyncSender},
    thread,
};

const PATH: &str = "/mnt/onboard/.adds/lichess-ink/settings.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Preferences {
    theme: Theme,
    engine: EngineSettings,
    analysis: AnalysisSettings,
    otb: OtbPreferences,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::Light,
            engine: EngineSettings::for_device(Some(super::device::SEARCH_THREADS)),
            analysis: AnalysisSettings::default(),
            otb: OtbPreferences::default(),
        }
    }
}

struct Writer {
    jobs: SyncSender<(Preferences, Preferences)>,
    wake: UnixStream,
}

impl Writer {
    fn start(path: PathBuf) -> io::Result<Self> {
        let (jobs, work) = mpsc::sync_channel(1);
        let (wake, mut notify) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                for (previous, next) in work {
                    let result = file::save(&path, previous, next);
                    #[cfg(feature = "development")]
                    if let Err(err) = &result {
                        diagnostic!("Settings save failed: {:?}", err.kind());
                    }
                    // One byte acknowledges the sole outstanding snapshot.
                    if notify.write_all(&[u8::from(result.is_ok())]).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { jobs, wake })
    }
}

pub(super) struct Settings {
    path: PathBuf,
    writer: Option<Writer>,
    // None means the original was unsafe to edit. Leave it alone until relaunch.
    saved: Option<Preferences>,
    latest: Preferences,
    writing: Option<Preferences>,
    edited_while_writing: bool,
}

impl Settings {
    pub(super) fn load() -> Self {
        Self::load_at(PATH.into())
    }

    pub(super) fn load_at(path: PathBuf) -> Self {
        let saved = file::load(&path)
            .inspect_err(|_err| {
                diagnostic!(
                    "Settings unavailable; using session defaults: {:?}",
                    _err.kind()
                );
            })
            .ok();
        Self {
            path,
            writer: None,
            latest: saved.unwrap_or_default(),
            saved,
            writing: None,
            edited_while_writing: false,
        }
    }

    pub(super) fn apply(&self, app: &mut Application) {
        app.navigation.set_theme(self.latest.theme);
        app.analysis.set_settings(self.latest.engine);
        app.analysis.set_options(self.latest.analysis);
        app.game.preferences = self.latest.otb;
    }

    pub(super) fn wake(&self) -> Option<&UnixStream> {
        self.writing?;
        Some(&self.writer.as_ref()?.wake)
    }

    pub(super) fn observe(&mut self, app: &Application) {
        self.edit(Preferences {
            theme: app.navigation.theme(),
            engine: app.analysis.settings(),
            analysis: app.analysis.options(),
            otb: app.game.preferences,
        });
    }

    fn edit(&mut self, next: Preferences) {
        if next == self.latest {
            return;
        }
        self.latest = next;
        if self.writing.is_some() {
            self.edited_while_writing = true;
        } else {
            self.save_if_idle();
        }
    }

    pub(super) fn save_if_idle(&mut self) {
        if self.writing.is_some() {
            return;
        }
        let Some(previous) = self.saved.filter(|last| *last != self.latest) else {
            return;
        };
        if self.writer.is_none() {
            match Writer::start(self.path.clone()) {
                Ok(writer) => self.writer = Some(writer),
                Err(_err) => {
                    diagnostic!("Settings writer unavailable: {:?}", _err.kind());
                    return;
                }
            }
        }
        // The only producer sends again after the previous save was consumed
        // AND acknowledged. A busy writer never has to reject a newer edit.
        let writer = self.writer.as_ref().unwrap();
        if writer.jobs.try_send((previous, self.latest)).is_ok() {
            self.writing = Some(self.latest);
        } else {
            self.writer = None;
            diagnostic!("Settings writer stopped");
        }
    }

    pub(super) fn complete(&mut self) {
        let (Some(written), Some(writer)) = (self.writing, &mut self.writer) else {
            return;
        };
        let mut ack = [0];
        match writer.wake.read_exact(&mut ack) {
            Ok(()) if ack[0] == 1 => self.saved = Some(written),
            Ok(()) => {} // The writer logged the storage error.
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
            Err(_err) => {
                self.writer = None;
                diagnostic!("Settings writer lost: {:?}", _err.kind());
            }
        }
        self.writing = None;
        // Retry only a pending edit. A persistent error must not spin.
        if std::mem::take(&mut self.edited_while_writing) {
            self.save_if_idle();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (
        Settings,
        mpsc::Receiver<(Preferences, Preferences)>,
        UnixStream,
    ) {
        let (jobs, work) = mpsc::sync_channel(1);
        let (wake, notify) = UnixStream::pair().unwrap();
        wake.set_nonblocking(true).unwrap();
        let settings = Settings {
            path: PathBuf::new(),
            writer: Some(Writer { jobs, wake }),
            saved: Some(Preferences::default()),
            latest: Preferences::default(),
            writing: None,
            edited_while_writing: false,
        };
        (settings, work, notify)
    }

    #[test]
    fn edits_coalesce_while_the_queue_is_full_including_reverts() {
        let (mut settings, jobs, mut notify) = fixture();
        let original = Preferences::default();
        let mut first = original;
        first.engine.search_secs = 2;
        settings.edit(first);
        for i in 0..100 {
            let mut newer = first;
            newer.engine.threads = 1 + i % 4;
            settings.edit(newer);
        }
        settings.edit(original);
        settings.complete(); // spurious wake, still queued
        assert_eq!(jobs.try_recv().unwrap(), (original, first));
        assert!(jobs.try_recv().is_err());
        notify.write_all(&[1]).unwrap();
        settings.complete();
        assert_eq!(jobs.try_recv().unwrap(), (first, original));
        notify.write_all(&[1]).unwrap();
        settings.complete();
        assert!(settings.wake().is_none());
        assert_eq!(settings.saved, Some(original));
    }

    #[test]
    fn failure_does_not_spin_or_drop_a_newer_edit() {
        let (mut settings, jobs, mut notify) = fixture();
        let original = Preferences::default();
        let mut first = original;
        first.engine.threads = 2;
        let mut second = first;
        second.analysis.show_gauge = false;
        settings.edit(first);
        assert_eq!(jobs.try_recv().unwrap(), (original, first));
        notify.write_all(&[0]).unwrap();
        settings.complete();
        settings.edit(first);
        assert!(settings.wake().is_none());
        assert_eq!(settings.saved, Some(original));
        settings.edit(second);
        assert_eq!(jobs.try_recv().unwrap(), (original, second));
        settings.edit(first);
        notify.write_all(&[0]).unwrap();
        settings.complete();
        assert_eq!(jobs.try_recv().unwrap(), (original, first));
        drop(notify);
        settings.complete();
        assert!(settings.wake().is_none());
        assert_eq!(settings.saved, Some(original));
        settings.saved = None;
        settings.edit(second);
        assert!(settings.writer.is_none());
    }

    #[test]
    fn revisiting_a_failed_in_flight_value_still_counts_as_an_edit() {
        let (mut settings, jobs, mut notify) = fixture();
        let original = Preferences::default();
        let mut changed = original;
        changed.engine.search_secs = 2;
        settings.edit(changed);
        settings.edit(original);
        settings.edit(changed);
        assert_eq!(jobs.try_recv().unwrap(), (original, changed));
        notify.write_all(&[0]).unwrap();
        settings.complete();
        assert_eq!(jobs.try_recv().unwrap(), (original, changed));
        notify.write_all(&[0]).unwrap();
        settings.complete();
        assert!(settings.wake().is_none());
        assert!(jobs.try_recv().is_err());
    }
}
