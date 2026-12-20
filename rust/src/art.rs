// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Moving ASCII (American Standard Code for Information Interchange) art for the M5040G's ART key (user, 2026-12-12: "a bunch of random moving asci art as well").
//!
//! A frame is two rows of 16 characters. The generator sends it as one 32-character caption row and as the
//! metadata. A random piece plays for 12 seconds.
//!
//! The art uses only the characters that CEA-608 carries as themselves: letters, digits, space and
//! ! " # $ % & ' ( ) + , - . / : ; < = > ? @ [ ]. (608 replaces * \ ^ _ ` { | } ~ with accented letters.)
//!
//! Why a separate file: the art is one job, apart from the generator. Used by generator.rs (the frames) and lib.rs (NAMES
//! in the status).

/// The number of columns in a row. A frame is two rows. Why: two rows of 16 fill one 32-character 608 caption row.
pub const WIDTH: usize = 16;

/// The METERS piece (the L and R of the main meters). Why: the METERS key of the M5040G shows it alone.
pub const METERS: usize = 5;

/// The names of the pieces. Why: the face's tooltip shows which pieces play.
pub const NAMES: [&str; 11] = ["FISH", "BALL", "TRAIN", "WAVE", "ROCKET", "METERS", "WALKER", "SNAKE", "RAIN", "SCANNER", "DANCE"];

/// The DANCE piece: a string of dancers that moves around. Why: the ART key plays it (user, 2026-12-12: "I would like
/// more of a string of dancing ascii that moves around").
pub const DANCE: usize = 10;

/// Gives an empty frame (spaces). Why: each frame starts empty.
fn blank() -> [[u8; WIDTH]; 2] {
    [[b' '; WIDTH]; 2]
}

/// Writes `s` into a row from column `col`, and clips it at the edges. Why: the pieces move in and out of the frame.
fn put(grid: &mut [[u8; WIDTH]; 2], row: usize, column: i64, text: &str) {
    for (offset, byte) in text.bytes().enumerate() {
        let position = column + offset as i64;
        if (0..WIDTH as i64).contains(&position) {
            grid[row][position as usize] = byte;
        }
    }
}

/// Gives a fast, repeatable hash. Why: the same step always draws the same frame.
fn hash(input: u64) -> u64 {
    let mut mixed = input.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    mixed ^= mixed >> 31;
    mixed = mixed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed ^ (mixed >> 29)
}

/// Gives the number of cells lit on a METERS row for `db` decibels full scale: 3 decibels a cell, 14 cells from −42 to 0 decibels full scale.
///
/// Why: METERS mirrors the main meters of the XTM (Ward-Beck XTM console; user, 2026-12-12: "i really liked the Left and right as meters
/// --- it they mirroed the audio level meters.... that would be amazing").
pub fn cells_for(decibels: f64) -> usize {
    if !decibels.is_finite() { return 0; }
    (((decibels + 42.0) / 3.0).floor().max(0.0) as usize).min(WIDTH - 2)
}

