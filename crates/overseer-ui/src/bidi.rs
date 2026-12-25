//! The order words written from the right are drawn in.

use crate::fonts::{needs, unspaced};

/// The text with words written from the right put in the order they're read,
/// for text set by egui itself.
#[must_use]
pub fn in_order(text: &str) -> String {
    ordered(text, reads_from_the_right(text))
}

pub(super) fn ordered(text: &str, rtl: bool) -> String {
    in_runs(text, rtl).into_iter().map(|(run, _)| run).collect()
}

/// The text in the order it's drawn from left to right, cut where its tracking or its
/// direction changes, and whether each run is set solid.
// egui lays runs out from the left and turns the letters inside one written
// from the right, so those keep the order they were typed in. Hangul, kana,
// Han and Thai are solid, because tracking between syllable blocks pulls a
// name apart into letters.
pub(super) fn in_runs(text: &str, rtl: bool) -> Vec<(String, bool)> {
    let line = if text.chars().any(from_the_right) {
        depths(&numbers(text), rtl)
    } else {
        text.chars().map(|c| (c, 0)).collect()
    };
    let kind = |(c, depth): (char, u8)| (unspaced(c), depth, from_the_right(c));
    let mut runs: Vec<(String, Kind)> = Vec::new();
    for (c, depth) in line {
        let mark = depth == 1 && !from_the_right(c);
        let c = if mark { turned(c) } else { c };
        match runs.last_mut() {
            Some((run, _)) if joins_on(run, c) => run.push(c),
            Some((run, last)) if *last == kind((c, depth)) && !mark => run.push(c),
            _ => runs.push((c.to_string(), kind((c, depth)))),
        }
    }
    for least in [2, 1] {
        for turn in runs.chunk_by_mut(|a, b| a.1.1 >= least && b.1.1 >= least) {
            if turn
                .first()
                .is_some_and(|(_, (_, depth, _))| *depth >= least)
            {
                turn.reverse();
            }
        }
    }
    runs.into_iter()
        .map(|(run, (solid, ..))| (run, solid))
        .collect()
}

/// The letters that spell a flag, two to a flag.
const FLAG: [(u32, u32); 1] = [(0x1_F1E6, 0x1_F1FF)];

/// What changes the character before it: accents, a picture's style, and a skin tone.
const CHANGES_THE_LAST: [(u32, u32); 3] =
    [(0x0300, 0x036F), (0xFE0E, 0xFE0F), (0x1_F3FB, 0x1_F3FF)];

/// Whether a character is drawn as one with the end of a run, so the two are never swapped.
fn joins_on(run: &str, c: char) -> bool {
    let in_flag = |c: &char| needs(&FLAG, *c);
    needs(&CHANGES_THE_LAST, c)
        || (in_flag(&c) && run.chars().rev().take_while(in_flag).count() % 2 == 1)
}

/// Whether a run is set solid, how deep it's turned, and whether it's written from the right.
type Kind = (bool, u8, bool);

/// The text with every number in Arabic or Persian digits turned round.
// egui turns such digits round like the letters beside them, and a separator
// cuts the number in two.
fn numbers(text: &str) -> String {
    let digit = |c: &char| matches!(c, '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}');
    let mut marked = between_digits(text, digit, |c| {
        matches!(c, '.' | ',' | ':' | '/' | '\u{60C}' | '\u{66B}' | '\u{66C}')
    });
    for number in marked.chunk_by_mut(|a, b| a.1 && b.1) {
        number.reverse();
    }
    marked.into_iter().map(|(c, _)| c).collect()
}

/// Each character, and whether it's a digit or joins two of them into one number.
fn between_digits(
    text: &str,
    digit: impl Fn(&char) -> bool,
    joins: impl Fn(char) -> bool,
) -> Vec<(char, bool)> {
    let chars: Vec<char> = text.chars().collect();
    let digit_at = |at: Option<usize>| at.and_then(|at| chars.get(at)).is_some_and(&digit);
    chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let joined = joins(*c) && digit_at(i.checked_sub(1)) && digit_at(i.checked_add(1));
            (*c, digit(c) || joined)
        })
        .collect()
}

/// Hebrew, Arabic and their neighbours, and the forms of them kept apart.
const FROM_THE_RIGHT: [(u32, u32); 4] = [
    (0x0590, 0x08FF),
    (0xFB1D, 0xFDFF),
    (0xFE70, 0xFEFF),
    (0x1_0800, 0x1_0CFF),
];

/// The letters that change how the numbers after them are ordered.
const ARABIC: [(u32, u32); 4] = [
    (0x0600, 0x07BF),
    (0x0860, 0x08FF),
    (0xFB50, 0xFDFF),
    (0xFE70, 0xFEFF),
];

