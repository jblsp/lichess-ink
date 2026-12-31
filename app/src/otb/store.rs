//! Adapter-side persistence. One write in flight, with newer changes coalesced
//! in live state until acknowledged. No wall time is charged between launches.
use super::*;
use serde::{Deserialize, Serialize};
use shakmaty::{CastlingMode, uci::UciMove};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

#[derive(Serialize, Deserialize)]
struct Save {
    #[serde(default)]
    control: Option<TimeControl>,
    flipped: bool,
    times: Times,
    moves: String,
    clocks: Vec<Times>,
}

impl Save {
    fn capture(game: &OverTheBoard) -> Self {
        use std::fmt::Write;
        if game.finished() || game.needs_setup() {
            return Self {
                control: None,
                flipped: false,
                times: [TimeControl::default().initial(); 2],
                moves: String::new(),
                clocks: Vec::new(),
            };
        }
        let mut moves = String::with_capacity(game.history.len() * 6);
        for m in game.board.moves() {
            write!(moves, "{} ", m.to_uci(CastlingMode::Standard)).unwrap();
        }
        Self {
            control: Some(game.control),
            flipped: game.board.flipped,
            times: game.times,
            moves,
            clocks: game.history[1..].to_vec(),
        }
    }
    fn restore(self) -> Option<OverTheBoard> {
        // Old 5+0 saves omit control. An empty legacy line also marks a finished game.
        let legacy = TimeControl {
            enabled: true,
            minutes: 5,
            increment: 0,
        };
        if self.control.is_none() && self.clocks.is_empty() {
            return (self.moves.is_empty()
                && (self.times == [Duration::ZERO; 2] || self.times == [legacy.initial(); 2]))
                .then(OverTheBoard::default);
        }
        let control = self.control.unwrap_or(legacy);
        if !control.valid() {
            return None;
        }
        let mut game = OverTheBoard::configured(control);
        let now = Instant::now();
        let mut moves = self.moves.split_ascii_whitespace();
        for mut times in self.clocks {
            let uci = moves.next()?;
            // Snapshots include the increment. Replay charges elapsed time first.
            let side = game.side();
            times[side] = times[side].checked_sub(game.increment())?;
            if game.finished() || !valid_times(&game, times) {
                return None;
            }
            let m = uci
                .parse::<UciMove>()
                .ok()?
                .to_move(game.board.position())
                .ok()?;
            game.board.play_variation(&[m]);
            game.times = times;
            game.played(now);
        }
        if moves.next().is_some() || !valid_times(&game, self.times) || game.finished() {
            return None;
        }
        game.times = self.times;
        game.board.flipped = self.flipped;
        game.running = None;
        game.save_revision = 0;
        Some(game)
    }
}

fn valid_times(game: &OverTheBoard, next: Times) -> bool {
    if !game.control.enabled || game.history.len() <= 2 {
        return next == game.times;
    }
    let side = game.side();
    next[1 - side] == game.times[1 - side]
        && !next[side].is_zero()
        && next[side] <= game.times[side]
}

fn read(path: &Path) -> io::Result<OverTheBoard> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.read(true).open(path)?;
    let meta = file.metadata()?;
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    let save: Save = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    save.restore().ok_or_else(invalid)
}