/// Gives piece `p` at step `t`: 32 characters, row one then row two. `lr` is the level of the main meters (L, R in
/// decibels full scale); without it, METERS moves at random.
///
/// Why: the generator sends this text as the caption row and as the metadata.
pub fn frame(piece: usize, tick: u64, lr: Option<(f64, f64)>) -> String {
    let mut grid = blank();
    let span = WIDTH as i64 + 8;
    let along = |speed: u64| (tick / speed) as i64 % span - 4;
    match piece % NAMES.len() {
        0 => {
            // A fish swims to the right. Its bubbles rise behind it.
            let position = along(1);
            put(&mut grid, 1, position, "><(('>");
            if tick.is_multiple_of(2) {
                put(&mut grid, 0, position - 2, "o");
            } else {
                put(&mut grid, 0, position - 4, ".");
            }
        }
        1 => {
            // A ball bounces between the walls, up and down.
            let step = (tick % 28) as i64;
            let position = if step < 14 { step + 1 } else { 28 - step };
            grid[0][0] = b'['; grid[1][0] = b'[';
            grid[0][WIDTH - 1] = b']'; grid[1][WIDTH - 1] = b']';
            put(&mut grid, (tick % 2) as usize, position, "O");
        }
        2 => {
            // A train goes to the left, with smoke above the engine.
            let position = WIDTH as i64 - (tick as i64 % (WIDTH as i64 + 16));
            put(&mut grid, 1, position, "[]o=[]=[]=[]=[]");
            put(&mut grid, 0, position + 1 + (tick % 2) as i64, "()");
        }
        3 => {
            // A wave rolls along.
            const UP: &[u8] = b".-'\"'-.  ";
            for column in 0..WIDTH {
                // The crests of the wave are on row one, its troughs on row two.
                let shade = (column + tick as usize) % 9;
                grid[0][column] = if (2..=4).contains(&shade) { UP[shade] } else { b' ' };
                grid[1][column] = if (2..=4).contains(&shade) { b' ' } else { UP[shade] };
            }
        }
        4 => {
            // A rocket moves along the row. Its flame flickers.
            let position = along(1);
            put(&mut grid, 0, position, "=>");
            put(&mut grid, 0, position - 3, if tick.is_multiple_of(2) { ")))" } else { "))" });
            put(&mut grid, 1, position - 6, ". . ");
        }
        5 => {
            // The L and R of the main meters (the Tap's meter tap), 3 decibels a cell; the top three cells (above −9 decibels full scale)
            // are '!'. Without levels, two meters move at random.
            for row in 0..2 {
                let level = match lr {
                    Some((l, r)) => cells_for(if row == 0 { l } else { r }),
                    None => (hash(tick * 2 + row as u64) % 13) as usize + 1,
                };
                grid[row][0] = if row == 0 { b'L' } else { b'R' };
                for column in 0..level.min(WIDTH - 2) {
                    grid[row][column + 2] = if column >= 11 { b'!' } else { b'#' };
                }
            }
        }
        6 => {
            // A person walks across and waves.
            let position = along(1);
            put(&mut grid, 0, position, if tick.is_multiple_of(2) { "o/" } else { "o-" });
            put(&mut grid, 1, position - 1, if tick.is_multiple_of(2) { "/(" } else { "/)" });
        }
        7 => {
            // A snake goes around both rows.
            let cells = 2 * WIDTH as u64;
            for step in 0..7u64 {
                let cell = (tick + cells - step) % cells;
                let (row, column) = if cell < WIDTH as u64 { (0, cell as usize) } else { (1, WIDTH - 1 - (cell - WIDTH as u64) as usize) };
                grid[row][column] = if step == 0 { b'@' } else { b'o' };
            }
        }
        8 => {
            // Rain falls.
            for row in 0..2 {
                for column in 0..WIDTH {
                    // A drop on row one at this step is on row two at the next step.
                    if hash((tick + 1 - row as u64) * 64 + column as u64).is_multiple_of(5) {
                        grid[row][column] = if row == 0 { b'\'' } else { b'.' };
                    }
                }
            }
        }
        10 => {
            // A string of dancers, one every 5 columns, that slides one way then back. Each dancer changes its arms
            // and its legs on its own beat. (No backslash or bar: 608 does not carry them.)
            const ARMS: [&str; 6] = ["<o>", ">o<", "-o-", "(o)", "<o/", "/o>"];
            const LEGS: [&str; 5] = ["/ >", "< )", "( )", ") (", "< >"];
            let second = (tick / 2) % 60;
            let off = if second < 30 { second } else { 60 - second } as i64;
            for offset in -1..5i64 {
                let position = offset * 5 + off % 5 - 1;
                let id = (offset - off / 5 + 100) as u64;
                let beat = tick / 2 + id % 3;
                put(&mut grid, 0, position, ARMS[(hash(beat * 31 + id) % ARMS.len() as u64) as usize]);
                put(&mut grid, 1, position, LEGS[(hash(beat * 37 + id + 1000) % LEGS.len() as u64) as usize]);
            }
        }
        _ => {
            // A scanner light moves back and forth.
            let phase = (tick % 26) as i64;
            let position = if phase < 13 { phase } else { 26 - phase };
            put(&mut grid, 0, position, "<==>");
            put(&mut grid, 1, 0, "-.-.-.-.-.-.-.-.");
        }
    }
    grid.iter().map(|row| String::from_utf8_lossy(row).into_owned()).collect()
}

/// Gives the piece that plays at `secs` (seconds since the epoch, or any clock). The piece changes each 12 seconds.
///
/// Why: `lane` keeps the caption and the metadata on different pieces.
pub fn piece_at(seconds: u64, lane: u64) -> usize {
    let first = (hash(seconds / 12 + lane * 7919) % NAMES.len() as u64) as usize;
    if lane == 0 {
        return first;
    }
    let second_piece = piece_at(seconds, 0);
    if first == second_piece { (first + 1) % NAMES.len() } else { first }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_is_two_rows_of_608_safe_characters() {
        for piece in 0..NAMES.len() {
            for tick in 0..200 {
                let frame_text = frame(piece, tick, if tick % 2 == 0 { Some((-12.0, -60.0)) } else { None });
                assert_eq!(frame_text.len(), 2 * WIDTH, "{} at {tick}: {frame_text:?}", NAMES[piece]);
                assert!(!frame_text.bytes().any(|byte| b"*\\^_`{|}~".contains(&byte) || !(0x20..0x7F).contains(&byte)), "{} at {tick}: {frame_text:?}", NAMES[piece]);
            }
        }
    }

    #[test]
    fn meters_mirror_the_main_meters() {
        let frame_text = frame(5, 0, Some((0.0, -60.0)));
        assert_eq!(&frame_text[..WIDTH], "L ###########!!!");
        assert_eq!(&frame_text[WIDTH..], "R               ");
        assert_eq!(cells_for(-21.0), 7);
        assert_eq!(cells_for(f64::NEG_INFINITY), 0);
    }

    #[test]
    fn the_two_lanes_differ() {
        for seconds in (0..10_000).step_by(12) {
            assert_ne!(piece_at(seconds, 0), piece_at(seconds, 1));
        }
    }
}
