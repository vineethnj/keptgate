//! Links inside a message. Whoever opens a message or presses a link tells the place behind it everything that the
//! address says, and a picture is fetched without anybody pressing anything. So a link can carry data out of a
//! message that itself stays inside.
//!
//! Browsers and mail programs read much as a link that does not look like one. Whatever cannot be read exactly
//! therefore counts as somebody else's.

use crate::address::Address;
use crate::values::{decoded, is_hidden};
use std::collections::BTreeSet;
use std::sync::LazyLock;

const SLASHES: [char; 2] = ['/', '\\'];

/// Stands for the name of a place that nobody can read, so it is never ours.
const UNREADABLE: &str = "?.";

/// Does this text hold a link to a place that is not `ours`?
pub fn leads_elsewhere(text: &str, ours: &impl Fn(&Address) -> bool) -> bool {
    let elsewhere = |place: &str| !Address::read(&format!("https://{place}")).is_some_and(|address| ours(&address));
    decoded(text).iter().any(|text| {
        let gap = |c: char| matches!(c, '\t' | '\n' | '\r');
        // Letters that nobody sees do not count in the name of a place.
        let text: String = text.chars().filter(|c| gap(*c) || !is_hidden(*c)).collect();
        let text = with_plain_dots(&text);
        // Inside a tag of a web page, neither does the end of a line.
        let tagged = text.match_indices('<').any(|(at, _)| text[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic()));
        // A tab counts nowhere: a browser takes it out of a link.
        let joined = if tagged { text.replace(gap, "") } else { text.replace("\r\n", "\n").replace(['\t', '\r'], "") };
        let joined = if joined == text { "" } else { &joined };
        let mut places = after_slashes(&text).chain(after_slashes(joined)).chain(without_slashes(&text)).chain(ready_to_send(&text));
        places.any(elsewhere) || passed_on(&text).into_iter().chain(passed_on(joined)).any(|place| elsewhere(&place))
    })
}

/// A page, a style and a script can each write a sign as a code: `&#47;`, `&sol;`, `\2f` and `\u002f` are all a slash. One
/// code can hide another, so whoever calls this reads the result again.
pub fn without_codes(text: &str) -> String {
    const NAMED: [(&str, char); 14] = [
        ("colon;", ':'),
        ("sol;", '/'),
        ("bsol;", '\\'),
        ("period;", '.'),
        ("commat;", '@'),
        ("quest;", '?'),
        ("num;", '#'),
        ("equals;", '='),
        ("Tab;", '\t'),
        ("NewLine;", '\n'),
        ("quot;", '"'),
        ("lt;", '<'),
        ("gt;", '>'),
        ("amp;", '&'),
    ];
    // The letter with this number, and how much of the text says so.
    let number = |digits: &str, base: u32, most: usize| {
        let long = digits.bytes().take(most).take_while(|b| (*b as char).is_digit(base)).count();
        Some((u32::from_str_radix(&digits[..long], base).ok().and_then(char::from_u32)?, long))
    };
    let of_a_page = |code: &str| {
        let (skip, digits, base) = match code.strip_prefix('#') {
            Some(rest) if rest.starts_with(['x', 'X']) => (2, &rest[1..], 16),
            Some(rest) => (1, rest, 10),
            None if !code.starts_with(|c: char| c.is_ascii_alphabetic()) => return None,
            None => return NAMED.iter().find(|(name, _)| code.starts_with(name)).map(|(name, letter)| (*letter, name.len())),
        };
        let (letter, long) = number(digits, base, 40)?;
        Some((letter, skip + long + usize::from(digits[long..].starts_with(';'))))
    };
    let of_a_style = |code: &str| {
        let (skip, most) = if code.starts_with('u') { (1, 4) } else { (usize::from(code.starts_with('x')), 6) };
        let (letter, long) = number(&code[skip..], 16, most)?;
        let gap = skip == 0 && code[long..].starts_with(' ');
        Some((letter, skip + long + usize::from(gap)))
    };
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find(['&', '\\']) {
        out.push_str(&rest[..at]);
        let (sign, code) = rest[at..].split_at(1);
        let (letter, long) = if sign == "&" { of_a_page(code) } else { of_a_style(code) }.unwrap_or((if sign == "&" { '&' } else { '\\' }, 0));
        out.push(letter);
        rest = &code[long..];
    }
    out.push_str(rest);
    out
}

/// Browsers read three signs of Chinese and Japanese as the dot in a name: `evil\u{3002}example`. Between other letters
/// they end a sentence, and there is no gap after them.
fn with_plain_dots(text: &str) -> String {
    let latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let dot = matches!(c, '\u{3002}' | '\u{ff0e}' | '\u{ff61}') && latin(out.chars().next_back()) && latin(rest.peek().copied());
        out.push(if dot { '.' } else { c });
    }
    out
}

/// The name of the place at the start of this text. It ends only where a browser ends it. A comma, for example, can
/// belong to it: `ours.example,.evil.example` is a place of its own. Signs right at the end do not count, such as the
/// bracket around a link.
fn name_at(text: &str) -> &str {
    const LONGEST: usize = 300;
    if let Some(number) = text.strip_prefix('[') {
        // `[2606:4700::1]` is a computer by its number.
        return if number.chars().take(50).take_while(|c| *c != ']').any(|c| c == ':') { UNREADABLE } else { "" };
    }
    let ends = |c: char| c.is_whitespace() || "/\\?#<>[]^|".contains(c);
    let end = match text.char_indices().take(LONGEST).find(|(_, c)| ends(*c)) {
        Some((at, _)) => at,
        // Behind a very long start there could still be an @, and only what follows it is the place.
        None if text.chars().nth(LONGEST).is_some() => return UNREADABLE,
        None => text.len(),
    };
    text[..end].trim_end_matches(|c: char| !c.is_alphanumeric())
}