fn write(path: &Path, save: Save) -> io::Result<()> {
    let nonce = getrandom::u64().map_err(|_| io::Error::other("game temp name failed"))?;
    let temp = path.with_file_name(format!(".game-{nonce:016x}.tmp"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    let publish = || -> io::Result<()> {
        file.write_all(&serde_json::to_vec(&save)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    };
    if let Err(e) = publish() {
        let _ = fs::remove_file(temp);
        return Err(e);
    }
    #[cfg(unix)]
    fs::File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

struct Writer {
    jobs: mpsc::SyncSender<Save>,
    replies: mpsc::Receiver<io::Result<()>>,
}
impl Writer {
    fn start(path: PathBuf) -> io::Result<Self> {
        let (jobs, rx) = mpsc::sync_channel(1);
        let (tx, replies) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("game-save".into())
            .spawn(move || {
                for save in rx {
                    if tx.send(write(&path, save)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { jobs, replies })
    }
}

pub struct GameStore {
    path: PathBuf,
    writer: Option<Writer>,
    writing: Option<u64>,
    attempted: u64,
    saved: u64,
}
impl GameStore {
    pub fn load(path: PathBuf) -> io::Result<(Self, OverTheBoard)> {
        let game = match read(&path) {
            Ok(game) => game,
            Err(e) if e.kind() == io::ErrorKind::NotFound => OverTheBoard::default(),
            Err(e) => return Err(e),
        };
        Ok((
            Self {
                path,
                writer: None,
                writing: None,
                attempted: 0,
                saved: 0,
            },
            game,
        ))
    }
    pub fn pending(&self) -> bool {
        self.writing.is_some()
    }
    pub fn poll(&mut self, game: &OverTheBoard) -> io::Result<()> {
        let mut result = Ok(());
        if let Some(id) = self.writing {
            match self.writer.as_ref().unwrap().replies.try_recv() {
                Ok(Ok(())) => self.saved = id,
                Ok(Err(e)) => result = Err(e),
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(_) => {
                    self.writer = None;
                    result = Err(io::ErrorKind::BrokenPipe.into());
                }
            }
            self.writing = None;
        }
        if self.attempted != game.save_revision {
            self.attempted = game.save_revision;
            if self.writer.is_none() {
                self.writer = Some(Writer::start(self.path.clone())?);
            }
            if self
                .writer
                .as_ref()
                .unwrap()
                .jobs
                .try_send(Save::capture(game))
                .is_err()
            {
                self.writer = None;
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.writing = Some(game.save_revision);
        }
        result
    }
    pub fn retry(&mut self) {
        if !self.pending() {
            self.attempted = self.saved;
        }
    }
}

#[cfg(test)]
#[test]
fn restores_increment_untimed_and_legacy_games_without_saving_drafts() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    for control in [
        TimeControl::default(),
        TimeControl {
            enabled: true,
            minutes: 5,
            increment: 0,
        },
        TimeControl {
            enabled: true,
            minutes: 15,
            increment: 10,
        },
        TimeControl {
            enabled: false,
            minutes: 5,
            increment: 0,
        },
    ] {
        let mut game = OverTheBoard::configured(control);
        assert!(Save::capture(&game).restore().unwrap().setup.is_none());
        for (a, b) in [
            (shakmaty::Square::E2, shakmaty::Square::E4),
            (shakmaty::Square::D7, shakmaty::Square::D5),
            (shakmaty::Square::E4, shakmaty::Square::D5),
        ] {
            let point = |sq| s.for_game().square(sq).center();
            game.gesture(
                s,
                Gesture::Drop {
                    from: point(a),
                    at: point(b),
                },
                t,
            );
        }
        game.tick(t + Duration::from_secs(3));
        game.setup = Some(Draft::new(
            TimeControl {
                enabled: false,
                minutes: 20,
                increment: 7,
            },
            !game.board.flipped,
        ));
        let save = Save::capture(&game);
        let mut json = serde_json::to_value(&save).unwrap();
        if control.enabled && control.minutes == 5 {
            json.as_object_mut().unwrap().remove("control");
        }
        let restored = serde_json::from_value::<Save>(json)
            .unwrap()
            .restore()
            .unwrap();
        assert_eq!(restored.control, control);
        assert_eq!(restored.board.flipped, game.board.flipped);
        assert_eq!(restored.history, game.history);
        assert_eq!(restored.times, game.times);
        assert_eq!(restored.board.progress(), (3, 3));
        assert!(restored.setup.is_none());
        let mut corrupt = save;
        corrupt.clocks[2][0] += Duration::from_secs(1);
        assert!(corrupt.restore().is_none());
    }
}
