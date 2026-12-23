//! `livecaptions --bench list.txt out.txt threads base factor max`: runs files through the live path, for measurements.
use crate::engine::*;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::*;

pub fn cpu_secs() -> f64 {
    let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
    f(k) + f(u)
}

pub fn run() {
    unsafe { let _ = SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS); }
    let a: Vec<String> = std::env::args().collect();
    let models = std::path::PathBuf::from(&a[4]);
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let t = Tuning { threads: f(5) as i32, step_base: f(6), step_factor: f(7), max_phrase: f(8) };
    let mut e = Engine::new(&models, t).expect("model");
    // Every policy sees the same guesses; "final" shows only the settled result, for comparison.
    use crate::steady::*;
    let ps = [(Policy::default().margin, Policy::default().agree)];
    let mut st: Vec<(Steady, String)> = ps.iter().map(|&(margin, agree)| (Steady::new(Policy { margin, agree }), String::new())).collect();
    let (c0, mut secs) = (cpu_secs(), 0.0);
    for p in std::fs::read_to_string(&a[2]).unwrap().lines() {
        let b = std::fs::read(p).unwrap(); // raw 16 kHz mono i16
        let mut s: Vec<f32> = b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
        secs += s.len() as f64 / 16000.0;
        s.resize(s.len() + 24000, 0.0);
        let mut cb = |o: Out| for (x, text) in st.iter_mut() {
            let t = match &o { Out::Partial(h) => x.partial(h), Out::Final(h) => x.settle(h) }.add;
            for (w, sure) in t { text.push_str(&format!("{w}|{sure:.4} ")) }
        };
        for c in s.chunks(1600) { e.feed(c, false, &mut cb); }
        e.flush(&mut cb);
        for x in st.iter_mut() { x.1.push('\n') }
    }
    for (i, (x, text)) in st.iter().enumerate() {
        let _ = std::fs::write(format!("{}.{i}", a[3]), format!("{text}#{:?} delay {:.2} words {} cpu {:.3}\n", ps[i], x.delay.0 / x.delay.1.max(1) as f32, x.delay.1, (cpu_secs() - c0) / secs));
    }
}
