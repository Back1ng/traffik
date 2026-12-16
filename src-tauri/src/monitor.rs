use crate::history::{History, Summary};
use crate::process::{LaunchError, Session};
use chrono::Local;
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use traffik_meter::{GEO_EDITION, Report};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Starting,
    Authorizing,
    Running,
    Offline,
    Permission,
    #[cfg(any(windows, test))]
    MissingDriver,
    Failed,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub phase: Phase,
    pub interfaces: Vec<String>,
    pub errors: Vec<String>,
    pub dropped: u64,
    pub storage_error: Option<String>,
    pub authorization_error: Option<String>,
}

impl Status {
    fn apply(&mut self, report: Report) {
        self.authorization_error = None;
        self.phase = if report.access_denied {
            Phase::Permission
        } else if !report.interfaces.is_empty() {
            Phase::Running
        } else if report.errors.is_empty() {
            Phase::Offline
        } else {
            Phase::Failed
        };
        self.interfaces = report.interfaces;
        self.errors = report.errors;
        self.dropped += report.dropped;
    }

    fn fail(&mut self, error: LaunchError) {
        let (phase, description) = match error {
            #[cfg(any(windows, test))]
            LaunchError::DriverMissing => (Phase::MissingDriver, "Для Windows нужен Npcap.".into()),
            #[cfg(any(unix, test))]
            LaunchError::Authorization(reason) => {
                self.authorization_error = Some(reason.clone());
                (Phase::Permission, reason)
            }
            LaunchError::Other(reason) => (Phase::Failed, reason),
        };
        self.phase = phase;
        self.errors = vec![description];
        self.interfaces.clear();
    }

    fn needs_attention(&self) -> bool {
        !matches!(
            self.phase,
            Phase::Starting | Phase::Authorizing | Phase::Running | Phase::Offline
        ) || self.storage_error.is_some()
    }
}

struct State {
    history: History,
    status: Status,
    // Startup failures (e.g. a read-only data directory) must stay visible
    // while recording to a temporary in-memory database.
    temporary_database: bool,
}

impl State {
    fn open(directory: &Path) -> Result<Self, rusqlite::Error> {
        let mut status = Status::default();
        let database = std::fs::create_dir_all(directory)
            .map_err(|error| error.to_string())
            .and_then(|_| {
                History::open(&directory.join("traffic.sqlite3")).map_err(|error| error.to_string())
            });
        let temporary_database = database.is_err();
        let history = match database {
            Ok(history) => history,
            Err(reason) => {
                status.storage_error = Some(format!(
                    "История недоступна. Новые значения хранятся только до выхода. {reason}"
                ));
                History::open(Path::new(":memory:"))?
            }
        };
        Ok(Self {
            history,
            status,
            temporary_database,
        })
    }

