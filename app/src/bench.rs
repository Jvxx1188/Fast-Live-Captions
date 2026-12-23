//! `livecaptions --bench models list.txt out.txt [key=value ...]`: runs files through the live path, for measurements.
//! `margin` may be a list such as `0.5,1,0.5a`, where `a` asks for two guesses to agree; each gives its own out.txt.N.
//! Audio "arrives" in real time while a decode takes `cost + cost_len * seconds of audio`, so the delays are those of live use.
use crate::engine::*;
use crate::steady::*;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::*;

pub fn cpu_secs() -> f64 {
    let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
    f(k) + f(u)
}

fn at(v: &mut [f32], q: f32) -> f32 { v.sort_by(f32::total_cmp); v.get((v.len() as f32 * q) as usize).copied().unwrap_or(0.0) }

pub fn run() {
    let a: Vec<String> = std::env::args().collect();
    let class = if a.iter().any(|x| x == "normal=1") { NORMAL_PRIORITY_CLASS } else { IDLE_PRIORITY_CLASS };
    unsafe { let _ = SetPriorityClass(GetCurrentProcess(), class); }
    let (mut t, mut ps) = (Tuning::default(), vec![Policy::default()]);
    let (mut cost, mut cost_len, mut hold) = (0.0, 0.0, true);
    for x in &a[5..] {
        let (k, v) = x.split_once('=').unwrap();
        if k == "margin" {
            ps = v.split(',').map(|m| Policy { margin: m.trim_end_matches('a').parse().unwrap(), agree: m.ends_with('a') }).collect();
            continue;
        }
        let v: f32 = v.parse().unwrap();
        match k {
            "speed" => { let s = speed(v as usize); (t, ps) = (s.0, vec![s.1]) }
            "threads" => t.threads = v as i32, "base" => t.step_base = v, "factor" => t.step_factor = v, "max" => t.max_phrase = v,
            "first" => t.first = v, "pause" => t.pause = v, "normal" => {}
            "hold" => hold = v != 0.0,
            "cost" => cost = v, "cost_len" => cost_len = v, _ => panic!("{k}"),
        }
    }
    let mut e = Engine::new(std::path::Path::new(&a[2]), t).expect("model");
    let (c0, mut secs) = (cpu_secs(), 0.0);
    // Seconds from the end of a word to seeing it at all, and to seeing it settled; words on screen that changed.
    struct Run { text: String, fix: Vec<f32>, changed: usize, log: String }
    let mut show = vec![];
    let mut runs: Vec<Run> = ps.iter().map(|_| Run { text: String::new(), fix: vec![], changed: 0, log: String::new() }).collect();
    for path in std::fs::read_to_string(&a[3]).unwrap().lines() {
        let b = std::fs::read(path).unwrap(); // raw 16 kHz mono i16
        let mut s: Vec<f32> = b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
        secs += s.len() as f64 / SR as f64;
        s.resize(s.len() + 24000, 0.0);
        let mut st: Vec<(Steady, String)> = ps.iter().map(|p| ({ let mut s = Steady::new(*p); s.hold = hold; s }, String::new())).collect();
        let (mut fed, mut clock, mut seen) = (0usize, 0f32, 0usize);
        while fed < s.len() {
            let n = (((clock * SR as f32) as usize).max(fed + 1600) / 1600 * 1600).min(s.len());
            let behind = n - fed > SR * 3;
            clock = clock.max(n as f32 / SR as f32);
            let mut cb = |o: Out| {
                let (h, last) = match &o { Out::Partial(h) => (h, false), Out::Final(h) => (h, true) };
                clock += cost + cost_len * h.len;
                let late = clock - n as f32 / SR as f32;
                for w in h.words.iter().skip(seen) { show.push(h.len - w.end + late) }
                seen = seen.max(h.words.len());
                if last { seen = seen.saturating_sub(h.cut) }
                for ((st, open), run) in st.iter_mut().zip(&mut runs) {
                    let had = st.delay;
                    let x = if last { st.settle(h) } else { st.partial(h) };
                    let k = st.delay.1 - had.1;
                    if k > 0 { run.fix.push((st.delay.0 - had.0) / k as f32 + late) }
                    let now: Vec<&str> = x.add.iter().map(|w| w.0.as_str()).chain(x.open.split_whitespace()).collect();
                    run.changed += open.split_whitespace().enumerate().filter(|(i, w)| now.get(*i).is_none_or(|x| norm(x) != norm(w))).count();
                    run.log.push_str(&format!("{:.0}\t{}\t{}\n", clock * 1000.0, x.add.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" "), x.open));
                    *open = x.open;
                    for (w, sure) in x.add { run.text.push_str(&format!("{w}|{sure:.4} ")) }
                }
            };
            e.feed(&s[fed..n], behind, &mut cb);
            fed = n;
        }
        let mut cb = |o: Out| if let Out::Final(h) = &o {
            for ((st, _), run) in st.iter_mut().zip(&mut runs) { for (w, sure) in st.settle(h).add { run.text.push_str(&format!("{w}|{sure:.4} ")) } }
        };
        e.flush(&mut cb);
        for run in &mut runs { run.text.push('\n') }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let k = e.took.len() as f32;
    let (mx, my) = (e.took.iter().map(|x| x.0).sum::<f32>() / k, e.took.iter().map(|x| x.1).sum::<f32>() / k);
    let slope = e.took.iter().map(|x| (x.0 - mx) * (x.1 - my)).sum::<f32>() / e.took.iter().map(|x| (x.0 - mx).powi(2)).sum::<f32>();
    let fit = (my - slope * mx, slope);
    let head = format!("show {:.2} p90 {:.2} | cpu {:.3} | decodes/s {:.2} | decode {:.3} + {:.3} * seconds", mean(&show), at(&mut show, 0.9),
        (cpu_secs() - c0) / secs, e.took.len() as f64 / secs, fit.0, fit.1);
    for (i, (mut r, p)) in runs.into_iter().zip(&ps).enumerate() {
        let words = r.text.split_whitespace().count();
        let line = format!("#{}{} | {head} | settle {:.2} p90 {:.2} | changed {:.1}%\n", p.margin, if p.agree { "a" } else { "" },
            mean(&r.fix), at(&mut r.fix, 0.9), 100.0 * r.changed as f32 / words as f32);
        let _ = std::fs::write(format!("{}.{i}.seq", a[4]), r.log);
        let _ = std::fs::write(format!("{}.{i}", a[4]), r.text + &line);
    }
}
