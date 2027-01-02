//! Comparing values: the same account, card or phone number can be written in many ways.
//!
//! The gate never keeps what agents read. It keeps keyed fingerprints, which are enough to recognise
//! a value again and useless without this gate's own key.

use crate::link;
use base64::Engine as _;
use keptgate_core::Label;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// Letters and digits only, in one case and one alphabet style: `5010 0311-7420` becomes `501003117420`.
pub fn plain(text: &str) -> String {
    text.nfkc().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).map(ascii_digit).collect()
}

/// One spelling for a name in which every sign counts, such as the path of a file.
pub fn same(text: &str) -> String {
    text.nfkc().filter(|c| !is_hidden(*c) && !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// The zero of every script that has its own digits, from Arabic to Thai. The other nine follow it.
const ZEROS: [u32; 66] = [
    0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810,
    0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0x104A0, 0x10D30,
    0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0, 0x116D0, 0x116DA, 0x11730, 0x118E0, 0x11950, 0x11BF0,
    0x11C50, 0x11D50, 0x11DA0, 0x11DE0, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1E140, 0x1E2F0, 0x1E5F1, 0x1E950,
];

/// Digits of other scripts read the same as 0 to 9.
fn ascii_digit(c: char) -> char {
    let code = c as u32;
    let last = ZEROS.partition_point(|zero| *zero <= code);
    let zero = last.checked_sub(1).map(|i| ZEROS[i]);
    zero.and_then(|zero| char::from_digit(code - zero, 10)).unwrap_or(c)
}

/// Characters that are invisible, or that change the direction of the text around them. `app.js` has
/// the same list.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{2800}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The text of a single value, or `None` for a list, an object or nothing.
pub fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(written(n)),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A number the way most programs write it: 98200.0 is 98200.
fn written(number: &serde_json::Number) -> String {
    const EXACT: f64 = 9e15;
    match number.as_f64() {
        Some(f) if number.is_f64() && f.fract() == 0.0 && f.abs() < EXACT => format!("{f:.0}"),
        _ => number.to_string(),
    }
}

/// Did the agent leave this out? A `false` or a zero is a value.
pub fn is_nothing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.iter().all(is_nothing),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

/// Every single value inside, in order.
pub fn leaves(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(leaves).collect(),
        Value::Object(map) => map.values().flat_map(leaves).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// Each argument as one text, and the names of the keys inside it, which can carry data too.
pub fn as_texts(args: &Value) -> Vec<String> {
    fn keys(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
            Value::Object(map) => map.iter().for_each(|(k, v)| {
                out.push(k.clone());
                keys(v, out);
            }),
            _ => {}
        }
    }
    let one = |value: &Value| {
        let mut names = vec![];
        keys(value, &mut names);
        [leaves(value).join(" "), names.join(" "), all_text(value).join(" ")]
    };
    let mut texts: Vec<String> = match args {
        Value::Object(map) => map.values().flat_map(one).collect(),
        other => one(other).into(),
    };
    texts.retain(|t| !t.is_empty());
    texts.dedup();
    texts
}

/// Every single value and every object key inside. Keys can carry data too.
pub fn all_text(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(all_text).collect(),
        Value::Object(map) => map.iter().flat_map(|(k, v)| std::iter::once(k.clone()).chain(all_text(v))).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// The value at a dotted path, such as `payment.account`.
pub fn at<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| v.get(key))
}

pub fn set(value: &mut Value, path: &str, new: Value) {
    let found = path.split('.').try_fold(value, |v, key| v.get_mut(key));
    if let Some(place) = found {
        *place = new;
    }
}

/// Like [`set`], and also when nothing is there yet.
pub fn put(value: &mut Value, path: &str, new: Value) {
    let mut place = value;
    for key in path.split('.') {
        if !place.is_object() {
            *place = Value::Object(serde_json::Map::new());
        }
        place = &mut place[key];
    }
    *place = new;
}

/// What an agent sent, to tell whether an answer only repeats it, also in other groups or another order.
pub struct Sent(HashSet<[char; 3]>);

impl Sent {
    pub fn new(args: Option<&Value>) -> Self {
        let texts = args.map(all_text).unwrap_or_default();
        let joined = plain(&texts.concat());
        let all = texts.iter().map(|t| plain(t)).chain([joined]);
        Sent(all.flat_map(|text| threes(&text)).collect())
    }

    /// Is every character of this value in a group of three that the agent sent?
    pub fn holds(&self, piece: &str) -> bool {
        let mut reached = 0;
        for (i, three) in threes(piece).into_iter().enumerate() {
            if self.0.contains(&three) && i <= reached {
                reached = i + 3;
            }
        }
        reached > 0 && reached == piece.chars().count()
    }
}

fn threes(text: &str) -> Vec<[char; 3]> {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

/// Argument paths that no description mentions.
pub fn undescribed(args: &Value, described: &BTreeSet<&str>) -> Vec<String> {
    fn walk(value: &Value, path: &str, described: &BTreeSet<&str>, out: &mut Vec<String>) {
        if !path.is_empty() && described.contains(path) {
            return;
        }
        match value {
            Value::Object(map) if path.is_empty() || described.iter().any(|d| d.starts_with(&format!("{path}."))) => {
                for (key, inner) in map {
                    // A dot in a key could pose as a described path.
                    let next = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                    if key.contains('.') || key.is_empty() { out.push(next) } else { walk(inner, &next, described, out) }
                }
            }
            _ => out.push(path.to_owned()),
        }
    }
    let mut out = vec![];
    match args {
        Value::Object(_) => walk(args, "", described, &mut out),
        Value::Null => {}
        _ => out.push("arguments".into()),
    }
    out
}

/// Reads an amount as a whole number of the smallest unit. Anything unusual is `None`, never a guess.
pub fn amount(value: &Value, decimals: u32, smallest_unit: bool) -> Option<i64> {
    let text = match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_owned(),
        _ => return None,
    };
    let decimals = if smallest_unit { 0 } else { decimals as usize };
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    // A number such as 100.0 is whole. The text "100.000" could mean a hundred thousand in some countries.
    let part = if value.is_number() { part.trim_end_matches('0') } else { part };
    if whole.is_empty() || !digits(whole) || !digits(part) || part.len() > decimals || text.ends_with('.') {
        return None;
    }
    format!("{whole}{part:0<decimals$}").parse().ok()
}

/// Reads a date such as 2027-02-01 as a number of days since 1970. Anything else is `None`: 02/03 is in February for
/// some and in March for others, and a time can belong to another day elsewhere.
pub fn day(text: &str) -> Option<i64> {
    let number = |part: &str, long: usize| if part.len() == long && part.bytes().all(|b| b.is_ascii_digit()) { part.parse().ok() } else { None };
    let mut parts = text.trim().split('-');
    let (year, month, day): (i64, i64, i64) = (number(parts.next()?, 4)?, number(parts.next()?, 2)?, number(parts.next()?, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if parts.next().is_some() || !(1..=last).contains(&day) {
        return None;
    }
    // Counted from March, so that the extra day of a leap year comes last.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    Some(365 * year + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + (153 * month + 2) / 5 + day - 719_469)
}

/// The date of a day since 1970, as `day` reads it.
pub fn date(day: i64) -> String {
    let start = |year: i64| 365 * year + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) - 719_468;
    // Counted from March, so that the extra day of a leap year comes last.
    let mut year = (day + 719_468).div_euclid(365);
    while start(year) > day {
        year -= 1;
    }
    let rest = day - start(year);
    let month = (5 * rest + 2) / 153;
    let (month, year) = if month < 10 { (month + 3, year) } else { (month - 9, year + 1) };
    format!("{year:04}-{month:02}-{:02}", rest - (153 * ((month + 9) % 12) + 2) / 5 + 1)
}

/// Does this say that something happens again and again? Only a clear no is a no.
pub fn repeats(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Array(items) => items.iter().any(repeats),
        Value::Object(map) => map.values().any(repeats),
        one => {
            let text = scalar(one).unwrap_or_default().trim().to_ascii_lowercase();
            let once = ["onetime", "oneoff", "single"].contains(&text.replace(['-', '_', ' '], "").as_str());
            !once && !matches!(text.as_str(), "" | "0" | "false" | "no" | "none" | "never" | "once")
        }
    }
}

/// Shorter pieces, such as "14", would match by accident.
const SHORTEST_PIECE: usize = 4;
const LINE_ENDS: [char; 7] = ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || ",;:()<>[]{}\"'|=".contains(c)).filter(|w| !w.is_empty()).collect()
}

