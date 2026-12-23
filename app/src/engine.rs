//! Voice detection + speech recognition. Works on audio time, so a file gives the same result as live sound.
use sherpa_onnx::*;
use std::path::Path;
use crate::steady::Policy;

pub const SR: usize = 16000;

#[derive(Clone)]
pub struct Tuning {
    pub threads: i32,
    /// Seconds between live updates: base + factor * phrase length, so long phrases do not cost more and more.
    pub step_base: f32,
    pub step_factor: f32,
    /// A phrase longer than this is cut at its best word gap.
    pub max_phrase: f32,
    /// Seconds of audio before the first live update.
    pub first: f32,
    /// Seconds without voice that end a phrase.
    pub pause: f32,
}
impl Default for Tuning {
    fn default() -> Self {
        Tuning { threads: 2, step_base: 0.9, step_factor: 0.08, max_phrase: 9.0, first: 0.7, pause: 0.8 }
    }
}

/// What each speed in the menu does: economy, balanced, fast, real time. Rereading a phrase more often shows words sooner
/// and costs CPU; settling a word once two guesses in a row agree is both faster and safer than waiting a fixed time.
pub fn speed(i: usize) -> (Tuning, Policy) {
    let (t, quick) = (Tuning::default(), Policy { margin: 0.3, agree: true });
    match i {
        0 => (Tuning { step_base: 1e9, max_phrase: 6.0, ..t }, Policy::default()),
        2 => (Tuning { step_base: 0.45, step_factor: 0.03, first: 0.5, ..t }, quick),
        3 => (Tuning { step_base: 0.2, step_factor: 0.0, max_phrase: 7.0, first: 0.35, pause: 0.6, ..t }, quick),
        _ => (t, Policy::default()),
    }
}

#[derive(Clone)]
pub struct Word {
    pub text: String,
    /// Seconds from the start of the phrase to the end of the word.
    pub end: f32,
    /// How sure the recognizer is, 0 to 1: that of its least sure piece.
    pub sure: f32,
}
/// One guess at the current phrase.
#[derive(Clone, Default)]
pub struct Hyp {
    pub words: Vec<Word>,
    /// Words before this one are settled when the guess is final.
    pub cut: usize,
    /// Seconds of audio heard.
    pub len: f32,
}

pub enum Out {
    Partial(Hyp),
    Final(Hyp),
}

fn hyp(r: &OfflineRecognizerResult, samples: usize) -> Hyp {
    let ts = r.timestamps.as_deref().unwrap_or(&[]);
    let du = r.durations.as_deref().unwrap_or(&[]);
    let mut words: Vec<Word> = vec![];
    for (i, t) in r.tokens.iter().enumerate() {
        let end = ts.get(i).copied().unwrap_or(0.0) + du.get(i).copied().unwrap_or(0.0);
        let clean = t.replace('▁', " ");
        // Doubt about a comma says nothing about the word.
        let sure = if clean.chars().any(char::is_alphanumeric) { r.ys_log_probs.get(i).map_or(1.0, |p| p.exp()) } else { 1.0 };
        match words.last_mut() {
            Some(w) if !clean.starts_with(' ') => { w.text.push_str(&clean); w.end = end; w.sure = w.sure.min(sure) }
            _ => words.push(Word { text: clean.trim().to_string(), end, sure }),
        }
    }
    words.retain(|w| !w.text.is_empty());
    Hyp { cut: words.len(), words, len: samples as f32 / SR as f32 }
}

pub struct Engine {
    rec: OfflineRecognizer,
    vad: VoiceActivityDetector,
    pub t: Tuning,
    pend: Vec<f32>,
    /// Current phrase, or the last moments of non-speech kept as pre-roll.
    buf: Vec<f32>,
    speaking: bool,
    speech_end: usize,
    decoded: usize,
    last: Hyp,
    quiet: usize,
    /// For measurements: seconds of audio in each reading, and seconds it took.
    pub took: Vec<(f32, f32)>,
}

const WIN: usize = 512;
const PREROLL: usize = SR * 4 / 10;

impl Engine {
    pub fn new(models: &Path, t: Tuning) -> Option<Self> {
        let p = |n: &str| Some(models.join(n).to_string_lossy().into_owned());
        let mut c = OfflineRecognizerConfig::default();
        c.model_config.transducer.encoder = p("encoder.int8.onnx");
        c.model_config.transducer.decoder = p("decoder.int8.onnx");
        c.model_config.transducer.joiner = p("joiner.int8.onnx");
        c.model_config.tokens = p("tokens.txt");
        c.model_config.model_type = Some("nemo_transducer".into());
        c.model_config.num_threads = t.threads;
        let rec = OfflineRecognizer::create(&c)?;
        let mut v = VadModelConfig::default();
        v.silero_vad.model = p("silero_vad.onnx");
        v.silero_vad.threshold = 0.2;
        v.silero_vad.min_silence_duration = 0.4;
        v.silero_vad.min_speech_duration = 0.1;
        v.silero_vad.window_size = WIN as i32;
        v.sample_rate = SR as i32;
        v.num_threads = 1;
        let vad = VoiceActivityDetector::create(&v, 40.0)?;
        Some(Engine { rec, vad, t, pend: vec![], buf: vec![], speaking: false, speech_end: 0, decoded: 0,
            last: Hyp::default(), quiet: 0, took: vec![] })
    }

