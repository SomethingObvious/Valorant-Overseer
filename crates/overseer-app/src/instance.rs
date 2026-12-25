use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use overseer_native::{Claim, Signal};

pub(crate) const NAME: &str = "Valorant-Overseer-Window";

pub(crate) enum Start {
    First(Signal),
    Second,
    /// Overseer is open as administrator, where this copy can't reach it.
    OutOfReach,
    Unguarded,
}

/// Takes `name`, or brings forward the window that has it.
pub(crate) fn claim(name: &str) -> Start {
    match overseer_native::claim(name) {
        Ok(Claim::Ours(signal)) => Start::First(signal),
        Ok(Claim::Taken) => Start::Second,
        Ok(Claim::OutOfReach) => Start::OutOfReach,
        Err(why) => {
            println!("single window unavailable: {why}");
            Start::Unguarded
        }
    }
}

/// What a window up to version 2.8.0 holds instead of the name.
pub(crate) const PORT: u16 = 47_873;

/// Whether a window that old is open. It comes forward if it is.
pub(crate) fn older(port: u16) -> bool {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    // Tried first, as connecting to a port nobody has takes two seconds.
    if TcpListener::bind(at).is_ok() {
        return false;
    }
    // It answers once its window is made, seconds after it starts. Nothing is
    // on screen meanwhile, so anything else gets one second, and so does what
    // Windows won't name, which is a service or belongs to somebody else.
    let overseer = |name: &String| name.contains("overseer");
    let theirs = overseer_native::listeners(port)
        .is_none_or(|names| !names.is_empty() && !names.iter().any(overseer));
    let most = Duration::from_secs(if theirs { 1 } else { 10 });
    TcpStream::connect_timeout(&at, Duration::from_millis(500))
        .and_then(|mut stream| {
            stream.set_read_timeout(Some(most))?;
            stream.write_all(b"show")?;
            let mut reply = [0_u8; 8];
            stream.read_exact(&mut reply)?;
            Ok(&reply == b"overseer")
        })
        .unwrap_or(false)
}

/// Waits up to `most` for `there` to be true, and says whether it was.
/// Only for before there is a window, as it holds the thread.
pub(crate) fn wait_for(there: impl Fn() -> bool, most: Duration) -> bool {
    let since = Instant::now();
    while !there() {
        if since.elapsed() >= most {
            return false;
        }
        std::thread::park_timeout(Duration::from_millis(200));
    }
    true
}

/// Listens for a second launch until it is dropped, which gives the name up,
/// so a launch while this window closes opens its own.
#[derive(Debug)]
pub(crate) struct Door {
    signal: Arc<Signal>,
    closed: Arc<AtomicBool>,
    listening: Option<std::thread::JoinHandle<()>>,
}

impl Door {
    pub(crate) fn open(
        signal: Signal,
        knocked: Arc<AtomicBool>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (signal, closed) = (Arc::new(signal), Arc::<AtomicBool>::default());
        let (heard, over) = (Arc::clone(&signal), Arc::clone(&closed));
        let listening = std::thread::Builder::new()
            .name("overseer-instance".to_owned())
            .spawn(move || {
                loop {
                    heard.wait();
                    if over.load(Ordering::Relaxed) {
                        return;
                    }
                    knocked.store(true, Ordering::Relaxed);
                    wake();
                }
            })
            .ok();
        Self {
            signal,
            closed,
            listening,
        }
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        self.signal.set();
        if let Some(listening) = self.listening.take() {
            drop(listening.join());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{Door, Start, claim, wait_for};

    #[test]
    fn a_wait_ends_with_what_it_is_for_or_with_its_time() {
        let asked = std::cell::Cell::new(0);
        let third_time = || {
            asked.set(asked.get() + 1);
            asked.get() == 3
        };
        assert!(wait_for(third_time, Duration::from_secs(5)));
        assert!(!wait_for(|| false, Duration::from_millis(1)));
    }

    #[test]
    fn a_window_from_before_the_name_is_found_by_its_port() {
        use std::io::{Read as _, Write as _};
        let any = (std::net::Ipv4Addr::LOCALHOST, 0);
        let listener = std::net::TcpListener::bind(any).unwrap();
        let port = listener.local_addr().unwrap().port();
        let window = std::thread::spawn(move || {
            for answer in [b"overseer", b"whatever"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut knock = [0_u8; 4];
                stream.read_exact(&mut knock).unwrap();
                assert_eq!(&knock, b"show");
                stream.write_all(answer).unwrap();
            }
        });
        assert!(super::older(port));
        assert!(!super::older(port), "another program");
        window.join().unwrap();
        assert!(!super::older(port), "nobody has it");
    }

    #[test]
    fn another_program_that_never_answers_is_not_waited_out() {
        use std::io::{BufRead as _, BufReader};
        let held = "$held = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0); $held.Start(); $held.LocalEndpoint.Port; $null = [Console]::ReadLine()";
        let mut other = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", held])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        let mut said = BufReader::new(other.stdout.take().unwrap());
        said.read_line(&mut port).unwrap();
        let since = std::time::Instant::now();
        let found = super::older(port.trim().parse().unwrap());
        let took = since.elapsed();
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(!found);
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn a_window_that_is_still_starting_is_waited_for() {
        use std::io::Write as _;
        let any = (std::net::Ipv4Addr::LOCALHOST, 0);
        let listener = std::net::TcpListener::bind(any).unwrap();
        let port = listener.local_addr().unwrap().port();
        let window = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            std::thread::park_timeout(Duration::from_secs(2));
            stream.write_all(b"overseer").unwrap();
        });
        assert!(super::older(port));
        window.join().unwrap();
    }

    #[test]
    fn a_second_launch_brings_the_first_forward() {
        let name = format!("overseer-instance-test-{}", std::process::id());
        let Start::First(signal) = claim(&name) else {
            panic!("the name was free");
        };
        // One before the window listens is kept for it.
        assert!(matches!(claim(&name), Start::Second));
        let knocked = Arc::new(AtomicBool::new(false));
        let (woke, woken) = std::sync::mpsc::channel();
        let door = Door::open(signal, Arc::clone(&knocked), move || {
            let _sent = woke.send(());
        });
        assert!(woken.recv_timeout(Duration::from_secs(2)).is_ok());
        assert!(knocked.swap(false, Ordering::Relaxed));
        assert!(matches!(claim(&name), Start::Second));
        assert!(woken.recv_timeout(Duration::from_secs(2)).is_ok());

        drop(door);
        assert!(
            matches!(claim(&name), Start::First(_)),
            "a closing window gives it up"
        );
    }
}
