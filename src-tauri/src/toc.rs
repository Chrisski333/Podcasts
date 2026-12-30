//! Table of contents from transcripts (since 3.5.3): an episode without chapters but with a timed transcript (from the feed or made on
//! this device, see whisper.rs) gets sections made from its text. They are served as its chapters, marked as made ('gen': true - the
//! side panel says so): marks on the progress slider, the name of the current section in the player, a list to jump to.
//!
//! The method is TextTiling (Hearst 1997), without any language model and for every language:
//!   1. The text is cut into blocks of about 30 seconds; the words of a block are counted (lower case, at least 3 letters).
//!   2. Words that are in almost half of all blocks or more carry no topic ('and', 'the', 'also', the name of the show, ...) and are left
//!      out - this replaces a list of stop words, so it works in every language.
//!   3. At every gap between two blocks the vocabulary of the 2 minutes before is compared with the 2 minutes after (cosine of the word
//!      counts, weighted by rarity). Where the similarity drops into a deep valley, the topic changes.
//!   4. The deepest valleys become the borders - at most one per 4 minutes and only where the valley is deeper than the average one, at
//!      least 2.5 minutes apart, none in the first and last 2 minutes.
//!   5. The title of a section: its up to three most characteristic words (often in it, rare in the other sections; at least 4 letters
//!      unless written in capitals like 'EU'), in the spelling used most in the text (so nouns keep their capital letters in German);
//!      words of the same stem are taken once.
//!
//! Episodes shorter than 8 minutes or with fewer than 600 words get no table of contents. The sections are a guide, not an editor's
//! chapters: borders can be a little early or late and titles are words, not sentences.

use std::collections::{HashMap, HashSet};

/// Length of a block in seconds
const BLOCK: f64 = 30.0;
/// Blocks compared on each side of a gap (4 x 30 s = 2 minutes)
const WINDOW: usize = 4;
/// Minimum length of an episode (s) and its number of words
const MIN_LEN: f64 = 480.0;
const MIN_WORDS: usize = 600;
/// At most one section per this many seconds, and at most this many sections
const PER_SECTION: f64 = 240.0;
const MAX_SECTIONS: usize = 15;
/// Words in more than this share of the blocks are left out
const COMMON: f64 = 0.45;

/// The words of a text: lower case, letters and digits, at least 3 characters, not only digits; with their spelling in the text
fn words(text: &str) -> Vec<(String, String)> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|w| w.trim_matches(|c| c == '\'' || c == '’'))
        .filter(|w| w.chars().count() >= 3 && !w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| (w.to_lowercase(), w.to_string()))
        .collect()
}

/// Cosine of two weighted word counts
fn cosine(a: &HashMap<&str, f64>, b: &HashMap<&str, f64>) -> f64 {
    let dot: f64 = a.iter().filter_map(|(k, x)| b.get(k).map(|y| x * y)).sum();
    let na: f64 = a.values().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.values().map(|x| x * x).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na * nb) }
}

/// Do two words share their stem (same first 5 letters, or one starts with the other)?
fn same_stem(a: &str, b: &str) -> bool {
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let n = x.len().min(y.len());
    (n >= 5 && x[..5] == y[..5]) || (n >= 3 && (a.starts_with(b) || b.starts_with(a)))
}