    fn run(&mut self, n: usize) -> Option<OfflineRecognizerResult> {
        let t0 = std::time::Instant::now();
        let s = self.rec.create_stream();
        s.accept_waveform(SR as i32, &self.buf[..n]);
        self.rec.decode(&s);
        self.took.push((n as f32 / SR as f32, t0.elapsed().as_secs_f32()));
        s.get_result()
    }

    /// Feeds audio. `behind` is true when more audio is already waiting: live updates are then skipped.
    pub fn feed(&mut self, audio: &[f32], behind: bool, out: &mut dyn FnMut(Out)) {
        self.pend.extend_from_slice(audio);
        let mut at = 0;
        while self.pend.len() - at >= WIN {
            let w: Vec<f32> = self.pend[at..at + WIN].to_vec();
            at += WIN;
            self.window(&w, out);
        }
        self.pend.drain(..at);
        if self.speaking && !behind {
            self.maybe_partial(out);
        }
    }

    fn window(&mut self, w: &[f32], out: &mut dyn FnMut(Out)) {
        let peak = w.iter().fold(0f32, |a, x| a.max(x.abs()));
        self.quiet = if peak < 3e-4 { self.quiet + WIN } else { 0 };
        self.buf.extend_from_slice(w);
        // True silence costs nothing: the voice detector is not even run.
        if self.quiet > SR && !self.speaking {
            let n = self.buf.len().saturating_sub(PREROLL);
            self.buf.drain(..n);
            return;
        }
        self.vad.accept_waveform(w);
        while !self.vad.is_empty() {
            self.vad.pop();
        }
        let voice = self.vad.detected();
        if voice {
            if !self.speaking {
                self.speaking = true;
                self.decoded = 0;
                self.last = Hyp::default();
            }
            self.speech_end = self.buf.len();
        }
        if !self.speaking {
            let n = self.buf.len().saturating_sub(PREROLL);
            self.buf.drain(..n);
            return;
        }
        if self.buf.len() - self.speech_end >= (self.t.pause * SR as f32) as usize {
            self.finish(out);
        } else if self.buf.len() as f32 > self.t.max_phrase * SR as f32 {
            self.split(out);
        }
    }

    fn maybe_partial(&mut self, out: &mut dyn FnMut(Out)) {
        let n = self.buf.len();
        let step = self.t.step_base + self.t.step_factor * n as f32 / SR as f32;
        if (n as f32) < self.t.first * SR as f32 || ((n - self.decoded) as f32) < step * SR as f32 {
            return;
        }
        if let Some(r) = self.run(n) {
            self.decoded = n;
            self.last = hyp(&r, n);
            out(Out::Partial(self.last.clone()));
        }
    }

    fn finish(&mut self, out: &mut dyn FnMut(Out)) {
        let n = (self.speech_end + SR * 3 / 10).min(self.buf.len());
        // The last live update may already have heard the end of the phrase.
        let text = if self.decoded >= self.speech_end + SR / 10 {
            std::mem::take(&mut self.last)
        } else {
            self.run(n).map(|r| hyp(&r, n)).unwrap_or_default()
        };
        out(Out::Final(text));
        self.speaking = false;
        self.decoded = 0;
        self.last = Hyp::default();
        let k = self.buf.len().saturating_sub(PREROLL);
        self.buf.drain(..k);
    }

    /// Someone talks without pausing: settle the older part at its widest word gap and carry on from there.
    fn split(&mut self, out: &mut dyn FnMut(Out)) {
        let n = self.buf.len();
        let total = n as f32 / SR as f32;
        let Some(r) = self.run(n) else { return };
        let ts = r.timestamps.clone().unwrap_or_default();
        let mut best = None;
        let mut score = f32::MIN;
        for i in 1..r.tokens.len().min(ts.len()) {
            let word = r.tokens[i].starts_with(' ') || r.tokens[i].starts_with('▁');
            if !word || ts[i] < total * 0.45 || ts[i] > total - 1.2 {
                continue;
            }
            let mut s = ts[i] - ts[i - 1];
            if r.tokens[i - 1].ends_with(['.', '?', '!']) { s += 1.0 } else if r.tokens[i - 1].ends_with(',') { s += 0.3 }
            if s > score { score = s; best = Some(i) }
        }
        let mut h = hyp(&r, n);
        let cut = match best {
            Some(i) => {
                // Word starts among the settled tokens.
                h.cut = (0..i).filter(|&k| k == 0 || r.tokens[k].starts_with([' ', '▁'])).count().min(h.words.len());
                // The recognizer stamps a word slightly late, so step back a little.
                ((ts[i] - 0.12).max(ts[i - 1] + 0.04) * SR as f32) as usize
            }
            None => n,
        };
        out(Out::Final(h));
        let cut = cut.min(n);
        self.buf.drain(..cut);
        self.speech_end = self.speech_end.saturating_sub(cut);
        self.decoded = 0;
        self.last = Hyp::default();
    }

    /// Ends the current phrase now (end of a file, pause).
    pub fn flush(&mut self, out: &mut dyn FnMut(Out)) {
        if self.speaking {
            self.finish(out);
        }
    }
}

