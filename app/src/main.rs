#![windows_subsystem = "windows"]
mod audio;
mod bench;
mod dict;
mod engine;
mod steady;
mod ui;

use engine::{Engine, Out, Tuning};
use ui::{Shared, SH};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--bench") {
        return bench::run();
    }
    unsafe {
        // A second click just shows the bar that is already running.
        let _one = CreateMutexW(None, false, w!("FastLiveCaptions.single"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(w!("FastLiveCaptions"), None) {
                let _ = PostMessageW(Some(h), ui::WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return;
        }
        // Games always come first.
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    let sh = SH.get_or_init(|| Shared::new(dir.join("config.ini")));
    // Optional transcript for tests.
    let log = args.iter().position(|a| a == "--log").and_then(|i| args.get(i + 1).cloned());

    let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
    std::thread::spawn(move || {
        let Some(mut e) = Engine::new(&dir.join("models").join("parakeet-v3"), Tuning::default()) else {
            sh.set_status(Some("Could not open the speech model (models folder)."));
            return;
        };
        sh.set_status(None);
        std::thread::spawn(move || audio::run(sh, tx));
        let t0 = std::time::Instant::now();
        let mut st = steady::Steady::new(Default::default());
        while let Ok(mut a) = rx.recv() {
            while let Ok(b) = rx.try_recv() { a.extend(b) }
            let behind = a.len() > engine::SR * 3;
            let eco = sh.cfg.lock().unwrap().eco;
            e.t = if eco { Tuning { step_base: 1e9, max_phrase: 6.0, ..Tuning::default() } } else { Tuning::default() };
            let mut cb = |o: Out| {
                let s = match &o { Out::Partial(h) => st.partial(h), Out::Final(h) => st.settle(h) };
                if let Some(p) = &log {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                        let _ = writeln!(f, "{:.2}\t{}\t[{}]", t0.elapsed().as_secs_f32(), s.add.iter().map(|w| format!("{}|{:.2}", w.0, w.1)).collect::<Vec<_>>().join(" "), s.open);
                    }
                }
                sh.push(s)
            };
            e.feed(&a, behind, &mut cb);
            sh.backlog.fetch_sub(a.len() as isize, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let _ = ui::main_loop();
}