const BRACKETS: [[char; 2]; 6] = [
    ['(', ')'],
    ['[', ']'],
    ['{', '}'],
    ['<', '>'],
    ['\u{AB}', '\u{BB}'],
    ['\u{2039}', '\u{203A}'],
];

pub(super) fn from_the_right(c: char) -> bool {
    needs(&FROM_THE_RIGHT, c)
}

/// Whether the first letter of a text is written from the right, as the whole of it is then.
pub(super) fn reads_from_the_right(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(from_the_right)
}

/// Which way a character goes in a line. A mark goes with what's round it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Left,
    Right,
    Number,
    Mark,
}

/// A sign that belongs to the number it's written against.
const fn of_a_number(c: char) -> bool {
    matches!(c, '#' | '%' | '\u{B0}' | '$' | '\u{A2}'..='\u{A5}' | '\u{20A0}'..='\u{20CF}')
}

/// The way of each character by itself.
fn ways(text: &str, rtl: bool) -> Vec<(char, Way)> {
    let latin = |c: &char| c.is_numeric() && !from_the_right(*c);
    let mut before = if rtl { Way::Right } else { Way::Left };
    let mut arabic = false;
    let mut out: Vec<(char, Way)> = Vec::new();
    let joins = |c| matches!(c, '.' | ',' | ':' | '/' | '-' | '+');
    let line = between_digits(text, latin, joins);
    for (at, &(c, number)) in line.iter().enumerate() {
        let beside = |at: Option<usize>| at.and_then(|at| line.get(at)).is_some_and(|(_, n)| *n);
        let number =
            number || (of_a_number(c) && (beside(at.checked_sub(1)) || beside(Some(at + 1))));
        // An Arabic letter leaves only the digits and their points together.
        let number = number && !(arabic && (matches!(c, '-' | '+') || of_a_number(c)));
        if c.is_alphabetic() {
            arabic = needs(&ARABIC, c);
        }
        let way = match c {
            _ if from_the_right(c) => Way::Right,
            _ if c.is_alphabetic() => Way::Left,
            // A number after a Latin word is part of what it says.
            _ if number && before == Way::Left => Way::Left,
            _ if number => Way::Number,
            // The end of a cut name, or an accent on the letter before.
            '\u{2026}' | '\u{300}'..='\u{36F}' => out.last().map_or(Way::Mark, |(_, way)| *way),
            _ => Way::Mark,
        };
        if matches!(way, Way::Left | Way::Right) {
            before = way;
        }
        out.push((c, way));
    }
    out
}

/// Gives both brackets of a pair one way, so neither leaves the words it's round.
fn pair_up(line: &mut [(char, Way)], base: Way) {
    let mut open: Vec<(usize, char)> = Vec::new();
    let mut pairs = Vec::new();
    for (at, (c, _)) in line.iter().enumerate() {
        if let Some([_, close]) = BRACKETS.iter().find(|[open, _]| open == c) {
            open.push((at, *close));
        } else if let Some(nth) = open.iter().rposition(|(_, close)| close == c) {
            pairs.extend(open.get(nth).map(|(from, _)| (*from, at)));
            open.truncate(nth);
        }
    }
    let strong = |way: Way| match way {
        Way::Number => Some(Way::Right),
        Way::Mark => None,
        way => Some(way),
    };
    for (from, to) in pairs {
        let find =
            |line: &[(char, Way)], what: Way| line.iter().any(|(_, w)| strong(*w) == Some(what));
        let inside = line.get(from..to).unwrap_or_default();
        let other = if base == Way::Left {
            Way::Right
        } else {
            Way::Left
        };
        let way = if !find(inside, base) && find(inside, other) {
            let before = line.get(..from).unwrap_or_default();
            before
                .iter()
                .rev()
                .find_map(|(_, w)| strong(*w))
                .unwrap_or(base)
        } else if find(inside, base) {
            base
        } else {
            continue;
        };
        for at in [from, to] {
            if let Some(bracket) = line.get_mut(at) {
                bracket.1 = way;
            }
        }
    }
}

/// How deep each character is turned: odd reads from the right, even from the left.
fn depths(text: &str, rtl: bool) -> Vec<(char, u8)> {
    let base = if rtl { Way::Right } else { Way::Left };
    let mut line = ways(text, rtl);
    pair_up(&mut line, base);
    let mut left = base;
    let mut out = Vec::with_capacity(line.len());
    for (at, (c, way)) in line.iter().enumerate() {
        let flat = |way: Way| if way == Way::Number { Way::Right } else { way };
        let way = if *way == Way::Mark {
            let right = line
                .iter()
                .skip(at)
                .map(|(_, w)| *w)
                .find(|w| *w != Way::Mark);
            if flat(left) == right.map_or(base, flat) {
                flat(left)
            } else {
                base
            }
        } else {
            left = *way;
            *way
        };
        out.push((
            *c,
            match way {
                Way::Right => 1,
                Way::Left if !rtl => 0,
                Way::Left | Way::Number | Way::Mark => 2,
            },
        ));
    }
    out
}