/// Makes the sections of a timed transcript: segments (start in seconds, text) in their order. Returns [(start, title)] - empty if the
/// episode is too short or no clear sections are found.
pub fn build(segs: &[(f64, String)]) -> Vec<(f64, String)> {
    let Some(last) = segs.last() else { return vec![] };
    let total = last.0;
    // 1. blocks of about 30 seconds
    struct Block {
        start: f64,
        words: Vec<(String, String)>,
    }
    let mut blocks: Vec<Block> = vec![];
    let mut n_words = 0;
    for (start, text) in segs {
        let w = words(text);
        n_words += w.len();
        match blocks.last_mut() {
            Some(b) if *start - b.start < BLOCK => b.words.extend(w),
            _ => blocks.push(Block { start: *start, words: w }),
        }
    }
    if total < MIN_LEN || n_words < MIN_WORDS || blocks.len() < 2 * WINDOW + 2 {
        return vec![];
    }
    // 2. words that carry no topic
    let nb = blocks.len() as f64;
    let mut df: HashMap<&str, usize> = HashMap::new();
    for b in &blocks {
        let uniq: HashSet<&str> = b.words.iter().map(|w| w.0.as_str()).collect();
        for w in uniq {
            *df.entry(w).or_default() += 1;
        }
    }
    let topical = |w: &str| df.get(w).is_some_and(|&d| (d as f64) / nb <= COMMON);
    let idf = |w: &str| (nb / *df.get(w).unwrap_or(&1) as f64).ln();
    let counts: Vec<HashMap<&str, f64>> = blocks
        .iter()
        .map(|b| {
            let mut m: HashMap<&str, f64> = HashMap::new();
            for (w, _) in &b.words {
                if topical(w) {
                    *m.entry(w.as_str()).or_default() += 1.0;
                }
            }
            m
        })
        .collect();
    // 3. similarity at every gap (gap g lies before block g), smoothed
    let window = |from: usize, to: usize| -> HashMap<&str, f64> {
        let mut m: HashMap<&str, f64> = HashMap::new();
        for c in &counts[from..to] {
            for (w, n) in c {
                *m.entry(w).or_default() += n * idf(w);
            }
        }
        m
    };
    let gaps: Vec<usize> = (WINDOW..blocks.len() - WINDOW + 1).collect();
    let raw: Vec<f64> = gaps.iter().map(|&g| cosine(&window(g - WINDOW, g), &window(g, g + WINDOW))).collect();
    let sim: Vec<f64> = (0..raw.len()).map(|k| {
        let (a, b) = (k.saturating_sub(1), (k + 1).min(raw.len() - 1));
        raw[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
    }).collect();
    // depth of each valley: how far the similarity climbs again on both sides
    let depth: Vec<f64> = (0..sim.len()).map(|k| {
        let mut l = sim[k];
        for j in (0..k).rev() {
            if sim[j] < l { break; }
            l = sim[j];
        }
        let mut r = sim[k];
        for &x in &sim[k + 1..] {
            if x < r { break; }
            r = x;
        }
        (l - sim[k]) + (r - sim[k])
    }).collect();
    // 4. the deepest valleys become borders
    let want = ((total / PER_SECTION).round() as usize).clamp(2, MAX_SECTIONS) - 1;
    let min_gap = (total / (want as f64 + 1.0) / 2.0).max(150.0);
    let mean = depth.iter().sum::<f64>() / depth.len().max(1) as f64;
    let mut order: Vec<usize> = (0..depth.len()).collect();
    order.sort_by(|&a, &b| depth[b].total_cmp(&depth[a]));
    let mut borders: Vec<f64> = vec![];
    for k in order {
        if borders.len() >= want || depth[k] <= mean.max(0.02) {
            break;
        }
        let at = blocks[gaps[k]].start;
        if at < 120.0 || total - at < 120.0 || borders.iter().any(|b| (b - at).abs() < min_gap) {
            continue;
        }
        borders.push(at);
    }
    if borders.is_empty() {
        return vec![];
    }
    borders.sort_by(f64::total_cmp);
    // 5. titles: the most characteristic words of each section
    let mut starts = vec![0.0];
    starts.extend(borders);
    let section_of = |t: f64| starts.iter().rposition(|s| *s <= t).unwrap_or(0);
    let mut sec_counts: Vec<HashMap<&str, usize>> = vec![HashMap::new(); starts.len()];
    let mut spelling: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for b in &blocks {
        let s = section_of(b.start);
        for (w, orig) in &b.words {
            if topical(w) {
                *sec_counts[s].entry(w.as_str()).or_default() += 1;
                *spelling.entry(w.as_str()).or_default().entry(orig.as_str()).or_default() += 1;
            }
        }
    }
    let ns = starts.len() as f64;
    let mut out = vec![];
    for (s, start) in starts.iter().enumerate() {
        let mut scored: Vec<(&str, f64)> = sec_counts[s]
            .iter()
            // (in titles: words of 4 letters or more, shorter ones only as abbreviations written in capitals, e.g. 'EU', 'LTS')
            .filter(|(w, n)| **n >= 2 && (w.chars().count() >= 4 || spelling.get(*w).is_some_and(|m| m.keys().all(|o| o.chars().all(|c| !c.is_lowercase())))))
            .map(|(w, n)| {
                let in_secs = sec_counts.iter().filter(|c| c.contains_key(w)).count() as f64;
                (*w, *n as f64 * (1.0 + (ns / in_secs).ln()))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let mut picked: Vec<&str> = vec![];
        for (w, _) in scored {
            if picked.len() == 3 {
                break;
            }
            if !picked.iter().any(|p| same_stem(p, w)) {
                picked.push(w);
            }
        }
        let shown: Vec<String> = picked
            .iter()
            .map(|w| spelling.get(w).and_then(|m| m.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))).map_or(w.to_string(), |(o, _)| o.to_string()))
            .collect();
        out.push((*start, shown.join(" · ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three topics of 5 minutes each, with filler words that are everywhere: the borders come near 5 and 10 minutes, the titles name
    /// the topics
    #[test]
    fn finds_topics() {
        let topics = [
            ["Garden", "tomatoes", "seeds", "compost", "watering"],
            ["Bitcoin", "inflation", "banks", "interest", "markets"],
            ["Football", "goalkeeper", "penalty", "league", "stadium"],
        ];
        let mut segs = vec![];
        for (k, t) in topics.iter().enumerate() {
            for i in 0..60 {
                let a = t[i % 5];
                let b = t[(i * 3 + 1) % 5];
                // (a word of another topic now and then, as in real talk)
                let stray = topics[(k + 1) % 3][i % 5];
                let text = format!("and then we said that {a} is really about {b} and also {} you know", if i % 7 == 0 { stray } else { "something" });
                segs.push(((k * 60 + i) as f64 * 5.0, text));
            }
        }
        let toc = build(&segs);
        assert_eq!(toc.len(), 3, "{toc:?}");
        assert_eq!(toc[0].0, 0.0);
        assert!((toc[1].0 - 300.0).abs() <= 60.0 && (toc[2].0 - 600.0).abs() <= 60.0, "{toc:?}");
        for (k, t) in topics.iter().enumerate() {
            let title = &toc[k].1;
            assert!(t.iter().filter(|w| title.contains(*w)).count() >= 2, "{title} should name {t:?}");
            assert!(!title.contains("and") && !title.contains("really"), "{title}");
        }
        // (spelling of the text: 'Garden', 'Bitcoin', 'Football' keep their capital letter)
        assert!(toc.iter().any(|x| x.1.contains("Garden") || x.1.contains("Bitcoin") || x.1.contains("Football")), "{toc:?}");
    }

    /// Real text (only with TOC_TEST_FILES = files separated by ':'): the files one after the other as one transcript, 2.5 words per
    /// second; prints the sections and checks that a border is near the start of every file
    #[test]
    fn real_text() {
        let Ok(files) = std::env::var("TOC_TEST_FILES") else { return };
        let (mut segs, mut t, mut starts) = (vec![], 0.0, vec![]);
        for f in files.split(':') {
            starts.push(t);
            let text = std::fs::read_to_string(f).unwrap();
            let w: Vec<&str> = text.split_whitespace().collect();
            for c in w.chunks(12) {
                segs.push((t, c.join(" ")));
                t += c.len() as f64 / 2.5;
            }
        }
        let toc = build(&segs);
        eprintln!("files start at {starts:?}, length {t}");
        for x in &toc {
            eprintln!("{:>7.0}  {}", x.0, x.1);
        }
        for s in &starts[1..] {
            assert!(toc.iter().any(|x| (x.0 - s).abs() < 90.0), "no border near {s}: {toc:?}");
        }
    }

    #[test]
    fn too_short_or_one_topic() {
        let short: Vec<(f64, String)> = (0..50).map(|i| (i as f64 * 5.0, "a few words about the garden".to_string())).collect();
        assert!(build(&short).is_empty());
        let same: Vec<(f64, String)> = (0..200).map(|i| (i as f64 * 5.0, format!("the garden tomatoes seeds compost watering number {}", i % 3))).collect();
        assert!(build(&same).is_empty(), "{:?}", build(&same));
        assert!(same_stem("tomatoes", "tomato") && same_stem("garten", "gartens") && !same_stem("bank", "banana"));
    }
}
