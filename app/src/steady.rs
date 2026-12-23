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
    pub fn new(p: Policy) -> Self { Steady { p, shown: vec![], prev: vec![], delay: (0.0, 0) } }

    fn emit(&mut self, w: &[Word], len: f32, open: &[Word]) -> Text {
        for x in w { self.delay.0 += len - x.end; self.delay.1 += 1 }
        Text {
            add: w.iter().map(|x| (x.text.clone(), x.sure)).collect(),
            open: open.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" "),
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
        self.prev = n;
        self.emit(&h.words[from..to], h.len, &h.words[to..])
    }

    /// The phrase is settled up to word `h.cut`; anything after it opens the next phrase.
    pub fn settle(&mut self, h: &Hyp) -> Text {
        let n: Vec<String> = h.words.iter().map(|w| norm(&w.text)).collect();
        let from = covered(&self.shown, &n);
        self.prev.clear();
        if from <= h.cut {
            self.shown.clear();
            return self.emit(&h.words[from..h.cut], h.len, &h.words[h.cut..]);
        }
        // Words past the cut are already on screen: remember them so they are not shown twice.
        let k = covered(&n[..h.cut], &self.shown);
        self.shown.drain(..k);
        self.emit(&[], h.len, &h.words[from..])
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
        // A cut before words already on screen.
        s.partial(&h("one two three four five", None));
        assert_eq!(say(s.partial(&h("one two three four five six", None))), "one two three four five");
        assert_eq!(say(s.settle(&h("one two three four five six", Some(3)))), "");
        assert_eq!(say(s.settle(&h("four five six seven", None))), "six seven");
    }
}
