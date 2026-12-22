#![windows_subsystem = "windows"]
mod autostart;
mod control;
mod desk;
mod host;
mod hotkeys;
mod install;
mod make;
mod music;
mod original;
mod rules;
mod saver;
mod screens;
mod settings;
mod tray;
mod ui;
mod wall;

use formats::Result;
use std::io::Write;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

fn main() {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    std::panic::set_hook(Box::new(|p| log(&format!("crash: {p}"))));
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    let a: Vec<String> = std::env::args().skip(1).collect();
    let first = a.first().map(|s| s.to_lowercase()).unwrap_or_default();
    let done = match first.as_str() {
        "--player" => player(),
        "--switch" => player_window().and_then(|_| ui::run(ui::Page::Switch)),
        "--search" => player_window().and_then(|_| ui::run(ui::Page::Search)),
        "--install" => install::install(),
        "--update" => install::replace("updated"),
        "--uninstall" => install::uninstall(),
        "--pack" => a.get(1).map_or(Err("which file?".into()), |f| install::pack(f.as_ref())),
        "" if install::is_setup() => install::setup(),
        "-control" | "--control" => command(&a[1..]),
        // Windows starts screensavers with /s, /p <window> and /c, sometimes as /p:<window>.
        s if s.starts_with("/c") => ui::run(ui::Page::Settings),
        s if s.starts_with("/s") => saver::run(None),
        s if s.starts_with("/p") => {
            let id = s.split(':').nth(1).map(str::to_owned).or(a.get(1).cloned()).and_then(|v| v.parse::<isize>().ok());
            id.map_or(Err("which window?".into()), |h| saver::run(Some(HWND(h as _))))
        }
        _ => player_window().and_then(|_| ui::run(ui::Page::Installed)),
    };
    if let Err(e) = done {
        log(&e);
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// Notes where the program broke before Windows ends it.
unsafe extern "system" fn crashed(e: *const EXCEPTION_POINTERS) -> i32 {
    let (r, c) = unsafe { (&*(*e).ExceptionRecord, &*(*e).ContextRecord) };
    let base = unsafe { GetModuleHandleW(None) }.map_or(0, |m| m.0 as u64);
    let thread = std::thread::current().name().unwrap_or("?").to_owned();
    log(&format!("crash: {:#x} in {thread} at slab+{:#x}", r.ExceptionCode.0, c.Rip.wrapping_sub(base)));
    0
}

fn player() -> Result<()> {
    let one = unsafe { CreateMutexW(None, true, &HSTRING::from(format!(r"Local\{}", control::PLAYER_CLASS))) };
    if one.is_err() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(());
    }
    host::run()
}

/// The player's window. Starts the player if necessary.
pub fn player_window() -> Result<HWND> {
    let mut started = None;
    loop {
        if let Some(h) = control::player() {
            return Ok(h);
        }
        let t = *started.get_or_insert_with(|| {
            spawn(&["--player"]);
            Instant::now()
        });
        if t.elapsed() > Duration::from_secs(10) {
            return Err("the player does not start".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn command(a: &[String]) -> Result<()> {
    let first = a.first().map(|s| s.to_lowercase()).unwrap_or_default();
    if first == "getwallpaper" || first == "status" {
        let mut l = control::Link::open(|| {})?;
        let t = Instant::now();
        while !l.listen().0 {
            engine::window::pump();
            if t.elapsed() > Duration::from_secs(5) {
                return Err("the player does not answer".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if first == "status" {
            println!("{}", serde_json::to_string_pretty(&l.state).unwrap_or_default());
        } else {
            l.state.shown.iter().for_each(|s| println!("{}", s.folder));
        }
        return Ok(());
    }
    let ask = control::command(a).ok_or("unknown command")?;
    if ask == control::Ask::Quit && control::player().is_none() {
        return Ok(());
    }
    if control::send(player_window()?, None, &ask) { Ok(()) } else { Err("the player does not answer".into()) }
}

/// Starts another copy of this program.
pub fn spawn(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        // Lets it come to the front.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if let Err(e) = std::process::Command::new(exe).args(args).spawn() {
            log(&format!("could not start another copy: {e}"));
        }
    }
}

pub fn open_interface() {
    match unsafe { FindWindowW(&HSTRING::from(control::UI_CLASS), None) } {
        Ok(h) => unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        },
        Err(_) => spawn(&[]),
    }
}

/// Brings up one of the small windows for changing the wallpaper, or takes it away again.
pub fn toggle(class: &str, start: &str) {
    match unsafe { FindWindowW(&HSTRING::from(class), None) } {
        Ok(h) => _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) },
        Err(_) => spawn(&[start]),
    }
}

/// Keeps a short diary of problems, for when something does not work.
pub fn log(text: &str) {
    let p = settings::cache().join("log.txt");
    let _ = std::fs::create_dir_all(settings::cache());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 512 << 10) {
        let _ = std::fs::rename(&p, p.with_extension("old.txt"));
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {text}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}
