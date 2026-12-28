//! Prepares the game's shaders before the game is played, while the launcher is open.
//!
//! The work is the runtime's: started with `--prepare=run` it is a worker, which makes everything
//! the player's settings need and leaves it where the game finds it. The launcher decides when: it
//! asks first (`--prepare=status`), starts the worker only when there is something to do, relays
//! what it says to the interface (`prepare-state` events), and passes on the player's pause.
//!
//! **Play always wins, and so does everything that changes what the worker reads.** Two processes of
//! the runtime at once may be given different stores of compiled shaders, so the worker is gone
//! before the game starts. Whatever needs it gone holds it ([`Preparation::hold`]): that stops it,
//! and when the last hold ends the launcher looks again.
//!
//! What they say to each other is one JSON object a line on the worker's standard output and one
//! word a line on its standard input. The end of its input ends the worker, so it never outlives the
//! launcher. Both the game and the worker are the runtime's executable: which one runs is told by
//! the locks they hold in the cache folder ([`game_running`]).
//!
//! Only a runtime whose `assets/launcher/capabilities.json` says it can is ever asked, since an
//! older one would start the game instead. For now that is on macOS alone.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Event with what the interface shows ([`View`]).
pub const EVENT: &str = "prepare-state";

/// The version of the worker's options and lines this launcher knows.
const VERSION: u64 = 1;

/// How the worker ends, besides 0 (done).
const EXIT_STOPPED: i32 = 10;
const EXIT_OTHER_WORKER: i32 = 11;
const EXIT_GAME_RUNNING: i32 = 12;
const EXIT_IMPOSSIBLE: i32 = 20;

/// The times of the talk with the worker; the tests' are shorter.
#[derive(Clone, Copy)]
struct Times {
    /// From a reason to look to looking, so that several changes in a row are one.
    settle: Duration,
    /// The longest answer to `--prepare=status`.
    status: Duration,
    /// A worker silent for this long hangs.
    silence: Duration,
    /// What a worker told to stop has to end.
    stop: Duration,
    /// Between looks at whether the game or another launcher's worker has ended.
    look: Duration,
}

const TIMES: Times = Times {
    settle: Duration::from_secs(1),
    status: Duration::from_secs(10),
    silence: Duration::from_secs(30),
    stop: Duration::from_secs(2),
    look: Duration::from_secs(5),
};

/// Whether the runtime in `runtime` can prepare the shaders by the version this launcher knows.
pub fn supported(runtime: &Path) -> bool {
    std::fs::read_to_string(runtime.join("assets/launcher/capabilities.json"))
        .is_ok_and(|text| supported_on(std::env::consts::OS, &text))
}

/// Whether a runtime on the system `os` that says `capabilities` of itself can: on macOS alone,
/// whatever it says elsewhere.
fn supported_on(os: &str, capabilities: &str) -> bool {
    if os != "macos" {
        return false;
    }
    let Ok(file) = serde_json::from_str::<serde_json::Value>(capabilities) else {
        return false;
    };
    file["format"] == 1 && file["prepare"]["version"] == VERSION
}

/// Whether another process holds the lock `name` in the cache folder. Asked without creating the
/// file, and let go at once: a launcher keeps neither lock.
fn lock_held(cache: &Path, name: &str) -> bool {
    std::fs::File::open(cache.join(name))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Whether the game runs, whoever started it: with a runtime that prepares shaders, by the lock the
/// game holds, since a worker is the same executable; with an older one, by its process.
pub fn game_running(runtime: &Path, cache: &Path) -> bool {
    if supported(runtime) {
        lock_held(cache, "game.lock")
    } else {
        crate::saves::runtime_running(&crate::runtime::executable_path(runtime))
    }
}

/// What the interface shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub state: Shown,
    /// Why it is paused: `asked`, `battery`, `low_power`, `heat`, or one this launcher does not know.
    pub reason: Option<String>,
    /// How far the state is, when it counts.
    pub done: u64,
    pub total: u64,
    /// How much more the disk needs free, for [`Shown::NoSpace`].
    pub missing_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shown {
    #[default]
    Hidden,
    Reading,
    Preparing,
    Paused,
    Done,
    Failed,
    NoSpace,
}

impl View {
    fn of(state: Shown) -> Self {
        Self { state, ..Self::default() }
    }
}

/// A line of the worker. Fields it does not have, or this launcher does not know, are left out.
#[derive(Debug, Clone, Deserialize)]
struct Line {
    prepare: u64,
    event: String,
    state: String,
    reason: Option<String>,
    #[serde(default)]
    done: u64,
    #[serde(default)]
    total: u64,
    missing_bytes: Option<u64>,
}

/// The line of the worker in `text`; `None` for anything else it prints.
fn read_line(text: &str) -> Option<Line> {
    serde_json::from_str::<Line>(text).ok().filter(|line| line.prepare == VERSION && line.event == "state")
}

/// What the interface shows for a line; `None` for one that changes nothing.
fn view_of(line: &Line) -> Option<View> {
    let state = match line.state.as_str() {
        // It has not begun to count: shown as the reading it goes on to.
        "starting" | "reading" => Shown::Reading,
        "preparing" => Shown::Preparing,
        "paused" => Shown::Paused,
        "done" => Shown::Done,
        "impossible" => match line.reason.as_deref() {
            Some("disk_space") => Shown::NoSpace,
            Some("nothing_to_prepare") => Shown::Hidden,
            _ => Shown::Failed,
        },
        _ => return None,
    };
    Some(View { state, reason: line.reason.clone(), done: line.done, total: line.total, missing_bytes: line.missing_bytes })
}

/// How a worker or a question ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Its exit code; `None` when a signal ended it.
    Exit(Option<i32>),
    /// It said nothing for too long, or did not answer in time, and was ended.
    Hung,
    /// It was let go: something needed it gone, or a newer look replaced this one.
    LetGo,
    NotStarted,
}

