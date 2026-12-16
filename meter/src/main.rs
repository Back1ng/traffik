mod capture;
mod counter;
mod country;
mod interfaces;
mod owners;
mod packet;

use std::io::{self, BufWriter, Read, Write};
use std::sync::mpsc;
use std::thread;

fn monitor(mut control: impl Read + Send + 'static, output: impl Write) -> io::Result<()> {
    // Closing the control stream also stops the counter after an abrupt GUI exit.
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut signal = [0];
        let _ = control.read(&mut signal);
        let _ = sender.send(());
    });
    capture::run(BufWriter::new(output), receiver)
}

fn main() -> io::Result<()> {
    #[cfg(windows)]
    interfaces::initialize_npcap()?;

    #[cfg(unix)]
    if let Some(socket_path) = std::env::args_os().nth(1) {
        let stream = std::os::unix::net::UnixStream::connect(socket_path)?;
        return monitor(stream.try_clone()?, stream);
    }

    monitor(io::stdin(), io::stdout())
}