/// The parts of a text between commas, colons and line ends. A comma inside a number is not an end.
fn sections(text: &str) -> Vec<&str> {
    let (mut out, mut start) = (vec![], 0);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let before_a_gap = chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        if LINE_ENDS.contains(&c) || (",;:|".contains(c) && before_a_gap) {
            out.push(&text[start..i]);
            start = i + c.len_utf8();
        }
    }
    out.push(&text[start..]);
    out
}

/// Could this word be part of a number written in groups: 5010 0311 7420 71?
fn numeric(word: &str) -> bool {
    word.chars().any(|c| ascii_digit(c).is_ascii_digit()) && word.chars().filter(|c| c.is_alphabetic()).count() <= 4
}

/// Pieces of a text that could be an account, a card, an order or an address. The answer is false for
/// a piece that is only a part of a longer number: in "7120 0099 3344 55", nobody wrote "0099334455". Two lines
/// are not one number either, because a chat shows the messages of different people below each other.
pub fn pieces(text: &str) -> BTreeMap<String, bool> {
    const LONGEST: usize = 80;
    const MOST_GROUPS: usize = 10;
    let mut found = BTreeMap::new();
    let mut keep = |piece: &str, whole: bool| {
        let p = plain(piece);
        if (SHORTEST_PIECE..=LONGEST).contains(&p.chars().count()) && (p.chars().any(|c| c.is_ascii_digit()) || piece.contains('@')) {
            *found.entry(p).or_insert(false) |= whole;
        }
    };
    keep(text, !text.trim().contains(LINE_ENDS));
    for run in words(text).chunk_by(|a, b| numeric(a) && numeric(b)) {
        let place = |word: &str| word.as_ptr() as usize - text.as_ptr() as usize;
        let on_one_line = run.first().zip(run.last()).is_some_and(|(first, last)| !text[place(first)..place(last)].contains(LINE_ENDS));
        for start in 0..run.len() {
            let mut joined = String::new();
            for (i, word) in run[start..].iter().take(MOST_GROUPS).enumerate() {
                joined.push_str(word);
                // Eight digits without a gap are a number of their own, whatever stands next to them.
                keep(&joined, (i + 1 == run.len() && on_one_line) || (i == 0 && word.chars().filter(char::is_ascii_digit).count() >= 8));
            }
        }
    }
    for section in sections(text) {
        for run in words(section).chunk_by(|a, b| numeric(a) && numeric(b)).filter(|run| run.len() <= MOST_GROUPS) {
            keep(&run.concat(), true);
        }
    }
    found
}

