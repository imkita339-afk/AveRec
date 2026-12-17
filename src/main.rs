#![windows_subsystem = "windows"]
mod audio;
mod export;
mod models;
mod speech;
mod ui;
use models::{download, installed};
mod update;
use std::{
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Arc,
    },
    thread,
    time::Duration,
};
type Res<T> = Result<T, Box<dyn std::error::Error>>;
const SPK: usize = 3;
const MODELS: [(&str, &str, &str, u64); 4] = [
    (
        "vosk-model-small-ru-0.22",
        "Русский · Лёгкая",
        "d1759dc83eb8fd87850129afbd9f4b7b",
        46236750,
    ),
    (
        "vosk-model-ru-0.42",
        "Русский · Полная",
        "ae356c0fc8879deed1982d879f40880a",
        1937602113,
    ),
    (
        "vosk-model-small-en-us-0.15",
        "English · Лёгкая",
        "09ab50ccd62b674cbaa231b825f9c1cb",
        41205931,
    ),
    (
        "vosk-model-spk-0.4",
        "Голоса",
        "63b868d866a756c30f048b007541fd25",
        13869103,
    ),
];
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("AveRec")
}
fn models() -> PathBuf {
    root().join("models")
}
fn records() -> PathBuf {
    root().join("Записи")
}
fn stamp() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}-{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
}
fn clock(s: usize) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
struct Line {
    who: Option<usize>,
    text: String,
    sec: usize,
}
impl Line {
    fn name(&self) -> String {
        self.who
            .map(|n| format!("Участник {n}"))
            .unwrap_or("Голос".into())
    }
    fn format(&self) -> String {
        format!("[{}] {}  {}", clock(self.sec), self.name(), self.text)
    }
}
enum Event {
    Checked(Result<Option<update::Plan>, String>),
    Updated(Result<(), String>),
    Started(PathBuf),
    Exported(Result<Vec<PathBuf>, String>),
    Level(usize, f32),
    Draft(String),
    Line(Line),
    Notice(String),
    Finishing,
    Processing(Option<usize>),
    Done(Result<(), String>),
    Progress(String),
}
fn system(cmd: &str) -> Command {
    let mut c = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join(cmd),
    );
    c.creation_flags(0x08000000);
    c
}
fn main() {
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            0x00000800 | 0x00000200,
        );
    }
    std::env::set_var("OPENBLAS_NUM_THREADS", "1");
    let _ = fs::create_dir_all(records());
    let _ = fs::create_dir_all(models());
    let check = std::env::args().nth(1);
    if matches!(
        check.as_deref(),
        Some("--check" | "--check-full" | "--check-after" | "--check-full-after")
    ) && std::path::Path::new(".tools/voice.wav").exists()
    {
        let (tx, rx) = mpsc::channel();
        let mut f = fs::File::create(".tools/report.txt").unwrap();
        writeln!(f, "Devices: {}", audio::devices().len() - 1).unwrap();
        let res = audio::run(
            u32::MAX,
            Some(
                if check
                    .as_ref()
                    .is_some_and(|s| s.starts_with("--check-full"))
                {
                    1
                } else {
                    0
                },
            ),
            true,
            check.as_ref().is_some_and(|s| s.ends_with("-after")),
            0.55,
            tx,
            Arc::new(false.into()),
            Some(".tools/voice.wav".into()),
        );
        writeln!(f, "{res:?}").unwrap();
        for event in rx {
            match event {
                Event::Finishing => writeln!(f, "Capture ended").unwrap(),
                Event::Processing(n) => writeln!(f, "Processing {n:?}").unwrap(),
                Event::Line(l) => writeln!(f, "{}", l.format()).unwrap(),
                Event::Draft(t) if !t.is_empty() => writeln!(f, "{t}").unwrap(),
                _ => {}
            }
        }
        return;
    }
    if let Err(e) = ui::launch() {
        let _ = fs::write(root().join("error.log"), e.to_string());
    }
}