/// A bracket written from the right, which is drawn as its other half.
fn turned(c: char) -> char {
    BRACKETS
        .iter()
        .find_map(|[open, close]| match c {
            c if c == *open => Some(*close),
            c if c == *close => Some(*open),
            _ => None,
        })
        .unwrap_or(c)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_sentence_keeps_its_direction_and_its_marks() {
        let (one, two) = ("\u{05E9}\u{05DC}", "\u{05D0}\u{05D1}");
        for (typed, drawn) in [
            (format!("{one} {two} Jett"), format!("Jett {two} {one}")),
            (
                format!("{one} Jett Main {two}"),
                format!("{two} Jett Main {one}"),
            ),
            (format!("{one} 5v5 {two}"), format!("{two} 5v5 {one}")),
            (
                format!("Queued with {one}, lost"),
                format!("Queued with {one}, lost"),
            ),
            (format!("Lost (with {one})"), format!("Lost (with {one})")),
            (
                format!("Lost ({one} {two})."),
                format!("Lost ({two} {one})."),
            ),
            (format!("{one} 10:30, {two}"), format!("{two} ,10:30 {one}")),
            (format!("{one} 50%! {two}"), format!("{two} !50% {one}")),
            (format!("{one} (Jett)"), format!("(Jett) {one}")),
            (format!("Jett {one}\u{2026}"), format!("Jett \u{2026}{one}")),
        ] {
            assert_eq!(super::in_order(&typed), drawn, "{typed}");
        }
    }

    /// The orders the Unicode bidirectional algorithm gives.
    #[test]
    fn a_score_after_a_word_from_the_right_reads_as_typed() {
        let (hebrew, arabic) = ("\u{05E9}\u{05DC}", "\u{0633}\u{0644}");
        for (typed, after_hebrew, after_arabic) in [
            ("13-5", "13-5", "5-13"),
            ("24-12-2026", "24-12-2026", "2026-12-24"),
            ("#1", "#1", "1#"),
            ("+5", "5+", "5+"),
            ("2+3", "2+3", "3+2"),
            ("50%", "50%", "%50"),
            ("$20", "$20", "20$"),
            ("20\u{B0}", "20\u{B0}", "\u{B0}20"),
            ("10:30", "10:30", "10:30"),
            ("1.5", "1.5", "1.5"),
        ] {
            for (word, drawn) in [(hebrew, after_hebrew), (arabic, after_arabic)] {
                let line = format!("{word} {typed}");
                assert_eq!(super::in_order(&line), format!("{drawn} {word}"), "{line}");
                // A sign at the very end goes the way of the English line.
                let drawn = match typed {
                    "50%" if word == arabic => "50 \u{0633}\u{0644}%".to_owned(),
                    "20\u{B0}" if word == arabic => "20 \u{0633}\u{0644}\u{B0}".to_owned(),
                    _ => format!("{drawn} {word}"),
                };
                let line = format!("Won {word} {typed}");
                assert_eq!(super::in_order(&line), format!("Won {drawn}"), "{line}");
                let line = format!("{word} Jett {typed}");
                assert_eq!(
                    super::in_order(&line),
                    format!("Jett {typed} {word}"),
                    "{line}"
                );
            }
        }
        for line in ["Won 13-5", "#1 on 24-12-2026, +5"] {
            assert_eq!(super::in_order(line), line);
        }
    }

    #[test]
    fn a_picture_of_several_characters_stays_whole() {
        let word = "\u{05E9}\u{05DC}";
        let of = |codes: &[u32]| -> String {
            codes.iter().copied().filter_map(char::from_u32).collect()
        };
        let (canada, france) = (of(&[0x1_F1E8, 0x1_F1E6]), of(&[0x1_F1EB, 0x1_F1F7]));
        let waving = of(&[0x1_F44B, 0x1_F3FD]);
        for picture in [&canada, &waving] {
            let line = format!("{word} {picture} {word}");
            assert_eq!(super::in_order(&line), line);
        }
        let line = format!("{word} {canada}{france}");
        assert_eq!(super::in_order(&line), format!("{france}{canada} {word}"));
    }

    #[test]
    fn an_accent_stays_on_a_letter_from_the_right() {
        let word = "\u{05E9}\u{0301}\u{05DC}";
        assert_eq!(super::in_order(word), word);
        assert_eq!(
            super::in_order(&format!("{word} Jett")),
            format!("Jett {word}")
        );
    }
}