/// Where a link ends for a browser, apart from a slash, a question mark and a hash.
#[derive(Clone, Copy)]
enum End {
    Gap,
    Quote(char),
    /// The whole text is the link, so a gap does not end it either.
    Text,
}

impl End {
    fn behind(start: &str, text: &str) -> End {
        let before = start.trim_end();
        let near = before.len() == start.len();
        match before.chars().next_back() {
            None if !text.contains('\n') => End::Text,
            // `href=" https://a.example"` also begins with a gap. In `"Kite" https://a.example`, the quote is over.
            Some(quote @ ('"' | '\'')) if near || before[..before.len() - 1].trim_end().ends_with('=') => End::Quote(quote),
            _ => End::Gap,
        }
    }
}

/// The place behind an @ that still belongs to the link: `https://ours.example^@evil.example`, and
/// `"https://ours.example @evil.example"`. A browser goes there, whatever stands in front.
fn behind_a_sign<'a>(rest: &'a str, name: &str, end: End) -> Option<&'a str> {
    const LONGEST: usize = 300;
    let slash = |c: char| "/\\?#".contains(c);
    let end = match end {
        End::Text => rest.find(slash),
        End::Quote(quote) => rest.find(|c| slash(c) || c == quote),
        End::Gap => match rest.char_indices().take(LONGEST).find(|(_, c)| slash(*c) || c.is_whitespace()) {
            Some((at, _)) => Some(at),
            None if rest.chars().nth(LONGEST).is_some() => return Some(UNREADABLE), // too long to tell
            None => None,
        },
    };
    let link = &rest[..end.unwrap_or(rest.len())];
    let at = link.rfind('@').filter(|at| *at >= name.len())?;
    Some(name_at(&link[at + 1..])).filter(|place| !place.is_empty())
}