/// What to start: worked out when it is time to, since making the content's patch takes a while.
pub struct Job {
    pub runtime: PathBuf,
    pub cache: PathBuf,
    /// Where the launcher keeps what failed ([`Failures`]).
    pub failures: PathBuf,
    /// The arguments that say where things are and what is drawn with.
    pub arguments: Vec<String>,
}

/// Where what happens goes, and where the work to do comes from: the app, or a stand-in in the tests.
pub trait Host: Clone + Send + 'static {
    fn show(&self, view: &View);
    /// What to prepare now; `None` when nothing is to be (the setting is off, the game runs...).
    fn job(&self) -> Option<Job>;
}

/// The runtimes whose worker failed, so that one that always does is not started for ever: how many
/// times in a row, for the runtime it names.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Failures {
    runtime: String,
    times: u32,
}

/// After these failures in a row the worker is not started by itself again for the same runtime.
const FAILURES_ALLOWED: u32 = 2;

impl Failures {
    /// Those of the runtime `mark`; none when the file is of another one.
    fn read(path: &Path, mark: &str) -> Self {
        let read = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<Self>(&text).ok());
        read.filter(|failures| failures.runtime == mark).unwrap_or(Self { runtime: mark.to_owned(), times: 0 })
    }

    fn write(&self, path: &Path) {
        let written = if self.times == 0 {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            std::fs::write(path, serde_json::to_string(self).unwrap_or_default())
        };
        if let Err(error) = written {
            log::warn!("{} cannot be written: {error}", path.display());
        }
    }
}

/// Tells one installed runtime from another: its executable's size and time.
fn runtime_mark(runtime: &Path) -> String {
    let Ok(file) = std::fs::metadata(crate::runtime::executable_path(runtime)) else {
        return String::new();
    };
    let time = file.modified().ok().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}-{}", file.len(), time.unwrap_or_default().as_secs())
}

/// A process of the runtime at work.
struct Running {
    child: Child,
    input: Option<ChildStdin>,
}

#[derive(Default)]
struct Inner {
    /// Which look at the work is the current one: an older one's thread ends and says nothing more.
    look: u64,
    holds: usize,
    running: Option<Running>,
    /// What a hold still waits for: processes no longer in `running` that somebody is ending, and
    /// questions of what there is to do ([`Preparation::job`]).
    ending: usize,
    view: View,
    /// The player paused it, until they go on or the launcher closes.
    paused: bool,
    /// The player chose to go on without mains power, until the launcher closes.
    on_battery_too: bool,
    /// Everything was prepared since the launcher opened: said again whenever it still holds.
    finished: bool,
    /// A worker failed since the launcher opened: only the player tries again.
    failed: bool,
}

/// The preparation of the shaders; one for the whole launcher.
#[derive(Clone)]
pub struct Preparation {
    inner: Arc<Mutex<Inner>>,
    times: Times,
}

impl Default for Preparation {
    fn default() -> Self {
        Self { inner: Arc::default(), times: TIMES }
    }
}

/// Keeps the worker away until dropped.
pub struct Hold<H: Host> {
    preparation: Preparation,
    host: H,
}

impl<H: Host> Drop for Hold<H> {
    fn drop(&mut self) {
        self.preparation.lock().holds -= 1;
        self.preparation.look(&self.host);
    }
}