/// Is this piece put together from these parts, with at most three other letters or digits in a row? Gives the
/// least trusted label of the parts in it. A chat may show two messages below each other, and together they
/// read like one number.
pub fn made_of(piece: &str, parts: &BTreeMap<String, Label>) -> Option<Label> {
    if let Some(label) = parts.get(piece) {
        return Some(*label);
    }
    let mut least: Option<Label> = None;
    // For each place that can be reached: how many characters since the last part.
    let mut reached: BTreeMap<usize, usize> = BTreeMap::from([(0, 0)]);
    while let Some((at, gap)) = reached.pop_first() {
        if at == piece.len() {
            return least;
        }
        for (i, next) in piece[at..].char_indices() {
            let end = at + i + next.len_utf8();
            if let Some(label) = parts.get(&piece[at..end]) {
                least = Some(least.map_or(*label, |l| l.min(*label)));
                reached.insert(end, 0);
            } else if i == 0 && gap < 3 {
                let place = reached.entry(end).or_insert(gap + 1);
                *place = (*place).min(gap + 1);
            }
        }
    }
    None
}

pub fn candidates(text: &str) -> BTreeSet<String> {
    pieces(text).into_keys().collect()
}

/// Is every number in this text made of numbers that were seen before? An agent can put a number of
/// its own next to a real one, so each group of digits must belong to one that is known.
pub fn numbers_are(text: &str, mut seen: impl FnMut(&str) -> Result<bool, String>) -> Result<bool, String> {
    for run in words(text).split(|word| !numeric(word)) {
        if plain(&run.concat()).chars().count() < SHORTEST_PIECE {
            continue;
        }
        // Entry n says whether the first n groups are known.
        let mut known = vec![true];
        for end in 1..=run.len() {
            let mut fits = false;
            for start in (end.saturating_sub(10)..end).filter(|start| known[*start]) {
                fits = seen(&plain(&run[start..end].concat()))?;
                if fits {
                    break;
                }
            }
            known.push(fits);
        }
        if known.last() != Some(&true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Could this be a card number? They end in a digit that is worked out from the others.
pub fn has_card_number(text: &str) -> bool {
    let is_card = |p: &String| {
        let digits: Vec<u32> = p.chars().filter_map(|c| c.to_digit(10)).collect();
        let double = |(i, d): (usize, &u32)| if i % 2 == 1 { d * 2 / 10 + d * 2 % 10 } else { *d };
        digits.len() == p.len() && (13..=19).contains(&digits.len()) && digits.iter().rev().enumerate().map(double).sum::<u32>() % 10 == 0
    };
    readings(text).iter().any(|text| candidates(text).iter().any(is_card))
}

/// More than this cannot be checked quickly enough. Everyone else would have to wait.
pub fn too_much(texts: &[String]) -> bool {
    texts.iter().map(String::len).sum::<usize>() > LONGEST_CHECKED
        || texts.iter().map(|t| words(t).len()).sum::<usize>() > MOST_PIECES * 4
        || texts.iter().map(|t| pieces(t).len()).sum::<usize>() > MOST_PIECES
}

/// Browsers round large numbers, so a person must see them as text.
pub fn numbers_to_text(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(numbers_to_text),
        Value::Object(map) => map.values_mut().for_each(numbers_to_text),
        Value::Number(n) => *value = Value::String(written(n)),
        _ => {}
    }
}

/// Other readings of the same text, in case data was encoded to slip past.
fn readings(text: &str) -> Vec<String> {
    let mut out = decoded(text);
    out.push(text.chars().rev().collect());
    out
}

/// The text itself, and what a program would make of it that knows the common encodings. One can stand inside another,
/// such as percent signs inside base64, so whatever comes out is read again.
pub fn decoded(text: &str) -> Vec<String> {
    const DEEPEST: usize = 5;
    let mut out = vec![(text.to_owned(), 0)];
    let mut seen = HashSet::from([text.to_owned()]);
    let mut next = 0;
    while let Some((text, deep)) = out.get(next).cloned() {
        next += 1;
        if deep == DEEPEST {
            continue;
        }
        let plain = percent_encoding::percent_decode_str(&text).decode_utf8_lossy().into_owned();
        for more in [plain, link::without_codes(&text)].into_iter().chain(codes_in(&text)) {
            if !more.trim().is_empty() && seen.insert(more.clone()) {
                out.push((more, deep + 1));
            }
        }
    }
    out.into_iter().map(|(text, _)| text).collect()
}

/// What stands in the parts of this text that can be base64 or hex.
fn codes_in(text: &str) -> Vec<String> {
    use base64::engine::{DecodePaddingMode::Indifferent, GeneralPurpose, GeneralPurposeConfig};
    const ENGINE: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(Indifferent),
    );
    const SHORTEST: usize = 8;
    let mut codes = BTreeSet::new();
    // A code ends at any other sign, such as a full stop. The signs in the middle can belong to it or to a path around it.
    // The path is read along with it then, and makes no letter in front of it.
    for run in text.split(|c: char| !c.is_ascii_alphanumeric() && !"+/-_".contains(c)) {
        if run.len() >= SHORTEST {
            codes.insert(run);
        }
    }
    let mut out = vec![];
    for code in codes {
        // Letters in front of a code move everything behind them, so it is read from each of its first letters.
        let plain = code.replace('-', "+").replace('_', "/");
        for start in 0..4 {
            let rest = &plain[start..];
            let whole = rest.len() - usize::from(rest.len() % 4 == 1);
            out.extend(ENGINE.decode(&rest[..whole]).ok().and_then(readable));
        }
        for hex in code.split(|c: char| !c.is_ascii_hexdigit()).filter(|hex| hex.len() >= SHORTEST) {
            for start in 0..2 {
                let (pairs, _) = hex.as_bytes()[start..].as_chunks::<2>();
                out.extend(readable(pairs.iter().filter_map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()).collect()));
            }
        }
    }
    out
}

