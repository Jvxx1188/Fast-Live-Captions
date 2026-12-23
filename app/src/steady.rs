//! Splits the recognizer's changing guesses into settled words, which are never replaced or moved again, and the
//! open words after them, which may still change.
use crate::engine::{Hyp, Word};

#[derive(Clone, Copy)]
pub struct Policy {
    /// Seconds of speech that must follow a word before it is settled.
    pub margin: f32,
    /// Also require two guesses in a row to agree on it.
    pub agree: bool,
}
impl Default for Policy {
    fn default() -> Self { Policy { margin: 1.0, agree: false } }
}

/// Change to what is on screen: words to add for good, and the open words that follow them now.
pub struct Text {
    /// Each word with how sure the recognizer is of it, 0 to 1.
    pub add: Vec<(String, f32)>,
    pub open: String,
}

pub struct Steady {
    pub p: Policy,
    /// Words of the current phrase already settled on screen.
    shown: Vec<String>,
    prev: Vec<String>,
    /// Open words as they are on screen.
    view: Vec<String>,
    /// Keep an open word on screen until two guesses in a row want it changed.
    pub hold: bool,
    /// For measurements: summed delay between a word being said and settled, and how many words.
    pub delay: (f32, u32),
}

pub fn norm(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How many words of `b` correspond to all of `a`, by smallest edit distance.
fn covered(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for x in a {
        let mut diag = row[0];
        row[0] += 1;
        for j in 1..=b.len() {
            let up = row[j];
            row[j] = (diag + (*x != b[j - 1]) as usize).min(up + 1).min(row[j - 1] + 1);
            diag = up;
        }
    }
    (0..=b.len()).min_by_key(|&j| (row[j], j.abs_diff(a.len()))).unwrap_or(0)
}

impl Steady {
    pub fn new(p: Policy) -> Self { Steady { p, shown: vec![], prev: vec![], view: vec![], hold: true, delay: (0.0, 0) } }

    /// The open words to show. `before` is what the guess before this one had in their place.
    fn calm(&mut self, settled: &[String], open: &[Word], before: &[String]) {
        let mut new: Vec<String> = open.iter().map(|x| x.text.clone()).collect();
        // Every guess ends like a finished sentence, so the newest word's punctuation means nothing yet.
        if let Some(w) = new.last_mut() { if self.hold { w.truncate(w.trim_end_matches(['.', ',', '?', '!']).len()) } }
        let old: Vec<String> = self.view.iter().map(|w| norm(w)).collect();
        let gone = covered(settled, &old);
        self.view.drain(..gone);
        let old = &old[gone..];
        let same = old.iter().zip(&new).take_while(|(a, b)| **a == norm(b)).count();
        // The newest word on screen may be half heard, so it is free to grow.
        let sure = !self.hold || same + 1 >= old.len() && new.len() >= old.len() || before.get(same) == new.get(same).map(|w| norm(w)).as_ref();
        if sure {
            self.view.truncate(same);
            self.view.extend_from_slice(&new[same..]);
        }
    }

    fn emit(&mut self, w: &[Word], len: f32) -> Text {
        for x in w { self.delay.0 += len - x.end; self.delay.1 += 1 }
        Text {
            add: w.iter().map(|x| (x.text.clone(), x.sure)).collect(),
            open: self.view.join(" "),
        }
    }

    /// A new guess for the phrase still being spoken. 
    pub fn partial(&mut self, h: &Hyp) -> Text {
        let n: Vec<String> = h.words.iter().map(|w| norm(&w.text)).collect();
        let from = covered(&self.shown, &n);
        let pf = covered(&self.shown, &self.prev);
        let mut to = from;
        // The newest word is always held back: its ending and punctuation are still open.
        while to + 1 < n.len() && h.words[to].end <= h.len - self.p.margin
            && (!self.p.agree || self.prev.get(pf + to - from) == Some(&n[to])) { to += 1 }
        self.shown.extend_from_slice(&n[from..to]);
        let before = self.prev.get(pf + to - from..).unwrap_or(&[]).to_vec();
        self.calm(&n[from..to], &h.words[to..], &before);
        self.prev = n;
        self.emit(&h.words[from..to], h.len)
    }

    /// The phrase is settled up to word `h.cut`; anything after it opens the next phrase.
    pub fn settle(&mut self, h: &Hyp) -> Text {
        let n: Vec<String> = h.words.iter().map(|w| norm(&w.text)).collect();
        let from = covered(&self.shown, &n);
        self.prev.clear();
        self.view = h.words[h.cut.max(from)..].iter().map(|w| w.text.clone()).collect();
        if from <= h.cut {
            self.shown.clear();
            return self.emit(&h.words[from..h.cut], h.len);
        }
        // Words past the cut are already on screen: remember them so they are not shown twice.
        let k = covered(&n[..h.cut], &self.shown);
        self.shown.drain(..k);
        self.emit(&[], h.len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(t: &str, cut: Option<usize>) -> Hyp {
        let words: Vec<Word> = t.split_whitespace().enumerate().map(|(i, w)| Word { text: w.into(), end: i as f32 + 0.5, sure: 1.0 }).collect();
        Hyp { cut: cut.unwrap_or(words.len()), len: words.len() as f32, words }
    }
    fn say(t: Text) -> String { t.add.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ") }
    #[test]
    fn only_grows() {
        let mut s = Steady::new(Policy { margin: 0.6, agree: true });
        assert_eq!(say(s.partial(&h("I play", None))), "");
        assert_eq!(say(s.partial(&h("I play lots of", None))), "I play");
        assert_eq!(Steady::new(Policy { margin: 1.0, agree: false }).partial(&h("I play lots of", None)).open, "of");
        // A change of mind about shown words does not touch them, and nothing is repeated.
        assert_eq!(say(s.partial(&h("I played lots of sharks", None))), "lots of");
        assert_eq!(say(s.settle(&h("I played lots of sharks and fishes.", None))), "sharks and fishes.");
        // An open word stays until two guesses in a row want another one; the newest word may grow at once.
        let mut s = Steady::new(Policy { margin: 9.0, agree: true });
        assert_eq!(s.partial(&h("we went to the be", None)).open, "we went to the be");
        assert_eq!(s.partial(&h("we went to the beach", None)).open, "we went to the beach");
        assert_eq!(s.partial(&h("he went to the beach today", None)).open, "we went to the beach");
        assert_eq!(s.partial(&h("we went to the beach today", None)).open, "we went to the beach today");
        s.partial(&h("we want to the beach today", None));
        assert_eq!(s.partial(&h("we want to the beach today", None)).open, "we want to the beach today");
        let mut s = Steady::new(Policy { margin: 0.6, agree: true });
        s.settle(&h("one two three", None));
        // A cut before words already on screen.
        s.partial(&h("one two three four five", None));
        assert_eq!(say(s.partial(&h("one two three four five six", None))), "one two three four five");
        assert_eq!(say(s.settle(&h("one two three four five six", Some(3)))), "");
        assert_eq!(say(s.settle(&h("four five six seven", None))), "six seven");
    }
}