impl Preparation {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What the interface shows now.
    pub fn view(&self) -> View {
        self.lock().view.clone()
    }

    /// Ends the worker, waiting for it, and keeps it from starting until the hold is dropped.
    pub fn hold<H: Host>(&self, host: &H) -> Hold<H> {
        self.lock().holds += 1;
        let (_, running) = self.let_go(host);
        self.end(running, self.times.stop);
        // One that a look let go just before is somebody else's to end, and no less in the way; so is
        // the content's patch that a look may be making.
        while self.lock().ending > 0 {
            thread::sleep(Duration::from_millis(5));
        }
        Hold { preparation: self.clone(), host: host.clone() }
    }

    /// Looks at whether there is something to prepare, from the start: when the launcher opens, and
    /// after anything the answer depends on. A worker at work ends first. While held it does nothing.
    pub fn look<H: Host>(&self, host: &H) {
        let (mine, running) = self.let_go(host);
        let (preparation, host) = (self.clone(), host.clone());
        // Its end is waited for there: whoever asks may be the interface's thread.
        thread::spawn(move || {
            preparation.end(running, preparation.times.stop);
            preparation.work(&host, mine);
        });
    }

    /// Pauses until the player goes on.
    pub fn pause<H: Host>(&self, host: &H) {
        let mut inner = self.lock();
        inner.paused = true;
        // The worker says that it is paused as soon as it is; the interface need not wait.
        if matches!(inner.view.state, Shown::Reading | Shown::Preparing | Shown::Paused) {
            inner.view = View { state: Shown::Paused, reason: Some("asked".into()), ..inner.view.clone() };
            host.show(&inner.view);
        }
        inner.say("pause");
    }

    /// Goes on, also without mains power when that is what paused it.
    pub fn resume(&self) {
        let mut inner = self.lock();
        if !inner.paused && matches!(inner.view.reason.as_deref(), Some("battery" | "low_power")) {
            inner.on_battery_too = true;
        }
        inner.paused = false;
        inner.say("resume");
    }

    /// Tries again after a failure, at the player's word.
    pub fn retry<H: Host>(&self, host: &H) {
        if let Some(job) = self.job(host) {
            Failures::default().write(&job.failures);
        }
        self.lock().failed = false;
        self.look(host);
    }