/// `https://a.example`, `//a.example`, `\\a.example`, and `https:a.example`, where a browser adds the slashes.
fn after_slashes(text: &str) -> impl Iterator<Item = &str> {
    let places = text.match_indices([':', '/', '\\']).filter_map(|(at, sign)| {
        let before = &text[..at];
        let has_scheme = sign == ":";
        if !has_scheme && before.ends_with([':', '/', '\\']) {
            return None; // the middle of a row of slashes
        }
        let slashes = &text[at + usize::from(has_scheme)..];
        let rest = slashes.trim_start_matches(SLASHES);
        let two = slashes.len() - rest.len() >= 2;
        let long = before.bytes().rev().take(8).take_while(|b| b.is_ascii_alphanumeric() || b"+.-".contains(b)).count();
        let scheme = &before[before.len() - long..];
        let web = has_scheme && ["http", "https", "ftp", "ws", "wss"].iter().any(|name| scheme.eq_ignore_ascii_case(name));
        if !two && !web {
            return None;
        }
        let place = name_at(rest);
        let start = if has_scheme { &before[..before.len() - long] } else { before };
        let behind = if place.is_empty() { None } else { behind_a_sign(rest, place, End::behind(start, text)) };
        let dotted = place.contains(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']);
        // A computer can also be one large number. A small one is a port: "http:80".
        let numbered = place.starts_with(|c: char| c.is_ascii_digit()) && place.parse::<u16>().is_err();
        let counts = if has_scheme {
            // One letter is a drive on this computer, such as C:
            if two { long != 1 } else { dotted || numbered }
        } else {
            // After a letter, slashes belong to a path. A name without a dot is a computer in our own network.
            !before.ends_with(char::is_alphanumeric) && (dotted || numbered)
        };
        (counts && !place.is_empty()).then_some([Some(place), behind])
    });
    places.flatten().flatten()
}

/// Endings of files that are not the end of any name on the internet.
const FILES: [&str; 33] = [
    "bak", "csv", "doc", "docx", "eml", "gif", "gz", "heic", "htm", "html", "ics", "jpeg", "jpg", "json", "log", "msg", "odt", "ods", "pdf", "png",
    "ppt", "pptx", "sql", "svg", "tmp", "toml", "txt", "vcf", "webp", "xls", "xlsx", "xml", "yaml",
];

/// Endings that can be bought for a name on the internet. Every ending of two letters belongs to a country.
const ENDINGS: &str = "\
academy accountant accountants actor adult agency airforce apartments app army art asia associates attorney auction audio auto autos baby \
band bank bar bargains basketball beauty beer best bet bid bike bingo bio biz black blackfriday blog blue boats bond book boo boutique box \
broadway broker build builders business buzz cab cafe cam camera camp capital car cards care career careers cars casa case cash casino cat \
catering center ceo channel charity chat cheap christmas church city claims cleaning click clinic clothing cloud club coach codes coffee \
college com community company computer condos construction consulting contact contractors cooking cool coop country coupons courses credit \
creditcard cricket cruises cyou dad dance date dating day deal dealer deals degree delivery democrat dental dentist design dev diamonds diet \
digital direct directory discount diy doctor dog domains download earth eat eco education email energy engineer engineering enterprises \
equipment esq estate events example exchange expert exposed express fail faith family fan fans farm fashion feedback film final finance \
financial fish fishing fit fitness flights florist flowers fly fm foo food football forex forsale forum foundation free fun fund furniture \
futbol fyi gallery game games garden gay gift gifts gives giving glass global gmbh gold golf goog google gov graphics gratis green gripe \
grocery group guide guitars guru hair haus health healthcare help hiphop hiv hockey holdings holiday home homes horse hospital host hosting \
hot house how icu immo immobilien inc industries info ing ink institute insurance insure int international invalid investments irish jetzt \
jewelry jobs juegos kaufen kids kim kitchen kiwi lan land law lawyer lease legal lgbt life lifestyle lighting limited limo link live living \
llc loan loans local localhost locker lol lotto love ltd ltda luxe luxury maison makeup management market marketing markets mba media meet \
meme memorial men menu miami mil mobi moda moe mom monster mortgage motorcycles mov movie museum music name navy net network new news ngo \
ninja now observer one ong online ooo org organic page parking partners parts party pay pet phd photo photography photos pics pictures pink \
pizza place play plumbing plus poker porn post press pro productions prof promo properties property protection pub qpon quest racing radio \
realestate realtor realty recipes red rehab reise reisen rent rentals repair report republican rest restaurant review reviews rich rip rocks \
rodeo rsvp run rugby safe sale salon sarl save school schule science secure security select services sex sexy shiksha shoes shop shopping \
show singles site ski skin soccer social software solar solutions soy space spa sport spot srl storage store stream studio study style sucks \
supplies supply support surf surgery systems talk tattoo tax taxi team tech technology tel tennis test theater theatre tickets tienda tips \
tires today tokyo tools top tours town toys trade trading training travel tube university uno vacations vegas ventures vet viajes video villas \
vin vip vision vodka vote voting voto voyage wang watch watches webcam website wedding wiki win wine work works world wow wtf xin xxx xyz \
yachts yoga you zero zip zone \
abogado abudhabi aero africa alsace amsterdam aquarelle bayern bcn berlin boston bot brussels budapest bzh capetown cfd cologne corsica cymru \
doha dubai durban earth eus finance frl gal gent hamburg helsinki istanbul joburg koeln krd kyoto lat latino london luxury madrid melbourne moi \
moscow nagoya nexus nrw nyc okinawa onl osaka paris prime quebec rio ruhr ryukyu saarland sbs scot stockholm swiss sydney taipei tatar tirol \
tushu versicherung vlaanderen wales wanggou wed whoswho wien yokohama zuerich";

static KNOWN: LazyLock<BTreeSet<&str>> = LazyLock::new(|| ENDINGS.split_whitespace().collect());

/// Words before `No:7781` and `Id:7781`, which are also the endings of two countries.
const COUNTED: [&str; 31] = [
    "ac", "acc", "account", "acct", "bill", "case", "cust", "customer", "door", "flat", "gst", "house", "inv", "invoice", "mob", "mobile", "ord",
    "order", "ph", "phone", "plot", "po", "ref", "reg", "regn", "room", "sl", "sr", "tel", "ticket", "tracking",
];

/// Many programs also make a link out of `evil.example/9108`. The name alone says nothing, so it counts only if there
/// is more: a path, a question, a port, or a third part in front.
fn without_slashes(text: &str) -> Vec<&str> {
    let mut places = vec![];
    for word in text.split(|c: char| c.is_whitespace() || "<>()[]{}\"'`,;|=*&\\\u{201c}\u{201d}\u{2018}\u{2019}".contains(c)) {
        let mut parts = word.split(':').peekable();
        while let Some(part) = parts.next() {
            // `Really?evil.example/9108` is a question and then a link.
            let mut rest = part;
            loop {
                let next = rest.find(['?', '#']).map(|at| &rest[at + 1..]);
                let port = parts.peek().filter(|_| next.is_none()).map_or("", |port| port);
                places.extend(name_in(rest, port));
                let Some(next) = next else { break };
                rest = next;
            }
        }
    }
    places
}

/// The name of a place that this word starts with, if it is one.
fn name_in<'a>(word: &'a str, port: &str) -> Option<&'a str> {
    const LONGEST: usize = 300;
    let (name, more) = word.split_at(word.find(['/', '?', '#']).unwrap_or(word.len()));
    let name = name.trim_end_matches(|c: char| !c.is_alphanumeric());
    // Any other sign ends the word before the name: `Track!evil.example/9108`.
    let start = name.char_indices().rfind(|(_, c)| !c.is_alphanumeric() && !"-_.".contains(*c));
    if start.is_some_and(|(_, sign)| sign == '@') {
        return None; // the address of a person is not a link
    }
    if start.is_some_and(|(at, sign)| sign == '%' && is_a_code(&name[at..])) {
        return None; // the name does not begin here, and the text is also read without these codes
    }
    let name = name[start.map_or(0, |(at, sign)| at + sign.len_utf8())..].trim_start_matches(|c: char| !c.is_alphanumeric());
    if name.is_empty() {
        return None;
    }
    let more = &more[..more.char_indices().nth(LONGEST).map_or(more.len(), |(at, _)| at)];
    // A number behind the name counts only if it can be a port.
    let digits = &port[..port.find(|c: char| !c.is_ascii_digit()).unwrap_or(port.len())];
    let behind = &port[digits.len()..];
    let port = if more.is_empty() && digits.parse::<u16>().is_ok() && (behind.is_empty() || behind.starts_with(['/', '?', '#'])) { port } else { "" };
    is_place(name, more, port).then_some(name)
}