/// The words in these bytes. If they are not a text as a whole, only what is long enough not to be there by chance.
fn readable(bytes: Vec<u8>) -> Option<String> {
    const BY_CHANCE: usize = 6;
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return Some(text),
        Err(other) => other.into_bytes(),
    };
    let text = String::from_utf8_lossy(&bytes);
    let words = text.split(|c: char| c.is_control() || c == '\u{fffd}').filter(|words| words.chars().count() >= BY_CHANCE);
    Some(words.collect::<Vec<_>>().join(" ")).filter(|words| !words.is_empty())
}

/// Makes keyed fingerprints of values.
#[derive(Clone)]
pub struct Marker {
    key: [u8; 32],
    base: u64,
}

const PRIME: u64 = (1 << 61) - 1;

fn times(a: u64, b: u64) -> u64 {
    let wide = u128::from(a) * u128::from(b);
    let sum = ((wide >> 61) as u64) + ((wide as u64) & PRIME);
    if sum >= PRIME { sum - PRIME } else { sum }
}

impl Marker {
    pub fn new(key: [u8; 32]) -> Self {
        let hash = blake3::derive_key("keptgate 2026 rolling base", &key);
        let mut low = [0; 8];
        low.copy_from_slice(&hash[..8]);
        Marker { key, base: u64::from_le_bytes(low) % (PRIME - 1000) + 500 }
    }