    /// What there is to do, unless something holds the work. The answer may make the content's patch
    /// in the runtime folder, so a hold waits for it.
    fn job<H: Host>(&self, host: &H) -> Option<Job> {
        struct Asking<'a>(&'a Preparation);
        impl Drop for Asking<'_> {
            fn drop(&mut self) {
                self.0.lock().ending -= 1;
            }
        }
        let _asking = {
            let mut inner = self.lock();
            if inner.holds > 0 {
                return None;
            }
            inner.ending += 1;
            Asking(self)
        };
        host.job()
    }

    /// Takes the work from whoever does it and hides it: the number of the look that may follow, and
    /// the process to [`end`](Self::end).
    fn let_go<H: Host>(&self, host: &H) -> (u64, Option<Running>) {
        let mut inner = self.lock();
        inner.look += 1;
        show(host, &mut inner, View::default());
        let running = inner.take();
        (inner.look, running)
    }

    /// Ends a process taken from `running`, giving it `time` to do so by itself.
    fn end(&self, running: Option<Running>, time: Duration) {
        if let Some(running) = running {
            stop(running, time);
            self.lock().ending -= 1;
        }
    }

    /// The whole of a look, on a thread of its own.
    fn work<H: Host>(&self, host: &H, mine: u64) {
        if !self.wait(mine, self.times.settle) {
            return;
        }
        // Each time round is after something that kept the worker away has ended.
        loop {
            let Some(job) = self.job(host) else {
                return;
            };
            let mark = runtime_mark(&job.runtime);
            let mut failures = Failures::read(&job.failures, &mark);
            {
                let mut inner = self.lock();
                if inner.look != mine {
                    return;
                }
                if inner.failed {
                    show(host, &mut inner, View::of(Shown::Failed));
                    return;
                }
                if failures.times >= FAILURES_ALLOWED {
                    return;
                }
            }
            let mut answer = None;
            let end = self.run(&job, mine, &["--prepare=status".into()], None, |line| answer = Some(line));
            let Some(answer) = answer.filter(|_| matches!(end, End::Exit(Some(0 | EXIT_IMPOSSIBLE)))) else {
                log::info!("shaders: no answer to whether they are prepared ({end:?})");
                return;
            };
            log::info!("shaders: {} {}", answer.state, answer.reason.as_deref().unwrap_or_default());
            if answer.state == "impossible" {
                self.show(host, mine, view_of(&answer).unwrap_or_default());
                return;
            }
            if answer.state != "needed" {
                if answer.state == "done" && self.lock().finished {
                    self.show(host, mine, View::of(Shown::Done));
                }
                return;
            }
            // Paused by the player before: nothing starts until they go on.
            if self.lock().paused {
                self.show(host, mine, View { reason: Some("asked".into()), ..View::of(Shown::Paused) });
                while self.lock().paused {
                    if !self.wait(mine, Duration::from_millis(100)) {
                        return;
                    }
                }
            }
            let mut arguments = vec!["--prepare=run".to_owned()];
            if self.lock().on_battery_too {
                arguments.push("--prepare_on_battery=true".into());
            }
            let mut last = None;
            let started = Instant::now();
            let end = self.run(&job, mine, &arguments, Some(self.times.silence), |line| {
                if let Some(view) = view_of(&line) {
                    last = Some(view.state);
                    self.show(host, mine, view);
                }
            });
            log::info!("shaders: the preparation ended with {end:?} after {} s", started.elapsed().as_secs());
            match end {
                End::LetGo => return,
                End::Exit(Some(0)) if last == Some(Shown::Done) => {
                    Failures { times: 0, ..failures }.write(&job.failures);
                    self.lock().finished = true;
                    return;
                }
                End::Exit(Some(EXIT_IMPOSSIBLE)) if last.is_some() => return,
                // Something else has the cache folder: the interface shows nothing, and the launcher
                // looks again when it is free.
                End::Exit(Some(EXIT_STOPPED | EXIT_GAME_RUNNING | EXIT_OTHER_WORKER)) => {
                    self.show(host, mine, View::default());
                    loop {
                        if !self.wait(mine, self.times.look) {
                            return;
                        }
                        if !lock_held(&job.cache, "game.lock") && !lock_held(&job.cache, "prepare.lock") {
                            break;
                        }
                    }
                }
                _ => {
                    failures.times += 1;
                    failures.write(&job.failures);
                    let mut inner = self.lock();
                    if inner.look == mine {
                        inner.failed = true;
                        show(host, &mut inner, View::of(Shown::Failed));
                    }
                    return;
                }
            }
        }
    }

    /// Whether `mine` is still the current look after `time`, and nothing holds the work.
    fn wait(&self, mine: u64, time: Duration) -> bool {
        let until = Instant::now() + time;
        loop {
            {
                let inner = self.lock();
                if inner.look != mine || inner.holds > 0 {
                    return false;
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            thread::sleep(left.min(Duration::from_millis(50)));
        }
    }

    fn show<H: Host>(&self, host: &H, mine: u64, view: View) {
        let mut inner = self.lock();
        if inner.look != mine {
            return;
        }
        // A line written before the worker heard the player's pause.
        if inner.paused && matches!(view.state, Shown::Reading | Shown::Preparing) {
            return;
        }
        show(host, &mut inner, view);
    }

    /// Runs the runtime with `extra` and hands its lines to `said`, until it ends. With no `silence`
    /// it has the time of an answer in all; otherwise that long between two lines.
    fn run(&self, job: &Job, mine: u64, extra: &[String], silence: Option<Duration>, mut said: impl FnMut(Line)) -> End {
        let mut command = Command::new(crate::runtime::executable_path(&job.runtime));
        command
            .args(&job.arguments)
            .args(extra)
            .current_dir(&job.runtime)
            .env(crate::runtime::LAUNCHER_ENV, "1")
            // No Dock icon: macOS gives any program with a window library one otherwise.
            .env(crate::achievements::MAC_BACKGROUND_APP_HINT, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::host_env::use_host_env(&mut command);
        let output = {
            // Started under the lock: whoever wants it gone finds it, or it does not start.
            let mut inner = self.lock();
            if inner.look != mine || inner.holds > 0 {
                return End::LetGo;
            }
            let mut child = match command.spawn() {
                Ok(child) => child,
                Err(error) => {
                    log::warn!("The runtime cannot be started to prepare the shaders: {error}");
                    return End::NotStarted;
                }
            };
            let output = child.stdout.take();
            let input = child.stdin.take();
            inner.running = Some(Running { child, input });
            // Said between the arguments and now.
            if silence.is_some() && inner.paused {
                inner.say("pause");
            }
            output
        };
        let (sender, lines) = mpsc::channel();
        if let Some(output) = output {
            thread::spawn(move || {
                for text in BufReader::new(output).lines().map_while(Result::ok) {
                    if let Some(line) = read_line(&text) {
                        if sender.send(line).is_err() {
                            break;
                        }
                    }
                }
            });
        }
        let answer_by = Instant::now() + self.times.status;
        let hung = loop {
            let wait = silence.unwrap_or_else(|| answer_by.saturating_duration_since(Instant::now()));
            match lines.recv_timeout(wait) {
                Ok(line) => said(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => break false,
                Err(mpsc::RecvTimeoutError::Timeout) => break true,
            }
        };
        let running = {
            let mut inner = self.lock();
            if inner.look != mine { None } else { inner.take() }
        };
        // Taken by whoever let it go, who waits for its end.
        let Some(mut running) = running else {
            return End::LetGo;
        };
        // Its output ended because it did, or is about to.
        let code = if hung { None } else { wait_for(&mut running.child, self.times.stop) };
        self.end(Some(running), Duration::ZERO);
        code.map_or(End::Hung, End::Exit)
    }
}

impl Inner {
    /// Takes the process at work, for whoever then waits for its end.
    fn take(&mut self) -> Option<Running> {
        let running = self.running.take();
        self.ending += usize::from(running.is_some());
        running
    }

    /// Writes a word to the worker, if there is one. One that is ending does not hear it.
    fn say(&mut self, word: &str) {
        if let Some(input) = self.running.as_mut().and_then(|running| running.input.as_mut()) {
            let _ = writeln!(input, "{word}");
        }
    }
}

fn show<H: Host>(host: &H, inner: &mut Inner, view: View) {
    if inner.view != view {
        host.show(&view);
        inner.view = view;
    }
}

/// The exit code of `child` once it ends, within `time`.
fn wait_for(child: &mut Child, time: Duration) -> Option<Option<i32>> {
    let until = Instant::now() + time;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code()),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            Ok(None) => return None,
            Err(_) => return Some(None),
        }
    }
}