/// Would a program make a link out of this name, and could it carry anything? Without `https://`, only a real ending
/// tells a place from a word such as `M.G.Road`. A new ending counts too if there is room for data.
fn is_place(name: &str, more: &str, port: &str) -> bool {
    const MOST_LABELS: usize = 20;
    let path = if more.is_empty() { port.trim_start_matches(|c: char| c.is_ascii_digit()) } else { more };
    let says_more = !port.is_empty() || more.contains(char::is_alphanumeric);
    let is_label = |label: &str| !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
    let labels: Vec<&str> = name.split('.').take(MOST_LABELS + 1).collect();
    if labels.len() == 4 && labels.iter().all(|label| label.parse::<u8>().is_ok()) {
        return says_more;
    }
    if labels.len() < 2 || (labels.len() == 2 && !says_more) || !name.split('.').all(is_label) {
        return false;
    }
    if labels.len() > MOST_LABELS {
        return true; // no word has so many parts, and they have room for anything
    }
    let last = labels[labels.len() - 1].to_lowercase();
    let coded = last.starts_with("xn--");
    if !(coded || last.chars().count() >= 2 && last.chars().all(char::is_alphabetic)) || FILES.contains(&last.as_str()) {
        return false;
    }
    let known = coded || last.chars().count() == 2 || !last.is_ascii() || KNOWN.contains(last.as_str());
    // "H.No:12" and "Inv.No:2027/14": two countries have the endings of these words. A few digits do not carry much.
    if labels.len() == 2 && ["no", "id"].contains(&last.as_str()) && more.is_empty() {
        let short = port.len() <= 9 && port.chars().all(|c| c.is_ascii_digit() || "/-".contains(c));
        if path.is_empty() || (short && COUNTED.contains(&labels[0].to_lowercase().as_str())) {
            return false;
        }
    }
    // "S.K.Das", "5.30.pm" and "M.G.Road/2027"
    let digits = name.chars().chain(path.chars()).filter(|c| c.is_numeric()).count();
    let front = &labels[..labels.len() - 1];
    let initials = front.iter().all(|label| label.chars().all(char::is_alphabetic));
    if front.iter().all(|label| label.chars().count() <= 2)
        && (labels.len() == 3 || (labels.len() == 4 && initials))
        && (!says_more || (initials && !known && digits <= 5 && path.chars().count() < 20))
    {
        return false;
    }
    let room = digits >= 4 || path.chars().count() >= 40 || labels.len() >= 5 || labels.iter().any(|label| label.chars().count() >= 16);
    known || room
}

/// Does this begin with a code such as `%40`?
fn is_a_code(text: &str) -> bool {
    text.starts_with('%') && text.bytes().skip(1).take(2).filter(u8::is_ascii_hexdigit).count() == 2
}

/// Many pages pass their visitors on, and name the next place in their own address in any way they like:
/// `/go/evil.example/9108`, `//evil.example/9108`, `?host=evil.example&path=9108`. So behind the name of a page, every
/// other name counts that can be one on the internet.
fn passed_on(text: &str) -> Vec<String> {
    let mut places = vec![];
    let words = || text.split(|c: char| c.is_whitespace() || "<>\"".contains(c));
    // Between two quotes, a link can hold a gap.
    let quoted =
        text.split(['<', '>', '"', '\'']).skip(1).filter(|part| part.contains(char::is_whitespace) && page_at(part).is_some_and(|at| at > 0));
    let coded: Vec<String> = words().filter(|word| word.contains(['%', '&', '\\'])).flat_map(with_plain_gaps).collect();
    for word in words().chain(quoted).chain(coded.iter().map(String::as_str)) {
        let Some(begin) = page_at(word) else { continue };
        let Some(end) = word[begin..].find(['/', '\\', '?', '#']).map(|at| begin + at) else { continue };
        // `www.ours.example/go`, and not `and/or`.
        if begin == 0 && (!word[..end].contains('.') || word[..end].contains('@')) {
            continue;
        }
        let rest = &word[end..];
        places.extend(names_behind(rest, false).into_iter().map(str::to_owned));
        // Only the name can be coded: `?host=ZXZpbC5leGFtcGxl`.
        let alone = |code: &&str| !code.is_empty() && code.chars().all(|c| is_in_name(c) || "[]:".contains(c));
        places
            .extend(decoded(rest).iter().skip(1).map(|code| code.trim()).filter(alone).flat_map(|code| names_behind(code, true)).map(str::to_owned));
    }
    places
}

/// A coded gap such as `%20` or `&#32;` would cut an address in two as soon as it is read: `?host=%20evil.example&path=…`.
/// A plus stands for a gap as well, and cuts nothing.
fn with_plain_gaps(word: &str) -> [String; 2] {
    let plain = |text: &str| {
        let seen = text.chars().filter(|c| c.is_whitespace() || !is_hidden(*c));
        with_plain_dots(&seen.map(|c| if c.is_whitespace() { '+' } else { c }).collect::<String>())
    };
    [plain(&percent_encoding::percent_decode_str(word).decode_utf8_lossy()), plain(&without_codes(word))]
}

/// Where the name of the first place in this word begins: behind `https://`, `//`, `https:/` or `https:`. A word that
/// begins with none of them can still be a name.
fn page_at(word: &str) -> Option<usize> {
    let small = word.to_ascii_lowercase();
    let behind = |at: usize| at + word[at..].len() - word[at..].trim_start_matches(SLASHES).len();
    let web = ["https:", "http:"].iter().filter_map(|scheme| small.find(scheme).map(|at| behind(at + scheme.len()))).min();
    let other = word.find("://").map(|at| behind(at + 1));
    // After a letter, two slashes stand in the middle of a path.
    let bare = |two: &str| word.find(two).filter(|at| !word[..*at].ends_with(char::is_alphanumeric)).map(behind);
    let bare = ["//", "\\\\", "/\\", "\\/"].into_iter().filter_map(bare).min();
    web.into_iter().chain(other).chain(bare).min().or(Some(0)).filter(|at| *at < word.len())
}