    /// A fingerprint of a value that has already been through [`plain`].
    pub fn mark(&self, plain: &str) -> String {
        blake3::keyed_hash(&self.key, plain.as_bytes()).to_hex()[..40].to_owned()
    }

    fn roll(&self, chars: &[char]) -> u64 {
        chars.iter().fold(0, |sum, c| (times(sum, self.base) + u64::from(*c as u32)) % PRIME)
    }

    pub fn quick(&self, plain: &str) -> (usize, u64) {
        let chars: Vec<char> = plain.chars().collect();
        (chars.len(), self.roll(&chars))
    }
}

pub const LONGEST_CHECKED: usize = 200_000;
const MOST_PIECES: usize = 10_000;

/// Who a private value belongs to, and which field it was in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Owner {
    pub field: String,
    pub customer: Option<String>,
}

/// Every private value the gate has seen, as fingerprints, arranged so that a text can be searched for all of them.
#[derive(Default)]
pub struct PrivateIndex {
    by_length: BTreeMap<usize, HashMap<u64, BTreeMap<String, BTreeSet<Owner>>>>,
}

/// Shorter values, such as a first name, would match by accident.
const SHORTEST_PRIVATE: usize = 5;
const LONGEST_PRIVATE: usize = 64;

impl PrivateIndex {
    /// The forms in which a private value is remembered. None when it is too short to recognise.
    pub fn forms(value: &str) -> Vec<String> {
        let p: String = plain(value).chars().take(LONGEST_PRIVATE).collect();
        let long = p.chars().count();
        let mut forms = vec![];
        // People leave out the country code and the first zero, so the end of a phone number is enough.
        if p.chars().all(|c| c.is_ascii_digit()) && (10..=15).contains(&long) {
            forms.push(p[long - if long == 10 { 8 } else { 9 }..].to_owned());
        }
        if long >= SHORTEST_PRIVATE {
            forms.push(p);
        }
        forms
    }

    pub fn add(&mut self, length: usize, roll: u64, mark: String, owner: Owner) {
        self.by_length.entry(length).or_default().entry(roll).or_default().entry(mark).or_default().insert(owner);
    }

    /// Every private value inside these texts, also when it is encoded or split over two of them.
    pub fn find(&self, marker: &Marker, texts: &[String]) -> Vec<BTreeSet<Owner>> {
        self.find_marks(marker, texts).into_values().collect()
    }

    /// Whose is a value with this mark?
    pub fn owners(&self, length: usize, roll: u64, mark: &str) -> Option<&BTreeSet<Owner>> {
        self.by_length.get(&length)?.get(&roll)?.get(mark)
    }

    /// The same as [`PrivateIndex::find`], with the mark of each value.
    pub fn find_marks(&self, marker: &Marker, texts: &[String]) -> BTreeMap<String, BTreeSet<Owner>> {
        let mut found: BTreeMap<String, BTreeSet<Owner>> = BTreeMap::new();
        if self.by_length.is_empty() {
            return found;
        }
        let mut forms: BTreeSet<String> = texts.iter().flat_map(|t| readings(t)).map(|t| plain(&t)).collect();
        let ends: Vec<(String, String)> = texts
            .iter()
            .map(|text| {
                let all: Vec<char> = plain(text).chars().collect();
                let from = all.len().saturating_sub(LONGEST_PRIVATE - 1);
                (all.iter().take(LONGEST_PRIVATE - 1).collect(), all[from..].iter().collect())
            })
            .collect();
        for (i, (_, tail)) in ends.iter().enumerate() {
            for (j, (head, _)) in ends.iter().enumerate() {
                // With very many texts, only neighbours: the work must stay small.
                if i != j && (ends.len() <= 24 || i.abs_diff(j) == 1) {
                    forms.insert(format!("{tail}{head}"));
                }
            }
        }
        for form in forms {
            self.search(marker, &form, |mark, owners| {
                found.entry(mark.to_owned()).or_insert_with(|| owners.clone());
            });
        }
        found
    }

