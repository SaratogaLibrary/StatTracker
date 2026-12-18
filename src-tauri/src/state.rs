use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use rusqlite::Connection;

use crate::config::Config;
use crate::db::{self, Desk, QuestionType, Stats};

pub struct InnerState {
    pub config: Option<Config>,
    pub db: Option<Connection>,
    pub online: bool,
    pub last_error: Option<String>,
    pub question_types: Vec<QuestionType>,
    pub desks: Vec<Desk>,
    pub pending_storage: Option<PathBuf>,
}

impl InnerState {
    pub fn stats(&self) -> Stats {
        self.db
            .as_ref()
            .and_then(|conn| db::stats(conn).ok())
            .unwrap_or_else(db::empty_stats)
    }
}

pub struct AppState {
    pub inner: Mutex<InnerState>,
    pub syncing: AtomicBool,
    /// Hostname read once at process start. Clicks copy it; they do not call the OS again.
    pub computer_name: String,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InnerState {
                config: None,
                db: None,
                online: false,
                last_error: None,
                question_types: Vec::new(),
                desks: Vec::new(),
                pending_storage: None,
            }),
            syncing: AtomicBool::new(false),
            computer_name: computer_name(),
        }
    }
}

fn computer_name() -> String {
    let name = read_computer_name();
    let name = name.trim();
    if name.is_empty() {
        "unknown".to_string()
    } else {
        name.to_string()
    }
}

#[cfg(windows)]
fn read_computer_name() -> String {
    use std::os::windows::ffi::OsStringExt;

    extern "system" {
        fn GetComputerNameW(lp_buffer: *mut u16, n_size: *mut u32) -> i32;
    }
    let mut buffer = [0u16; 256];
    let mut len = buffer.len() as u32;
    let ok = unsafe { GetComputerNameW(buffer.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return String::new();
    }
    std::ffi::OsString::from_wide(&buffer[..len as usize])
        .to_string_lossy()
        .into_owned()
}

#[cfg(not(windows))]
fn read_computer_name() -> String {
    extern "C" {
        fn gethostname(buf: *mut i8, len: usize) -> i32;
    }
    let mut buffer = [0u8; 256];
    let ok = unsafe { gethostname(buffer.as_mut_ptr() as *mut i8, buffer.len()) };
    if ok != 0 {
        return String::new();
    }
    let end = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}