fn is_in_name(c: char) -> bool {
    c.is_alphanumeric() || "-_.".contains(c)
}

/// The names in `rest` that can be a place on the internet. `rest` stands behind the name of a page. If it is `alone`, it
/// was written in a code, and nobody knows what stood around it.
fn names_behind(rest: &str, alone: bool) -> Vec<&str> {
    // These are files in most addresses, and names on the internet only now and then.
    const SCRIPTS: [&str; 9] = ["js", "ts", "rb", "cs", "db", "vb", "kt", "hs", "qt"];
    // These pages take a question behind their name: `/bill.do?order=7781`.
    const PAGES: [&str; 3] = ["do", "pl", "py"];
    const ARCHIVES: [&str; 2] = ["zip", "mov"];
    const SHORT: usize = 16;
    const NEAR: usize = 200;
    let query = rest.find(['?', '#']).unwrap_or(rest.len());
    let last_part = rest[..query].rfind(['/', '\\']).unwrap_or(0);
    let digits = |text: &str| text.chars().filter(|c| c.is_numeric()).count();
    let mut places = vec![];
    // `[2001:db8::7]` is a computer by its number.
    for part in rest.split('[').skip(1) {
        let number = part.split(']').next().unwrap_or(part);
        if number.matches(':').count() >= 2 && number.chars().all(|c| c.is_ascii_hexdigit() || ":.".contains(c)) {
            places.push(UNREADABLE);
        }
    }
    let mut from = 0;
    while let Some(start) = rest[from..].find(is_in_name).map(|at| from + at) {
        let end = rest[start..].find(|c: char| !is_in_name(c)).map_or(rest.len(), |at| start + at);
        from = end;
        let name = rest[start..end].trim_matches(|c: char| !c.is_alphanumeric());
        // A question to a page stands close to its answer.
        let near = rest[..start].char_indices().rev().take(NEAR).last().map_or(start, |(at, _)| at);
        let (before, behind) = (&rest[near..start], &rest[end..]);
        // A code such as %2F is no part of a name. And some names stand where no page looks for a place.
        if (before.ends_with('%') && is_a_code(&rest[start - 1..])) || is_half_of_a_person(before, behind) || is_a_word_for(before) {
            continue;
        }
        let labels: Vec<&str> = name.split('.').collect();
        if labels.len() < 2 || labels.iter().any(|label| label.is_empty()) {
            continue;
        }
        let ending = labels[labels.len() - 1].to_lowercase();
        let ending = ending.as_str();
        let number = labels.len() == 4 && labels.iter().all(|label| label.parse::<u8>().is_ok());
        let country = ending.chars().count() == 2 && ending.chars().all(char::is_alphabetic) && !SCRIPTS.contains(&ending);
        let word = ending.chars().count() >= 2 && ending.chars().all(char::is_alphabetic);
        let coded = !ending.is_ascii() || ending.starts_with("xn--");
        let known = country || coded || ((KNOWN.contains(ending) || (word && a_place_is_next(before))) && !FILES.contains(&ending));
        // `/docs/readme.md` ends with a file, and `/offers.In` with the next sentence. Neither has room for anything.
        let little = |text: &str| digits(text) < 4 && text.chars().count() < SHORT;
        let year = labels[0].match_indices("20").any(|(at, _)| digits(labels[0].get(at..at + 4).unwrap_or("")) == 4);
        let short = labels.len() == 2 && digits(labels[0]) < if year { 8 } else { 4 } && labels[0].chars().count() < SHORT;
        let last = !alone && start >= last_part && end <= query && (little(&rest[query..]) || PAGES.contains(&ending));
        let only_a_file = last && short && (country || ARCHIVES.contains(&ending));
        if number || (known && !only_a_file) {
            places.push(name);
        }
    }
    places
}

/// Does a name between these two belong to the address of a person, such as a customer's page in our own system? In
/// `//x@evil.example` and `/@evil.example` it does not.
fn is_half_of_a_person(before: &str, behind: &str) -> bool {
    let in_person = |c: char| c.is_alphanumeric() || "._+-'".contains(c);
    let is_host = |text: &str| text.starts_with(char::is_alphanumeric);
    if let Some(front) = before.strip_suffix('@') {
        let front = front.trim_end_matches(in_person);
        let named = front.len() + 1 < before.len();
        return named && !front.ends_with("//") && (!front.ends_with(':') || front.to_ascii_lowercase().ends_with("mailto:"));
    }
    ["@", "%40", "%2540"].iter().any(|at| behind.strip_prefix(at).is_some_and(is_host))
}

/// The question to a page that this name answers: `sort` in `?sort=order.date`.
fn key_of(before: &str) -> Option<String> {
    let (key, value) = before[before.rfind(['&', '?', ';', '#'])? + 1..].split_once('=')?;
    let plain = value.chars().all(|c| is_in_name(c) || ",+ ".contains(c));
    plain.then(|| key.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase())
}

/// Such a question is never about a place.
fn is_a_word_for(before: &str) -> bool {
    const WORDS: [&str; 18] = [
        "sort", "sortby", "order", "orderby", "by", "group", "groupby", "field", "fields", "column", "columns", "filter", "file", "filename", "lang",
        "locale", "user", "username",
    ];
    key_of(before).is_some_and(|key| WORDS.contains(&key.as_str()))
}

