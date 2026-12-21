//! Only one Cumulus at a time (per data folder): two copies would overwrite
//! each other's saved queue and listening log. The first one holds a lock on
//! cumulus.lock; opening Cumulus again asks it, over a loopback connection,
//! to bring its window up, and then exits. The OS drops the lock when the
//! process ends, however it ends, so a crash can't lock you out.

use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

static LOCK: Mutex<Option<File>> = Mutex::new(None);

/// Where the running copy listens. The key keeps other programs on this PC
/// from popping the window up.
#[derive(Serialize, Deserialize)]
struct Address {
    port: u16,
    key: String,
}

fn address_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("instance.json")
}

/// True if this is the only Cumulus. Also true when locking doesn't work at
/// all (some network folders): better two copies than none.
pub fn claim() -> bool {
    let path = crate::paths::data_dir().join("cumulus.lock");
    let Ok(file) = File::options().create(true).truncate(false).write(true).open(path) else { return true };
    match file.try_lock() {
        Ok(()) => {
            *LOCK.lock().unwrap() = Some(file);
            true
        }
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(_)) => true,
    }
}

/// Lets go of the lock: the updater starts the new version just before this
/// one quits.
pub fn release() {
    *LOCK.lock().unwrap() = None;
}

/// Runs `show` whenever Cumulus is opened again.
pub fn listen(show: impl Fn() + Send + 'static) {
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return };
    let mut key = [0u8; 16];
    if getrandom::fill(&mut key).is_err() {
        return;
    }
    let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return };
    let Ok(text) = serde_json::to_string(&Address { port, key: key.clone() }) else { return };
    if std::fs::write(address_file(), text).is_err() {
        return;
    }
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            let _ = BufReader::new((&stream).take(100)).read_line(&mut line);
            if line.trim_end() == key {
                show();
                let _ = (&stream).write_all(b"ok\n");
            }
        }
    });
}

/// Asks the running copy to show its window. It may still be starting, so
/// this tries for a few seconds.
pub fn show_running() -> bool {
    allow_focus();
    for _ in 0..40 {
        if ask().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn ask() -> Option<()> {
    let a: Address = serde_json::from_str(&std::fs::read_to_string(address_file()).ok()?).ok()?;
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, a.port));
    let mut stream = TcpStream::connect_timeout(&at, Duration::from_millis(500)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    writeln!(stream, "{}", a.key).ok()?;
    let mut answer = String::new();
    BufReader::new(stream.take(10)).read_line(&mut answer).ok()?;
    (answer.trim_end() == "ok").then_some(())
}

/// Windows only lets the program you just started take the focus; pass that
/// on to the copy that's already running.
fn allow_focus() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(process: u32) -> i32;
        }
        const ANY_PROCESS: u32 = u32::MAX;
        // SAFETY: a plain call without pointers.
        unsafe {
            AllowSetForegroundWindow(ANY_PROCESS);
        }
    }
}
