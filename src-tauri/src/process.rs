//! Launch only the small native counter with extra rights, on explicit request.
//! The webview, storage and all settings always stay in the desktop process.

use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
use traffik_meter::Report;

pub enum LaunchError {
    #[cfg(any(windows, test))]
    DriverMissing,
    #[cfg(any(unix, test))]
    Authorization(String),
    Other(String),
}

impl From<std::io::Error> for LaunchError {
    fn from(error: std::io::Error) -> Self {
        Self::Other(format!("Не удалось запустить счётчик. {error}"))
    }
}

fn executable() -> Result<PathBuf, LaunchError> {
    let path = std::env::current_exe()?
        .with_file_name(format!("traffik-meter{}", std::env::consts::EXE_SUFFIX));
    if !path.is_file() {
        return Err(LaunchError::Other(
            "Рядом с приложением нет файла traffik-meter. Установите приложение целиком.".into(),
        ));
    }
    Ok(path)
}

pub struct Session {
    child: Child,
    output: Box<dyn Read + Send>,
    control: Box<dyn Write + Send>,
}

impl Session {
    pub fn open(elevated: bool, stopping: &AtomicBool) -> Result<Self, LaunchError> {
        let path = executable()?;
        #[cfg(unix)]
        if elevated {
            return Self::authorized(&path, stopping);
        }
        #[cfg(windows)]
        let _ = (elevated, stopping);

        let mut command = Command::new(path);
        #[cfg(windows)]
        configure_npcap(&mut command)?;

        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Self {
            control: Box::new(child.stdin.take().expect("stdin pipe")),
            output: Box::new(child.stdout.take().expect("stdout pipe")),
            child,
        })
    }

    #[cfg(unix)]
    fn authorized(path: &Path, stopping: &AtomicBool) -> Result<Self, LaunchError> {
        use std::io::ErrorKind;
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        // Use a short, private Unix socket. The privileged counter never opens
        // a user-supplied file for writing and never starts a network server.
        let directory = tempfile::Builder::new()
            .prefix("traffik-")
            .tempdir_in("/tmp")?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))?;
        let socket = directory.path().join("totals");
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;

        #[cfg(target_os = "linux")]
        if !Path::new("/usr/bin/pkexec").is_file() {
            return Err(LaunchError::Authorization(
                "Для запроса прав в Linux установите pkexec и агент авторизации polkit.".into(),
            ));
        }
        let mut child = authorize(path, &socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|error| {
                LaunchError::Authorization(format!(
                    "Не удалось открыть системный запрос разрешения. {error}"
                ))
            })?;

        let started = Instant::now();
        loop {
            match listener.accept() {
                Ok((stream, _)) => return Self::from_socket(child, stream).map_err(Into::into),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
            if child.try_wait()?.is_some() {
                return Err(LaunchError::Authorization(
                    "Доступ не получен. Можно повторить запрос.".into(),
                ));
            }
            if stopping.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LaunchError::Authorization(
                    "Время ожидания разрешения истекло.".into(),
                ));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(unix)]
    fn from_socket(child: Child, stream: UnixStream) -> std::io::Result<Self> {
        // macOS inherits the listener's non-blocking mode on accept. Only
        // accept needs polling. The worker must wait between meter reports.
        stream.set_nonblocking(false)?;
        Ok(Self {
            control: Box::new(stream.try_clone()?),
            output: Box::new(stream),
            child,
        })
    }

    pub fn receive(
        &mut self,
        stopping: &AtomicBool,
        mut on_report: impl FnMut(Report),
    ) -> Result<(), String> {
        let mut requested_stop = false;
        let mut denied = false;
        let reader = BufReader::new(&mut self.output);
        for line in reader.lines() {
            let line = line.map_err(|error| format!("Нет связи со счётчиком. {error}"))?;
            let report: Report = serde_json::from_str(&line)
                .map_err(|_| "Счётчик передал некорректные данные.".to_string())?;
            denied = report.access_denied && report.interfaces.is_empty();
            on_report(report);
            if !requested_stop && stopping.load(Ordering::Relaxed) {
                requested_stop = true;
                // Ask for one last batch before closing the pipe.
                let _ = self.control.write_all(&[1]);
            }
        }
        if denied || requested_stop {
            Ok(())
        } else {
            Err("Счётчик неожиданно остановился. Запустите его снова.".into())
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Reap the launcher even when the child sent an invalid report.
        let _ = self.control.write_all(&[1]);
        for _ in 0..20 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(target_os = "macos")]
fn authorize(path: &Path, socket: &Path) -> Command {
    // Both paths are separate AppleScript arguments, not interpolated code.
    let mut command = Command::new("/usr/bin/osascript");
    command
        .arg("-e")
        .arg(include_str!("authorize.applescript"))
        .arg(path)
        .arg(socket);
    command
}

#[cfg(target_os = "linux")]
fn authorize(path: &Path, socket: &Path) -> Command {
    let mut command = Command::new("/usr/bin/pkexec");
    command.arg(path).arg(socket);
    command
}

#[cfg(windows)]
fn configure_npcap(command: &mut Command) -> Result<(), LaunchError> {
    use std::os::windows::process::CommandExt;
    let windows = std::env::var_os("SystemRoot").ok_or(LaunchError::DriverMissing)?;
    let system = PathBuf::from(windows).join("System32");
    let directory = system.join("Npcap");
    if !directory.join("wpcap.dll").is_file() {
        return Err(LaunchError::DriverMissing);
    }

    // Only the child links to wpcap. Without the driver the app can still
    // open saved statistics and offer a link to the official installer.
    let path =
        std::env::join_paths([&directory, &system]).map_err(|_| LaunchError::DriverMissing)?;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command
        .current_dir(directory)
        .env("PATH", path)
        .creation_flags(CREATE_NO_WINDOW);
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn authorized_session_waits_for_a_delayed_final_report() {
        // Reproduce the mode inherited from the non-blocking listener on macOS.
        // The peer represents the meter, so the test needs no admin privileges.
        let (stream, mut meter) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        meter
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let launcher = Command::new("/usr/bin/true").spawn().unwrap();
        let mut session = Session::from_socket(launcher, stream).unwrap();

        let mut report = Report::default();
        report.samples.entry(100).or_default().russia = 42;
        writeln!(meter, "{}", serde_json::to_string(&report).unwrap()).unwrap();
        let sender = thread::spawn(move || {
            let mut stop = [0];
            meter.read_exact(&mut stop).unwrap();
            assert_eq!(stop, [1]);

            report.samples.entry(100).or_default().russia = 17;
            let final_line = serde_json::to_string(&report).unwrap();
            let (first_part, remainder) = final_line.split_at(5);
            meter.write_all(first_part.as_bytes()).unwrap();
            thread::sleep(Duration::from_millis(50));
            writeln!(meter, "{remainder}").unwrap();
        });

        let mut increments = Vec::new();
        let stopping = AtomicBool::new(true);
        session
            .receive(&stopping, |report| {
                increments.push(report.samples[&100].russia);
            })
            .unwrap();
        sender.join().unwrap();
        assert_eq!(increments, [42, 17]);
    }
}
