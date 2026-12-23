//! Offline English/Spanish dictionary: one sorted text file, searched on disk, so it takes no memory while unused.
//! Line: `en:word` then groups of 7 fields: base form, part of speech, translations, meaning in English,
//! meaning in Spanish, example, translated example.
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

pub struct Sense { pub base: String, pub pos: String, pub tr: String, pub en: String, pub es: String, pub ex: String, pub ex_tr: String }

fn find(path: &Path, key: &str) -> Option<Vec<Sense>> {
    let mut f = BufReader::new(File::open(path).ok()?);
    let (mut lo, mut hi) = (0u64, f.get_ref().metadata().ok()?.len());
    let mut line = Vec::new();
    // Invariant: the wanted line starts in lo..hi, and lo is always the start of a line.
    while lo < hi {
        let mid = (lo + hi) / 2;
        let mut at = mid.max(lo);
        if at > lo {
            f.seek(SeekFrom::Start(at - 1)).ok()?;
            line.clear();
            at = at - 1 + f.read_until(b'\n', &mut line).ok()? as u64;
        }
        if at >= hi { hi = mid; continue }
        f.seek(SeekFrom::Start(at)).ok()?;
        line.clear();
        let n = f.read_until(b'\n', &mut line).ok()? as u64;
        let k = line.split(|&b| b == b'\t').next()?;
        match k.cmp(key.as_bytes()) {
            std::cmp::Ordering::Less => lo = at + n,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let s = String::from_utf8_lossy(&line);
                let v: Vec<&str> = s.trim_end_matches('\n').split('\t').skip(1).collect();
                return Some(v.chunks_exact(7).map(|c| Sense {
                    base: c[0].into(), pos: c[1].into(), tr: c[2].into(), en: c[3].into(), es: c[4].into(), ex: c[5].into(), ex_tr: c[6].into(),
                }).collect());
            }
        }
    }
    None
}

const EN: &str = " the and is are was were of to in it that you he she we they this with for on have has had do does did not be at what my your i'm it's don't but so if there from his her would will can just ";
const ES: &str = " el la los las de que y es en un una por con para no se lo su al del como más pero me te mi tu sí está están son fue muy ya hay esto eso porque cuando qué yo ella nos le este esta ";

/// Which language the words around the clicked one are in, or None when unclear.
fn language(context: &[String]) -> Option<&'static str> {
    let n = |l: &str| context.iter().filter(|w| l.contains(&format!(" {} ", w.to_lowercase()))).count()
        + if std::ptr::eq(l, ES) { context.iter().filter(|w| w.contains(['ñ', 'á', 'é', 'í', 'ó', 'ú', '¿', '¡'])).count() } else { 0 };
    let (a, b) = (n(EN), n(ES));
    if a == b { None } else { Some(if a > b { "en" } else { "es" }) }
}

/// Keeps the word itself: no quotes, dots or commas around it.
pub fn bare(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric()).replace('’', "'").to_lowercase()
}

pub fn lookup(path: &Path, word: &str, context: &[String]) -> Option<Vec<Sense>> {
    let w = bare(word);
    let first = language(context).unwrap_or("en");
    let langs = if first == "en" { ["en", "es"] } else { ["es", "en"] };
    // "dog's" is looked up as "dog" when it has no entry of its own.
    let short = w.strip_suffix("'s").map(str::to_string);
    for l in langs {
        for x in std::iter::once(&w).chain(short.as_ref()) {
            if let Some(s) = find(path, &format!("{l}:{x}")) { return Some(s) }
        }
    }
    None
}

pub fn pos_name(p: &str, es: bool) -> &str {
    let (a, b) = match p {
        "verb" => ("verb", "verbo"), "noun" => ("noun", "sustantivo"), "adj" => ("adjective", "adjetivo"), "adv" => ("adverb", "adverbio"),
        "pron" => ("pronoun", "pronombre"), "prep" => ("preposition", "preposición"), "conj" => ("conjunction", "conjunción"),
        "article" => ("article", "artículo"), "det" => ("determiner", "determinante"), "intj" => ("interjection", "interjección"),
        "name" => ("name", "nombre propio"), "num" => ("number", "número"), "contraction" => ("contraction", "contracción"), "phrase" => ("phrase", "frase"),
        "particle" => ("particle", "partícula"), _ => ("", ""),
    };
    if es { b } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_words() {
        let p = Path::new("../dictionary/dictionary.tsv");
        let all = std::fs::read(p).unwrap();
        let keys: Vec<String> = all.split(|&b| b == b'\n').filter(|l| !l.is_empty()).map(|l| String::from_utf8(l.split(|&b| b == b'\t').next().unwrap().to_vec()).unwrap()).collect();
        assert!(keys.windows(2).all(|w| w[0].as_bytes() < w[1].as_bytes()));
        for k in keys.iter().step_by(97).chain([&keys[0], keys.last().unwrap()]) { assert!(find(p, k).is_some_and(|s| !s.is_empty()), "{k}"); }
        assert!(find(p, "en:zzzzqq").is_none() && find(p, "aa").is_none() && find(p, "zz").is_none());
        let c = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(lookup(p, "Issue.", &c("it's not an issue")).unwrap()[0].tr.contains("asunto"));
        assert!(lookup(p, "auto", &c("batería para el auto")).unwrap()[0].tr.contains("car"));
        assert!(lookup(p, "¿Estás", &c("¿Estás con un amigo?")).is_some());
    }
}