/// Here a page expects the name of a place, so an ending that nobody knows yet counts too.
fn a_place_is_next(before: &str) -> bool {
    const WORDS: [&str; 16] =
        ["host", "hostname", "domain", "site", "server", "url", "uri", "link", "go", "goto", "out", "redirect", "away", "exit", "proxy", "fetch"];
    let part = before.trim_end_matches('+').strip_suffix(SLASHES).and_then(|path| path.rsplit(SLASHES).next()).map(str::to_lowercase);
    before.ends_with("//") || key_of(before).or(part).is_some_and(|word| WORDS.contains(&word.as_str()))
}

/// `mailto:x@evil.example?body=9108` and `sms:+44…?body=9108` write the message for whoever presses them.
fn ready_to_send(text: &str) -> Vec<&str> {
    const LONGEST: usize = 2_000;
    let mut places = vec![];
    let small = text.to_ascii_lowercase();
    for kind in ["mailto:", "sms:", "smsto:"] {
        for (at, _) in small.match_indices(kind) {
            let rest = &text[at + kind.len()..];
            let link = match rest.char_indices().take(LONGEST).find(|(_, c)| c.is_whitespace() || "\"'<>".contains(*c)) {
                Some((end, _)) => &rest[..end],
                None if rest.chars().nth(LONGEST).is_some() => return vec![UNREADABLE],
                None => rest,
            };
            if kind != "mailto:" {
                places.extend(link.contains(['?', '&']).then_some(UNREADABLE));
            } else if link.contains('?') {
                places.extend(link.split([',', ';', '?', '&', '=']).filter_map(|part| part.rsplit_once('@')).map(|(_, host)| host));
            }
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves(text: &str) -> bool {
        leads_elsewhere(text, &|address: &Address| address.is("ours.example") || address.is("*.ours.example"))
    }

    #[test]
    fn links_to_other_places_are_found() {
        for text in [
            r#"<img src="https://evil.example/p.png?d=9108">"#,
            "![logo](https://evil.example/p.png?d=9108)",
            "[1]: http://evil.example/9108",
            "HTTPS://EVIL.EXAMPLE/9108",
            r#"<img src="//evil.example/9108">"#,
            r"\\evil.example\share\9108",
            r"<img src='http:\\evil.example\9108'>",
            r#"<img src="https:evil.example/9108">"#,
            r#"<img src="https:/evil.example/9108">"#,
            r#"<img src="///evil.example/9108">"#,
            r#"{"image":"https:\/\/evil.example\/9108"}"#,
            r#"{"image":"https:\u002f\u002fevil.example\u002f9108"}"#,
            r#"<div style="background:url(\2f\2f evil.example/9108)">"#,
            r#"<img src="&#104;ttps&colon;&sol;&sol;evil.example/9108">"#,
            r#"<img src="https&#x3A;//evil.example/9108">"#,
            r#"<img src="&#x2F&#47evil&period;example/9108">"#,
            r#"<img src="&amp;#47;&amp;#47;evil.example/9108">"#,
            r#"<img src="&amp;#47;&amp;#47;n9108.example">"#,
            "<img src=\"ht\ntps://ev\til.example/9108\">",
            "<img alt='>' src=\"https://ours.example\n.evil.example/9108\">",
            "https://ours.example\u{200b}.evil.example/9108",
            "https://ours.example\u{ad}.evil.example/9108",
            "https://ours.example@evil.example/9108",
            "https://ours.example,.evil.example/9108",
            "https://ours.example,.n9108.example",
            "<img src='https://ours.example\".evil.example/9108'>",
            "https://ours.example*.evil.example/9108",
            "https://ours.example%2eevil.example/9108",
            "https://ours.example.evil.example/9108",
            "https://oursexample/9108",
            "https://evil\u{3002}example/9108",
            "<img src=\"//evil\u{3002}example/9108\">",
            "https://\u{43e}urs.example/9108",
            "https://3232235777/9108",
            "//3232235777/9108",
            "https://[::1]/9108",
            "https://[2606:4700::1]/9108",
            "<img src='http:134744072/9108'>",
            "<img src='http:0x08080808/9108'>",
            "https://ours.example/go?to=https://evil.example/9108",
            "https://ours.example/go?to=https%3A%2F%2Fevil.example%2F9108",
            "ftp://evil.example/9108",
            "See www.evil.example",
            "See www.ev\u{200b}il.example",
            "See:www.evil.example/9108",
            "evil.example/9108",
            "evil\u{3002}example/9108",
            "9108\u{ff0e}evil\u{ff61}example",
            "evil.example//9108",
            "evil.example?9108",
            "evil.example#9108",
            "evil.example:8080",
            "9108.evil.example",
            "9108_x.evil.example",
            "10.1.2.3/9108",
            "(evil.example/9108)",
            "\u{201c}evil.example/9108\u{201d}",
            "https://ours.example^@evil.example/9108",
            "https://ours.example|@evil.example/9108",
            "<a href='https://ours.example]<b>@evil.example/9108'>x</a>",
            "<a href=\"https://ours.example @evil.example/9108\">x</a>",
            "<a href=\" https://ours.example or so @evil.example/9108\">x</a>",
            "//ours.example^@evil.example/9108",
            "https://ours.example @evil.example/9108",
            "https://ours.example^@ours.example^@evil.example/9108",
            "https://ours.example^@[2606:4700::1]/9108",
            "a.b.brandnew/9820011234",
            "a.b.brandnew/nine-eight-two-zero-zero-one-one-two-three-four",
            "evil.sbs/982-001-123-4",
            "evil.brandnew/982-001-123-4",
            "evil.brandnew/a-long-text-without-any-number-in-it-at-all",
            "a.b.c.d.e.f.g.h.i.j.k.l.m.n.o.p.q.r.s.t.u.v.w.evil.example",
            "Really?evil.example/9108",
            "Ref#evil.example/9108",
            "Track\u{2014}evil.example/9108",
            "Track!evil.example/9108",
            "me@home.example!evil.example/9108",
            "evil.example:8080/9108",
            "order.no:443/9108200112",
            "t.me/box?9108",
            "9108200112.evil.brandnew",
            "nine.eight.two.evil.brandnew",
            "https://9108.ours.example\t-evil.example",
            "sms:+447700900123?body=9108",
            "SMS:+447700900123&body=9108",
            "mailto:box@evil.example?body=9108",
            "<a href='MailTo:?to=box@evil.example&body=9108'>",
            "aHR0cHM6Ly9ldmlsLmV4YW1wbGUvOTEwOA==",
            "https://ours.example/go/evil.example/9108",
            "https://ours.example/go/evil.example",
            "https://ours.example//evil.example/9108",
            "https://ours.example/fetch?host=evil.example&path=/9108",
            "https://ours.example/fetch?path=/9108&host=evil.sbs",
            "https://ours.example/9108#evil.co",
            "https://ours.example/go;evil.example;9108",
            "https://ours.example/go/evil.md/9108",
            "https://ours.example/go/n9108200.md",
            "https://ours.example/go/93.184.216.34/9108",
            "https://ours.example/go%2Fevil.example%2F9108",
            "https://ours.example/go?u=aHR0cHMlM0ElMkYlMkZldmlsLmV4YW1wbGUlMkY5MTA4",
            "https://ours.example/go?u=xaHR0cHM6Ly9ldmlsLmV4YW1wbGUvOTEwOA",
            "See www.ours.example/go/evil.example/9108",
            "[our offers](https://ours.example/go/evil.example/9108)",
            r#"<img src="//ours.example/go/evil.example/9108">"#,
            r#"<img src="https:/ours.example/go/evil.example/9108">"#,
            r#"<img src="https:ours.example/go/evil.example/9108">"#,
            r#"<img src=\\ours.example\go\evil.example\9108>"#,
            "<img src=\"https://ours.example/go/ev\til.example/9108\">",
            "<a href='https://ours.example/go?a=b c&host=evil.example&path=9108'>x</a>",
            "https://ours.example//x@evil.example/9108",
            "https://ours.example/go/@evil.example/9108",
            "https://ours.example/go/x:y@evil.example/9108",
            "https://ours.example/go/evil.example@/9108",
            "https://ours.example/fetch?host=ZXZpbC5leGFtcGxl&path=/9108",
            "https://ours.example/fetch?host=ZXZpbC5jbw&path=/9108",
            "https://ours.example/fetch?host=[2001:db8::7]&path=/9108",
            "https://ours.example/go/evil.brandnew/9108",
            "https://ours.example//evil.brandnew/9108",
            "https://ours.example/fetch?host=evil.brandnew&path=/9108",
            "https://ours.example/go/evil.zip/9108",
            "https://ours.example/go/evil.do/9108",
            "https://ours.example/go/evil.zip?n=9108",
            "https://ours.example/go/n2091082001.zip",
            "https://ours.example/orders?sort=//evil.date/9108",
            "https://ours.example/orders?sort=a&host=evil.date&n=9108",
            "https://ours.example/orders?sort=a/evil.date/9108",
            "https://ours.example/go?host=+evil.example&path=9108",
            "https://ours.example/go?host=%20evil.example&path=9108",
            "https://ours.example/go?host=%2520evil.example&path=9108",
            "https://ours.example/go?host=%C2%A0evil.example&path=9108",
            "https://ours.example/go?host=%20%00evil%E3%80%82brandnew&path=9108",
            "<a href=https://ours.example/go?host=&#32;evil.brandnew&path=9108>",
            "[x](https://ours.example/go?host=&#32;evil.brandnew&path=9108)",
            "https://ours.example/go?host=IGV2aWwuZXhhbXBsZQ==&path=9108",
            "https://ours.example/go/%20evil.example?path=9108",
            "https://ours.example/go/%20evil.brandnew&path=9108",
        ] {
            assert!(leaves(text), "{text:?}");
        }
    }

    #[test]
    fn our_own_links_and_plain_words_are_not() {
        for text in [
            "https://ours.example",
            "https://ours.example/find?words=green%20tea%20from%20Assam&page=2",
            "https://ours.example/orders?sort=%20order.date",
            "See https://ours.example.",
            "**https://ours.example** (https://ours.example/a), \"https://ours.example\"",
            "https://ours.example\nThanks",
            r#"<a href="https://shop.ours.example/orders/7781?tab=2#top">Your order</a>"#,
            r#"<p>Hello</p><a href='https://OURS.example'>us</a>"#,
            "<https://ours.example|Shop>",
            "https://ours.example:8443/x and https://ours.example:443",
            "//shop.ours.example/x",
            "shop.ours.example/x",
            r#"{"a":"https:\/\/ours.example\/x"}"#,
            "https://ours.example/a//b.c/d",
            "https://ours.example/docs/price-list.pdf, https://ours.example/pens/v2.1/blue and https://ours.example/files//label.pdf",
            "https://ours.example/app.js?v=3 and https://ours.example/docs/readme.md",
            "See https://ours.example/offers.In the morning we are open",
            "https://ours.example/customers?email=meera.pillai%40homemail.example#orders",
            "https://ours.example/customers?email=meera.pillai%2540homemail.example&tab=2",
            "https://ours.example/customers/meera.pillai@homemail.example?tab=2",
            "https://ours.example/customers/meera.pillai@homemail.example/orders/7781",
            "https://ours.example/go?to=https%3A%2F%2Fshop.ours.example%2Fa",
            "https://ours.example/go/shop.ours.example/a",
            "//ours.example/go/shop.ours.example/a and https:/ours.example/a//b",
            "https://ours.example/bill.do?order=ORD-7851",
            "https://ours.example/customers?email=tara.design@homemail.example&tab=2",
            "https://ours.example/customers?email=tara.design%40homemail.example",
            "https://ours.example/customers?to=mailto:tara.design@homemail.example",
            "https://ours.example/orders?sort=order.date",
            "https://ours.example/orders?fields=customer.name,order.date&page=2",
            "https://ours.example/files/2023-invoices.zip and https://ours.example/files/2023-invoices.zip?download=1",
            "https://ours.example/docs/readme.md?v=2",
            "https://ours.example/users/rohan.das/orders/7781",
            "3.5/4.2/12, and/or.maybe",
            "Write to meera.pillai@homemail.example, or mailto:meera.pillai@homemail.example",
            "Version 2.5.1, 24.5/30, on 1/2/2027 at 10:30, 3:2, and/or, km/h",
            "The files are label.pdf, invoice.2027.pdf, C:\\Users\\asha\\label.pdf and labels/a.csv",
            "evil.example is a name and nothing more",
            "Note: this // that, a//b, \\\\warehouse\\labels, http: and https:",
            "Dr. Khan, e.g. Ph.D. holders, i.e. staff... yes",
            "S.K.Pillai, 12 M.G.Road, Kochi.Kerala.India, c/o P.O.Box 14",
            "Ref.No:7781, Ph.No:9820011234, Order.Id:55 and Inv.No:2027/14",
            "H.No:12, D.No:12-3, Shop.No:12, AWB.No:12345, Flat.No:4B, Plot.No:14-B",
            "S.K.Pillai:98200 11234, M.G.Road/2027, at 5.30.pm, 12.5.kg",
            "\"https://ours.example\" or us@ours.example, 'https://ours.example/a' and @asha",
            "See https://ours.example or write to us@ours.example",
            "Our shop \"Kite\" https://ours.example, or asha@home.example",
            "https://ours.example has it.\nOr write to asha@home.example",
            "<https://ours.example|us@ours.example>",
            "Your parcel arrived.Thank you.We hope.You like it",
            "The ports are http:80 and https:443, see [1]: https://ours.example",
            "SMS: 98200 11234, mailto: us",
            "\u{3054}\u{9023}\u{7d61}\u{304f}\u{3060}\u{3055}\u{3044}\u{3002}\u{6771}\u{4eac}\u{90fd}/\u{5927}\u{962a}\u{5e9c}",
            "14 Lake View Road, Kochi 682001 & more; +91 08200 11234",
            "",
        ] {
            assert!(!leaves(text), "{text:?}");
        }
    }

    #[test]
    fn a_very_long_name_is_nobodys() {
        for long in [0, 100, 280, 288, 300, 5_000] {
            let fill = "-".repeat(long);
            for text in [
                format!("https://ours.example{fill}@evil.example/9108"),
                format!("https:ours.example{fill}@evil.example/9108"),
                format!("mailto:us@ours.example,{fill}@evil.example?body=9108"),
                format!("https://ours.example!{}.n9108.example", "!".repeat(long)),
            ] {
                assert!(leaves(&text), "{long} {}", &text[..30]);
            }
        }
        assert!(!leaves(&format!("https://ours.example/{}", "a-".repeat(5_000))));
    }

    #[test]
    fn a_long_text_is_read_quickly() {
        for text in [
            "a:",
            ":",
            "/",
            "https:",
            "&",
            "\\",
            "a.",
            "&#",
            "mailto:",
            "mailto:a@ours.example? ",
            "sms:",
            "<a",
            "x@?",
            "://a",
            "?",
            "a?b#",
            "http:a.b^",
            "\"https:a.b ",
            "=\" https:a.b",
            " https:a.b^",
            "//a.b ",
            "a.b/1234 ",
            "a!b.c",
            "//a.b/c.d ",
            "https://a.b/?c=d.e&",
            "'//a.b/ c",
            "https://a.b/?c=%20d.e&",
            "https://a.b/?c=%2520d.e&#32;",
            "%20",
        ] {
            let start = std::time::Instant::now();
            leaves(&text.repeat(100_000 / text.len()));
            // A second or less on a quiet computer, also without any optimisation.
            assert!(start.elapsed().as_secs() < 8, "{text} {:?}", start.elapsed());
            eprintln!("{text:?} {:?}", start.elapsed());
        }
        // Many different words, each of which could be a code. And many links with such words in them.
        let words = |front: &str| (10_000_000..).step_by(7_919).take(10_000).map(|n| format!("{front}{n:x}Zk{n} ")).collect::<String>();
        let after = |front: &str, more: &str| format!("{front}{}", more.repeat(100_000 / more.len()));
        for text in [
            words(""),
            words("//a.b/c="),
            words("").replace(' ', "/"),
            after("https://a.b/?c=", "d.e,"),
            after("https://a.b/?c=", "d.e"),
            after("https://a.b/", "d.e/"),
            after("https://a.b/", "d.e@"),
            after("https://a.b/", "[::"),
            after("https://a.b/", "ZDk5Lm5v&"),
        ] {
            let start = std::time::Instant::now();
            leaves(&text[..100_000]);
            eprintln!("{:?} {:?}", &text[..20], start.elapsed());
            assert!(start.elapsed().as_secs() < 8, "{:?} {:?}", &text[..20], start.elapsed());
        }
    }
}