    fn search(&self, marker: &Marker, text: &str, mut hit: impl FnMut(&str, &BTreeSet<Owner>)) {
        let chars: Vec<char> = text.chars().collect();
        for (&length, rolls) in &self.by_length {
            if chars.len() < length {
                break;
            }
            let top = (1..length).fold(1, |power, _| times(power, marker.base));
            let mut sum = marker.roll(&chars[..length]);
            for start in 0..=chars.len() - length {
                if start > 0 {
                    let gone = times(u64::from(chars[start - 1] as u32), top);
                    sum = (times((sum + PRIME - gone) % PRIME, marker.base) + u64::from(chars[start + length - 1] as u32)) % PRIME;
                }
                if let Some(marks) = rolls.get(&sum) {
                    let piece: String = chars[start..start + length].iter().collect();
                    let mark = marker.mark(&piece);
                    if let Some(owners) = marks.get(&mark) {
                        hit(&mark, owners);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_day_and_its_date_are_the_same() {
        assert_eq!((date(0), date(-1), date(11_016)), ("1970-01-01".into(), "1969-12-31".into(), "2000-02-29".into()));
        for one in (-140_000..140_000).step_by(7) {
            assert_eq!(day(&date(one)), Some(one));
        }
    }

    #[test]
    fn only_a_clear_date_is_read() {
        for (text, wanted) in [
            ("1970-01-01", Some(0)),
            ("1969-12-31", Some(-1)),
            ("2000-02-29", Some(11016)),
            ("2027-01-01", Some(20819)),
            (" 2027-02-01 ", Some(20850)),
            ("2028-03-01", Some(day("2028-02-28").map_or(0, |d| d + 2))),
        ] {
            assert_eq!(day(text), wanted, "{text}");
        }
        for odd in [
            "",
            "tomorrow",
            "01/02/2027",
            "2027-2-1",
            "2027-02-30",
            "2027-02-29",
            "2100-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-04-31",
            "2027-02-01T09:00",
            "2027-02-01T00:00:00Z",
            "20270201",
            "+027-02-01",
            "2027-02-01-01",
            "02027-02-01",
            "2027-02-0\u{0661}",
        ] {
            assert_eq!(day(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_a_clear_no_is_a_no() {
        use serde_json::json;
        for no in [
            json!(null),
            json!(""),
            json!(false),
            json!(0),
            json!("No"),
            json!(" none "),
            json!("ONCE"),
            json!("never"),
            json!("One-time"),
            json!("one_off"),
            json!("single"),
            json!([]),
            json!({}),
            json!({ "every": null }),
        ] {
            assert!(!repeats(&no), "{no}");
        }
        for yes in
            [json!(true), json!(1), json!("daily"), json!("* * * * *"), json!("-"), json!("not once"), json!(["", "weekly"]), json!({ "every": 7 })]
        {
            assert!(repeats(&yes), "{yes}");
        }
    }

    #[test]
    fn a_number_made_of_an_agents_parts_is_found() {
        let parts =
            BTreeMap::from([("918200".to_owned(), Label::Outside), ("44508823".to_owned(), Label::Unknown), ("7120".to_owned(), Label::Outside)]);
        for (piece, label) in [
            ("91820044508823", Some(Label::Unknown)),
            ("91820012344508823", Some(Label::Unknown)), // three digits that nobody can trace
            ("918200123444508823", None),
            ("71200099334455", None), // only its first four digits were sent before
            ("918200", Some(Label::Outside)),
            ("1234", None),
        ] {
            assert_eq!(made_of(piece, &parts), label, "{piece}");
        }
    }
    use serde_json::json;

    #[test]
    fn the_same_account_written_differently_is_the_same() {
        for way in ["50100311742071", "5010 0311 7420 71", "5010-0311-7420-71", "５０１００３１１７４２０７１", "५०१००३११७४२०७१", "๕๐๑๐๐๓๑๑๗๔๒๐๗๑"]
        {
            assert_eq!(plain(way), "50100311742071", "{way}");
        }
    }

    #[test]
    fn every_script_with_digits_is_in_order() {
        assert!(ZEROS.is_sorted());
        for zero in ZEROS {
            let ten: String = (zero..zero + 10).filter_map(char::from_u32).map(ascii_digit).collect();
            assert_eq!(ten, "0123456789", "U+{zero:X}");
        }
        assert_eq!(plain("Müller 7ก"), "MÜLLER7ก");
    }

    #[test]
    fn a_part_of_a_number_is_not_the_number() {
        let found = pieces("Pay ₹1,82,000 to 5010 0311 7420 71 for invoice 2214");
        for (piece, whole) in [("182000", true), ("50100311742071", true), ("2214", true), ("0311742071", false), ("82000", false)] {
            assert_eq!(found.get(piece), Some(&whole), "{piece}");
        }
    }

    #[test]
    fn two_lines_are_not_one_number() {
        for between in ["\n", "\r\n", "\u{2028}", " \n\n "] {
            let found = pieces(&["918", "200", "445", "088", "23"].join(between));
            assert_eq!(found.get("91820044508823"), Some(&false), "{between:?}");
            assert_eq!(pieces(&format!("Pay to:{between}5010 0311 7420 71{between}Thanks")).get("50100311742071"), Some(&true));
        }
    }

    #[test]
    fn a_number_made_of_known_parts_has_the_worst_label() {
        let parts = BTreeMap::from([("9182".to_owned(), Label::System), ("4508".to_owned(), Label::Outside), ("7777".to_owned(), Label::Unknown)]);
        for (piece, label) in [("9182004508823", Some(Label::Outside)), ("IN99182", Some(Label::System)), ("918200004508", None), ("5555", None)] {
            assert_eq!(made_of(piece, &parts), label, "{piece}");
        }
    }

    #[test]
    fn a_number_that_nobody_wrote_is_noticed() {
        let known = |text: &str| numbers_are(text, |p| Ok(["2214", "50100311742071", "182000"].contains(&p))).unwrap();
        assert!(known("14 boxes: pay ₹1,82,000 to 5010 0311 7420 71 for invoice 2214"));
        assert!(known("2214 5010 0311 7420 71"), "two known numbers next to each other");
        for text in ["Pay 77770000123456", "2214 7777 0000 1234 56", "777 700 001 234 56", "0311 7420 71"] {
            assert!(!known(text), "{text}");
        }
    }

    #[test]
    fn card_numbers_are_recognised() {
        for card in ["4111 1111 1111 1111", "card 5500-0000-0000-0004 please"] {
            assert!(has_card_number(card), "{card}");
        }
        assert!(!has_card_number("4111 1111 1111 1112") && !has_card_number("order 7781"));
    }

    #[test]
    fn amounts_are_read_exactly_or_not_at_all() {
        let read = |v: Value| amount(&v, 2, false);
        assert_eq!(read(json!(182000)), Some(18_200_000));
        assert_eq!(read(json!(182000.0)), Some(18_200_000));
        assert_eq!(read(json!(10.5)), Some(1_050));
        assert_eq!(read(json!("10.50")), Some(1_050));
        assert_eq!(amount(&json!(1050), 2, true), Some(1_050));
        for bad in [
            json!("1,82,000"),
            json!("1.005"),
            json!("100.000"),
            json!(-5),
            json!("1e9"),
            json!(1e30),
            json!(""),
            json!("."),
            json!("5."),
            json!(null),
            json!([5]),
            json!("99999999999999999999"),
            json!("₹500"),
            json!("0x10"),
        ] {
            assert_eq!(read(bad.clone()), None, "{bad}");
        }
    }

    #[test]
    fn an_account_is_found_in_text_however_it_is_grouped() {
        let found = candidates("Kindly pay 5010 0311 7420 71 by Friday, invoice 2214. Mail billing@northlane.example");
        for value in ["50100311742071", "2214", "BILLINGNORTHLANEEXAMPLE"] {
            assert!(found.contains(value), "{value} is missing from {found:?}");
        }
    }

    #[test]
    fn arguments_nobody_described_are_named() {
        let described = BTreeSet::from(["to", "payment.account"]);
        let args = json!({"to": "x", "bcc": "y", "payment": {"account": 1, "override": 2}, "payment.account": 3});
        assert_eq!(undescribed(&args, &described), ["bcc", "payment.override", "payment.account"]);
        assert!(undescribed(&json!({"to": {"any": 1}}), &described).is_empty());
        assert_eq!(undescribed(&json!([1]), &described), ["arguments"]);
    }

    fn index(marker: &Marker, values: &[(&str, &str)]) -> PrivateIndex {
        let mut index = PrivateIndex::default();
        for (value, customer) in values {
            for form in PrivateIndex::forms(value) {
                let (length, roll) = marker.quick(&form);
                index.add(length, roll, marker.mark(&form), Owner { field: "phone".into(), customer: Some((*customer).into()) });
            }
        }
        index
    }

    #[test]
    fn private_values_are_found_when_hidden() {
        let marker = Marker::new([7; 32]);
        let index = index(&marker, &[("+91 08200 11234", "c1"), ("meera@home.example", "c2")]);
        let find = |texts: &[&str]| {
            let owners = index.find(&marker, &texts.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>());
            owners.into_iter().flatten().collect::<BTreeSet<_>>().len()
        };
        assert_eq!(find(&["Call 910820011234 today"]), 1);
        assert_eq!(find(&["Call 08200 11234 or 008200-11234"]), 1, "without the country code");
        assert_eq!(find(&["Call 91-08200", "11234 today"]), 1, "split over two fields");
        assert_eq!(find(&["11234 today", "x", "Call 91-08200"]), 1, "split the other way round");
        assert_eq!(find(&["see https://x.example/?d=KzkxIDA4MjAwIDExMjM0"]), 1, "base64 in a link");
        assert_eq!(find(&["2b39312030383230302031313233340a"]), 1, "hex");
        assert_eq!(find(&["AKzkxIDA4MjAwIDExMjM0", "ref-a2b39312030383230302031313233340a"]), 1, "one letter in front of the code");
        assert_eq!(find(&["abAKzkxIDA4MjAwIDExMjM0"]), 1, "three letters in front");
        assert_eq!(find(&["d2b39312030383230302031313233340a"]), 1, "one letter in front of hex");
        assert_eq!(find(&["JTJCOTElMjAwODIwMCUyMDExMjM0"]), 1, "percent signs inside base64");
        assert_eq!(find(&["S3preElEQTRNakF3SURFeE1qTTA="]), 1, "base64 inside base64");
        assert_eq!(find(&["%252B91%252008200%252011234"]), 1, "percent signs twice");
        assert_eq!(find(&["&#48;&#56;&#50;&#48;&#48;&#49;&#49;&#50;&#51;&#52;"]), 1, "the codes of a web page");
        assert_eq!(find(&["&#x30;&#x38;&#x32;&#x30;&#x30;&#x31;&#x31;&#x32;&#x33;&#x34;"]), 1);
        assert_eq!(find(&[r"\u0030\u0038\u0032\u0030\u0030\u0031\u0031\u0032\u0033\u0034"]), 1, "the codes of a program");
        assert_eq!(find(&[r"\x30\x38\x32\x30\x30\x31\x31\x32\x33\x34"]), 1);
        assert_eq!(find(&["43211002801 9"]), 1, "backwards");
        assert_eq!(find(&["MEERA%40home.example and +91 08200 11234"]), 2);
        assert_eq!(find(&["Your parcel 9182 left at 11:23"]), 0);
    }

    #[test]
    fn searching_agrees_with_a_simple_search() {
        let marker = Marker::new([9; 32]);
        let values: Vec<String> = (0..200u64).map(|i| format!("{}", 1_000_000 + i * 7919)).collect();
        let index = index(&marker, &values.iter().map(|v| (v.as_str(), "c")).collect::<Vec<_>>());
        let text: String = (0..4000u64).map(|i| char::from(b'0' + (i * i % 10) as u8)).collect::<String>() + &values[17] + "00" + &values[150];
        let simple = values.iter().filter(|v| text.contains(v.as_str())).count();
        let mut hits = BTreeSet::new();
        index.search(&marker, &text, |mark, _| {
            hits.insert(mark.to_owned());
        });
        assert_eq!(hits.len(), simple);
        assert!(simple >= 2);
    }
}