    fn record(&mut self, mut report: Report) {
        let saved = self.history.record(
            std::mem::take(&mut report.samples),
            std::mem::take(&mut report.applications),
        );
        if !self.temporary_database {
            self.status.storage_error = saved.err().map(|error| {
                format!("Не удалось записать историю. Повторим сохранение автоматически. {error}")
            });
        }
        self.status.apply(report);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    summary: Summary,
    status: Status,
    platform: &'static str,
    edition: &'static str,
    tray_available: bool,
}

struct Worker {
    stopping: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

fn stop_worker(active: &mut Option<Worker>, timeout: Duration) -> Result<(), String> {
    let Some(worker) = active.as_ref() else {
        return Ok(());
    };
    worker.stopping.store(true, Ordering::Relaxed);
    let started = Instant::now();
    while !worker.thread.is_finished() {
        if started.elapsed() >= timeout {
            // Keep the handle so another retry cannot start a second counter.
            return Err(
                "Счётчик ещё завершает работу. Повторите попытку через несколько секунд.".into(),
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
    let finished = active.take().expect("the worker was present");
    finished
        .thread
        .join()
        .map_err(|_| "Ошибка остановки счётчика.".to_string())
}

pub struct Monitor {
    state: Arc<Mutex<State>>,
    worker: Mutex<Option<Worker>>,
}

impl Monitor {
    pub fn new(directory: &Path) -> rusqlite::Result<Self> {
        Ok(Self {
            state: Arc::new(Mutex::new(State::open(directory)?)),
            worker: Mutex::new(None),
        })
    }

    pub fn snapshot(&self, tray_available: bool) -> Result<Snapshot, String> {
        let state = self.state.lock().unwrap();
        let summary = state
            .history
            .summary(Local::now().naive_local())
            .map_err(|error| format!("Не удалось прочитать историю. {error}"))?;
        Ok(Snapshot {
            summary,
            status: state.status.clone(),
            platform: std::env::consts::OS,
            edition: GEO_EDITION.trim(),
            tray_available,
        })
    }

    pub fn start(
        &self,
        elevated: bool,
        on_blocked: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        let mut active = self.worker.lock().unwrap();
        let phase = self.state.lock().unwrap().status.phase;
        if elevated && (cfg!(windows) || phase != Phase::Permission) {
            return Err("Запрос разрешения сейчас не требуется.".into());
        }
        if active.is_some()
            && matches!(phase, Phase::Running | Phase::Authorizing | Phase::Starting)
        {
            return Err("Счётчик уже запущен.".into());
        }
        stop_worker(&mut active, Duration::from_secs(3))?;
        let state = self.state.clone();
        {
            let mut current = state.lock().unwrap();
            current.status.phase = if elevated {
                Phase::Authorizing
            } else {
                Phase::Starting
            };
            current.status.errors.clear();
            current.status.interfaces.clear();
            current.status.authorization_error = None;
        }

        let stopping = Arc::new(AtomicBool::new(false));
        let stop_signal = stopping.clone();
        let thread = thread::spawn(move || {
            let mut notify = Some(on_blocked);
            let result = Session::open(elevated, &stop_signal).and_then(|mut session| {
                session
                    .receive(&stop_signal, |report| {
                        let needs_attention = {
                            let mut current = state.lock().unwrap();
                            current.record(report);
                            current.status.needs_attention()
                        };
                        if needs_attention && let Some(show) = notify.take() {
                            show();
                        }
                    })
                    .map_err(LaunchError::Other)
            });

            if let Err(error) = result
                && !stop_signal.load(Ordering::Relaxed)
            {
                state.lock().unwrap().status.fail(error);
                if let Some(show) = notify {
                    show();
                }
            }
        });
        *active = Some(Worker { stopping, thread });
        Ok(())
    }

    pub fn shutdown(&self) {
        if let Err(error) = stop_worker(&mut self.worker.lock().unwrap(), Duration::from_secs(3)) {
            eprintln!("{error}");
        }
        if let Err(error) = self.state.lock().unwrap().history.flush() {
            eprintln!("Не удалось сохранить последние значения. {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use traffik_meter::Traffic;

    #[test]
    fn denied_capture_does_not_look_like_zero_usage() {
        let mut status = Status::default();
        status.apply(Report {
            access_denied: true,
            ..Report::default()
        });
        assert_eq!(status.phase, Phase::Permission);
        assert!(status.needs_attention());
        status.apply(Report::default());
        assert_eq!(status.phase, Phase::Offline);
        assert!(!status.needs_attention());
    }

    #[test]
    fn missing_driver_and_cancelled_permission_are_distinct() {
        let mut status = Status::default();
        status.fail(LaunchError::DriverMissing);
        assert_eq!(status.phase, Phase::MissingDriver);
        status.fail(LaunchError::Authorization("Отменено".into()));
        assert_eq!(status.phase, Phase::Permission);
        assert_eq!(status.authorization_error.as_deref(), Some("Отменено"));
        status.apply(Report::default());
        assert_eq!(status.authorization_error, None);
    }

    #[test]
    fn timeout_does_not_detach_a_running_counter() {
        let (finish, wait) = std::sync::mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let mut active = Some(Worker {
            stopping: stopping.clone(),
            thread: thread::spawn(move || wait.recv().unwrap()),
        });

        assert!(stop_worker(&mut active, Duration::ZERO).is_err());
        assert!(active.is_some());
        assert!(stopping.load(Ordering::Relaxed));
        finish.send(()).unwrap();
        stop_worker(&mut active, Duration::from_secs(2)).unwrap();
        assert!(active.is_none());
    }

    #[test]
    fn a_local_database_failure_is_visible_even_if_capture_succeeds() {
        let directory = tempfile::tempdir().unwrap();
        let invalid_directory = directory.path().join("file");
        std::fs::write(&invalid_directory, b"occupied").unwrap();
        let mut state = State::open(&invalid_directory).unwrap();
        let now = Local::now();
        let totals = Traffic {
            russia: 77,
            abroad: 50,
            unknown: 0,
        };
        state.record(Report {
            samples: [(now.timestamp(), totals)].into(),
            interfaces: vec!["en0".into()],
            ..Report::default()
        });
        assert_eq!(state.status.phase, Phase::Running);
        assert!(state.status.needs_attention());
        assert!(state.status.storage_error.is_some());
        assert_eq!(
            state
                .history
                .summary(now.naive_local())
                .unwrap()
                .today
                .total,
            totals
        );
    }

    #[test]
    fn monitor_records_packets_and_displays_loss_after_interface_change() {
        let directory = tempfile::tempdir().unwrap();
        let mut state = State::open(directory.path()).unwrap();
        let now = Local::now();
        let totals = Traffic {
            russia: 40,
            abroad: 30,
            unknown: 2,
        };
        state.record(Report {
            samples: [(now.timestamp(), totals)].into(),
            applications: [(now.timestamp(), [("browser".into(), totals)].into())].into(),
            interfaces: vec!["Wi-Fi".into()],
            dropped: 4,
            ..Report::default()
        });
        state.record(Report {
            interfaces: vec!["Ethernet".into()],
            ..Report::default()
        });
        assert_eq!(state.status.phase, Phase::Running);
        assert_eq!(state.status.interfaces, ["Ethernet"]);
        assert_eq!(state.status.dropped, 4);
        let summary = state.history.summary(now.naive_local()).unwrap();
        assert_eq!(summary.today.total, totals);
        assert_eq!(summary.today.applications["browser"], totals);
    }
}
