// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The rows of a caption: a text cut between words into CEA-608 rows, each with the time when it was said.
//!
//! Why a separate file: each captioner cuts its text the same way. Used by: the M5040C, the C303.

/// The longest row: a CEA-608 row.
pub const ROW: usize = 32;

/// Cuts a text into rows of at most ROW characters, between words (a longer word is cut).
///
/// Why: a row is one CEA-608 row and one timed record, so that each stands at its own time.
pub fn rows_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        if !row.is_empty() && row.chars().count() + 1 + word.len() > ROW {
            out.push(std::mem::take(&mut row));
        }
        while word.len() > ROW {
            out.push(word.drain(..ROW).collect());
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.extend(word);
    }
    if !row.is_empty() {
        out.push(row);
    }
    out
}

/// Gives the rows of a text said from `at` to `end`: (start, end, text) of each, by its share of the letters.
/// Why: each row stands at its own time.
pub fn timed(at: f64, end: f64, text: &str) -> Vec<(f64, f64, String)> {
    let cut = rows_of(text);
    let total: usize = cut.iter().map(|row| row.chars().count() + 1).sum::<usize>().max(1);
    let mut done = 0;
    cut.into_iter().map(|text| {
        let time_at = |letters: usize| at + (end - at) * letters as f64 / total as f64;
        let from = done;
        done += text.chars().count() + 1;
        (time_at(from), time_at(done), text)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_cut_between_words_and_follow_in_time() {
        assert_eq!(rows_of(""), Vec::<String>::new());
        assert_eq!(rows_of(&"x".repeat(40)), ["x".repeat(32), "x".repeat(8)]);
        let rows = timed(100.0, 110.0, "the quick brown fox jumps over the lazy dog and then it goes on for a third row");
        assert!(rows.len() == 3 && rows.iter().all(|row| row.2.chars().count() <= ROW));
        assert!(rows[0].0 == 100.0 && rows.windows(2).all(|pair| pair[0].1 == pair[1].0) && (rows[2].1 - 110.0).abs() < 1e-6);
    }
}