/// Tells the worker to stop and waits for it to end, `time` at most, after which it is killed: it
/// loses nothing but the piece it was at.
fn stop(mut running: Running, time: Duration) {
    if let Some(mut input) = running.input.take() {
        let _ = writeln!(input, "stop");
        // Dropped here: the end of its input says the same.
    }
    if wait_for(&mut running.child, time).is_none() {
        let _ = running.child.kill();
        let _ = running.child.wait();
    }
}

/// The files the tests stand in for the runtime with.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_support::TempFolder;
    use std::os::unix::fs::PermissionsExt;

    const TEST_TIMES: Times = Times {
        settle: Duration::from_millis(20),
        // Generous: a busy machine starts a shell late.
        status: Duration::from_secs(20),
        silence: Duration::from_secs(20),
        stop: Duration::from_millis(1500),
        look: Duration::from_millis(50),
    };

    /// A launcher whose runtime is a script. What it shows is kept, and each start is a line of the
    /// file `starts`.
    #[derive(Clone)]
    struct Bench {
        folder: Arc<TempFolder>,
        shown: Arc<Mutex<Vec<View>>>,
        wanted: Arc<std::sync::atomic::AtomicBool>,
        /// How long the answer of what there is to do takes, and whether it is being worked out.
        slow: Arc<Mutex<Duration>>,
        asking: Arc<std::sync::atomic::AtomicBool>,
        preparation: Preparation,
    }

    impl Host for Bench {
        fn show(&self, view: &View) {
            self.shown.lock().unwrap().push(view.clone());
        }

        fn job(&self) -> Option<Job> {
            self.asking.store(true, std::sync::atomic::Ordering::SeqCst);
            let slow = *self.slow.lock().unwrap();
            thread::sleep(slow);
            self.asking.store(false, std::sync::atomic::Ordering::SeqCst);
            self.wanted.load(std::sync::atomic::Ordering::SeqCst).then(|| Job {
                runtime: self.folder.to_path_buf(),
                cache: self.folder.to_path_buf(),
                failures: self.folder.join("failures.json"),
                arguments: vec!["--cache_root=here".into()],
            })
        }
    }

    impl Bench {
        /// `status` and `run` are what the script does for each; `needed` is there for the usual
        /// answer.
        fn new(name: &str, status: &str, run: &str) -> Self {
            Self::with_times(name, status, run, TEST_TIMES)
        }

        fn with_times(name: &str, status: &str, run: &str, times: Times) -> Self {
            let folder = TempFolder::new(name);
            let script = format!(
                "#!/bin/sh\n\
                 echo \"$@\" >> starts\n\
                 say() {{ echo \"{{\\\"prepare\\\":1,\\\"event\\\":\\\"state\\\",\\\"state\\\":$1}}\"; }}\n\
                 needed() {{ say '\"needed\",\"reason\":\"never\"'; }}\n\
                 listen() {{ while read -r word; do echo \"$word\" >> words; case $word in \
                 pause) say '\"paused\",\"reason\":\"asked\",\"done\":3,\"total\":9';; \
                 resume) say '\"preparing\",\"done\":4,\"total\":9';; \
                 stop) exit 10;; esac; done; echo end >> words; exit 10; }}\n\
                 case \"$*\" in *--prepare=status*) {status};; *) {run};; esac\n"
            );
            let runtime = crate::runtime::executable_path(&folder);
            std::fs::write(&runtime, script).unwrap();
            std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
            Self {
                folder: Arc::new(folder),
                shown: Arc::default(),
                wanted: Arc::new(true.into()),
                slow: Arc::default(),
                asking: Arc::default(),
                preparation: Preparation { inner: Arc::default(), times },
            }
        }

        fn look(&self) {
            self.preparation.look(self);
        }

        fn text(&self, file: &str) -> String {
            std::fs::read_to_string(self.folder.join(file)).unwrap_or_default()
        }

        fn state(&self) -> Shown {
            self.preparation.view().state
        }

        fn until(&self, what: &str, holds: impl Fn(&Self) -> bool) {
            let until = Instant::now() + Duration::from_secs(20);
            while !holds(self) {
                assert!(Instant::now() < until, "{what}: {:?}, starts:\n{}", self.shown.lock().unwrap(), self.text("starts"));
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn starts(&self) -> usize {
            self.text("starts").lines().count()
        }
    }

    const WORKING: &str = "say '\"preparing\",\"done\":3,\"total\":9'; listen";

    #[test]
    fn a_hold_waits_for_the_question_of_what_there_is_to_do() {
        let bench = Bench::new("prepare-asking", "needed", WORKING);
        *bench.slow.lock().unwrap() = Duration::from_millis(400);
        bench.look();
        bench.until("asking", |b| b.asking.load(std::sync::atomic::Ordering::SeqCst));
        let hold = bench.preparation.hold(&bench);
        // It may be making the content's patch, which Play would make as well.
        assert!(!bench.asking.load(std::sync::atomic::Ordering::SeqCst));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(bench.starts(), 0, "nothing starts under a hold");
        drop(hold);
        bench.until("work after the hold", |b| b.state() == Shown::Preparing);
        drop(bench.preparation.hold(&bench));
    }

    #[test]
    fn a_whole_preparation_is_shown_and_stays_said() {
        let bench = Bench::new(
            "prepare-whole",
            "if [ -f prepared ]; then say '\"done\"'; else needed; fi",
            "echo some log line; say '\"starting\"'; say '\"reading\",\"done\":1,\"total\":2'; \
             say '\"dancing\"'; say '\"preparing\",\"done\":5,\"total\":9,\"mood\":\"good\"'; touch prepared; say '\"done\",\"done\":9,\"total\":9'",
        );
        bench.look();
        bench.until("done", |b| b.state() == Shown::Done && b.preparation.lock().finished);
        let states: Vec<_> = bench.shown.lock().unwrap().iter().map(|view| view.state).collect();
        assert_eq!(states, [Shown::Reading, Shown::Reading, Shown::Preparing, Shown::Done]);
        assert!(bench.text("starts").contains("--cache_root=here --prepare=run"));
        // A game played in between: it is said again, with nothing started but the question.
        drop(bench.preparation.hold(&bench));
        bench.until("asked again", |b| b.starts() == 3 && b.state() == Shown::Done);
    }

    #[test]
    fn nothing_is_shown_nor_started_when_nothing_is_needed() {
        let bench = Bench::new("prepare-ready", "say '\"done\"'", WORKING);
        bench.look();
        bench.until("asked", |b| b.starts() == 1);
        thread::sleep(Duration::from_millis(200));
        assert_eq!((bench.starts(), bench.state()), (1, Shown::Hidden));
        bench.wanted.store(false, std::sync::atomic::Ordering::SeqCst);
        bench.look();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(bench.starts(), 1);
    }

    #[test]
    fn the_player_pauses_and_goes_on() {
        let bench = Bench::new("prepare-pause", "needed", WORKING);
        bench.look();
        bench.until("working", |b| b.state() == Shown::Preparing);
        bench.preparation.pause(&bench);
        assert_eq!(bench.state(), Shown::Paused);
        bench.until("heard", |b| b.text("words") == "pause\n");
        // A new look keeps the pause: no worker starts until the player goes on.
        let starts = bench.starts();
        bench.look();
        bench.until("paused again", |b| b.starts() == starts + 1 && b.state() == Shown::Paused);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(bench.starts(), starts + 1);
        bench.preparation.resume();
        bench.until("working again", |b| b.state() == Shown::Preparing);
        drop(bench.preparation.hold(&bench));
        bench.wanted.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn going_on_without_mains_power_lasts() {
        let bench = Bench::new(
            "prepare-battery",
            "needed",
            "case \"$*\" in *on_battery=true*) say '\"preparing\",\"done\":1,\"total\":9';; \
             *) say '\"paused\",\"reason\":\"battery\",\"done\":1,\"total\":9';; esac; listen",
        );
        bench.look();
        bench.until("paused", |b| b.state() == Shown::Paused);
        assert_eq!(bench.preparation.view().reason.as_deref(), Some("battery"));
        bench.preparation.resume();
        bench.until("goes on", |b| b.state() == Shown::Preparing && b.text("words") == "resume\n");
        bench.look();
        bench.until("started for battery too", |b| b.text("starts").contains("--prepare=run --prepare_on_battery=true"));
        let _held = bench.preparation.hold(&bench);
    }

    #[test]
    fn whatever_needs_it_gone_waits_for_its_end() {
        let bench = Bench::new("prepare-hold", "needed", WORKING);
        bench.look();
        bench.until("working", |b| b.state() == Shown::Preparing);
        let held = bench.preparation.hold(&bench);
        assert!(bench.text("words").starts_with("stop\n"));
        assert_eq!(bench.state(), Shown::Hidden);
        let starts = bench.starts();
        bench.look();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(bench.starts(), starts);
        drop(held);
        bench.until("goes on after", |b| b.starts() == starts + 2);
        let _held = bench.preparation.hold(&bench);
    }

    #[test]
    fn a_worker_that_ignores_the_stop_is_killed() {
        let bench = Bench::new("prepare-deaf", "needed", "echo $$ > number; say '\"preparing\",\"done\":1,\"total\":9'; exec sleep 60");
        bench.look();
        bench.until("working", |b| b.state() == Shown::Preparing);
        let before = Instant::now();
        let _held = bench.preparation.hold(&bench);
        assert!(before.elapsed() < Duration::from_secs(5));
        let number = bench.text("number").trim().to_owned();
        assert!(!Command::new("kill").args(["-0", &number]).stderr(Stdio::null()).status().unwrap().success());
    }

    #[test]
    fn the_end_of_its_input_reaches_the_worker() {
        let bench = Bench::new("prepare-gone", "needed", WORKING);
        bench.look();
        bench.until("working", |b| b.state() == Shown::Preparing);
        // As when the launcher crashes: nothing is said, the pipe just closes.
        bench.preparation.lock().running.as_mut().unwrap().input = None;
        bench.until("ended", |b| b.text("words") == "end\n");
        let _held = bench.preparation.hold(&bench);
    }

    #[test]
    fn it_waits_for_a_game_or_another_worker_to_end() {
        for (code, name) in [(EXIT_GAME_RUNNING, "game.lock"), (EXIT_OTHER_WORKER, "prepare.lock")] {
            let bench = Bench::new("prepare-busy", "needed", &format!("if [ -f free ]; then {WORKING}; else exit {code}; fi"));
            let lock = std::fs::File::create(bench.folder.join(name)).unwrap();
            lock.lock().unwrap();
            bench.look();
            bench.until("tried", |b| b.starts() == 2);
            thread::sleep(Duration::from_millis(300));
            assert_eq!((bench.starts(), bench.state()), (2, Shown::Hidden));
            std::fs::write(bench.folder.join("free"), "").unwrap();
            drop(lock);
            bench.until("works", |b| b.state() == Shown::Preparing);
            let _held = bench.preparation.hold(&bench);
        }
    }

    #[test]
    fn a_failure_is_said_and_not_repeated_for_ever() {
        let bench = Bench::new("prepare-fails", "needed", "exit 1");
        bench.look();
        bench.until("failed", |b| b.state() == Shown::Failed);
        assert_eq!(bench.starts(), 2);
        // Looking again tries nothing, and still says it.
        bench.look();
        bench.until("still failed", |b| b.state() == Shown::Failed);
        assert_eq!(bench.starts(), 2);
        // The next launcher tries once more, and the one after it no longer does.
        let next = Bench { preparation: Preparation { inner: Arc::default(), times: TEST_TIMES }, ..bench.clone() };
        next.look();
        next.until("failed again", |b| b.state() == Shown::Failed);
        assert_eq!(next.starts(), 4);
        let last = Bench { preparation: Preparation { inner: Arc::default(), times: TEST_TIMES }, ..bench.clone() };
        last.look();
        thread::sleep(Duration::from_millis(200));
        assert_eq!((last.starts(), last.state()), (4, Shown::Hidden));
        // The player may always try.
        last.preparation.retry(&last);
        last.until("tried", |b| b.starts() == 6 && b.state() == Shown::Failed);
    }

    #[test]
    fn a_silent_worker_is_ended() {
        let times = Times { silence: Duration::from_millis(500), ..TEST_TIMES };
        let bench = Bench::with_times("prepare-silent", "needed", "say '\"starting\"'; exec sleep 60", times);
        bench.look();
        bench.until("failed", |b| b.state() == Shown::Failed);
    }

    #[test]
    fn no_answer_starts_nothing() {
        let times = Times { status: Duration::from_millis(500), ..TEST_TIMES };
        for status in ["exec sleep 60", "exit 1", "echo what", ":"] {
            let bench = Bench::with_times("prepare-dumb", status, WORKING, times);
            bench.look();
            bench.until("asked", |b| b.starts() == 1);
            thread::sleep(Duration::from_millis(800));
            assert_eq!((bench.starts(), bench.state()), (1, Shown::Hidden), "{status}");
        }
    }

    #[test]
    fn what_makes_it_impossible_is_told_apart() {
        for (reason, state) in [
            ("\"disk_space\",\"missing_bytes\":1200000000", Shown::NoSpace),
            ("\"graphics_card\"", Shown::Failed),
            ("\"something_new\"", Shown::Failed),
        ] {
            let said = format!("say '\"impossible\",\"reason\":{reason}'; exit 20");
            for (status, run) in [("needed", said.as_str()), (said.as_str(), WORKING)] {
                let bench = Bench::new("prepare-impossible", status, run);
                bench.look();
                bench.until("told", |b| b.state() == state);
                if state == Shown::NoSpace {
                    assert_eq!(bench.preparation.view().missing_bytes, Some(1_200_000_000));
                }
            }
        }
        let line = read_line(r#"{"prepare":1,"event":"state","state":"impossible","reason":"nothing_to_prepare"}"#).unwrap();
        assert_eq!(view_of(&line).unwrap().state, Shown::Hidden);
    }

    #[test]
    fn only_lines_of_a_known_version_count() {
        assert!(read_line(r#"{"prepare":1,"event":"state","state":"starting"}"#).is_some());
        for other in [
            "",
            "[info] something",
            r#"{"prepare":2,"event":"state","state":"starting"}"#,
            r#"{"prepare":1,"event":"other","state":"starting"}"#,
            r#"{"event":"state","state":"starting"}"#,
        ] {
            assert!(read_line(other).is_none(), "{other}");
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn only_a_runtime_that_says_so_is_asked() {
        let runtime = TempFolder::new("prepare-capabilities");
        assert!(!supported(&runtime));
        let folder = runtime.join("assets/launcher");
        std::fs::create_dir_all(&folder).unwrap();
        for (text, can) in [
            (r#"{ "format": 1, "prepare": { "version": 1 } }"#, true),
            (r#"{ "format": 1, "prepare": { "version": 1, "more": true }, "other": 3 }"#, true),
            (r#"{ "format": 1, "prepare": { "version": 2 } }"#, false),
            (r#"{ "format": 1 }"#, false),
            ("not json", false),
        ] {
            std::fs::write(folder.join("capabilities.json"), text).unwrap();
            assert_eq!(supported(&runtime), can, "{text}");
        }
    }

    #[test]
    fn nothing_of_it_on_windows_and_linux() {
        let says_so = r#"{ "format": 1, "prepare": { "version": 1 } }"#;
        assert!(supported_on("macos", says_so));
        assert!(!supported_on("windows", says_so));
        assert!(!supported_on("linux", says_so));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_worker_is_not_taken_for_the_game() {
        let runtime = TempFolder::new("prepare-which");
        std::fs::create_dir_all(runtime.join("assets/launcher")).unwrap();
        std::fs::write(runtime.join("assets/launcher/capabilities.json"), r#"{ "format": 1, "prepare": { "version": 1 } }"#).unwrap();
        // Nobody asks by making the file.
        assert!(!game_running(&runtime, &runtime));
        assert!(!runtime.join("game.lock").exists());
        let worker = std::fs::File::create(runtime.join("prepare.lock")).unwrap();
        worker.lock().unwrap();
        assert!(!game_running(&runtime, &runtime));
        let game = std::fs::File::create(runtime.join("game.lock")).unwrap();
        assert!(!game_running(&runtime, &runtime));
        game.lock().unwrap();
        assert!(game_running(&runtime, &runtime));
        drop(game);
        assert!(!game_running(&runtime, &runtime));
    }
}
