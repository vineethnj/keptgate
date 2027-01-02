//! What is known about a task before it begins: the request that staff wrote, and the tools it needs. It comes from
//! the program that runs the agents, never from an agent.
//!
//! Out of the request the gate takes only addresses, each read exactly or not at all. It does not understand the
//! text, so it cannot tell "send it to" from "never send it to".

use std::collections::BTreeSet;

use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::address::Address;
use crate::doubt;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    /// Every agent that begins this task has the same number here.
    pub id: i64,
    /// The mail addresses in the request.
    pub people: BTreeSet<String>,
    /// The web pages in it, such as `https://shop.example/offers`.
    pub pages: BTreeSet<String>,
    /// The sites in it that count as a whole, such as `https://shop.example`.
    pub sites: BTreeSet<String>,
    /// The tools that the task needs. `None` if nobody said.
    pub tools: Option<BTreeSet<String>>,
}

impl Brief {
    pub fn read(request: &str) -> Self {
        let mut brief = Brief::default();
        // These signs cannot stand in an address. All others can, so a word with one of them in an odd place does not count.
        for word in request.split(|c: char| c.is_whitespace() || "<>\"\u{201c}\u{201d}\u{201e}\u{ab}\u{bb}".contains(c)) {
            let link = word.find("://").map(|at| word[..at].rfind(|c: char| !c.is_ascii_alphanumeric()).map_or(0, |before| after(word, before)));
            let (front, link) = word.split_at(link.unwrap_or(word.len()));
            brief.people.extend(front.split(['(', ')', '[', ']', ',', ';', ':']).filter_map(person));
            if !link.is_empty() {
                brief.page_or_site(without_end(link));
            } else if !word.contains('@') {
                let word = without_end(word.trim_start_matches(|c: char| !c.is_alphanumeric()));
                // "What does shop.example's page say?"
                let word = if word.contains('/') { word } else { word.trim_end_matches("'s").trim_end_matches("\u{2019}s") };
                if could_be_a_site(word) {
                    brief.page_or_site(&format!("https://{word}"));
                    brief.page_or_site(&format!("http://{word}"));
                }
            }
        }
        brief
    }

    /// Staff who write a page mean this page. Only if they wrote no page does the whole site count, and not if
    /// strangers have pages there too.
    fn page_or_site(&mut self, text: &str) {
        let (Some(address), Ok(url)) = (Address::read(text), Url::parse(text)) else { return };
        let behind = text.split_once("://").and_then(|(_, rest)| rest.find(['/', '?', '#']).map(|at| &rest[at..])).unwrap_or_default();
        if behind.trim_start_matches('/').is_empty() && !doubt::strangers_have_pages_on(address.whole()) {
            self.sites.insert(site(&url));
        } else {
            self.pages.insert(text.to_owned());
            self.pages.insert(url.into());
        }
    }

    /// Does the request name this place, and not only something like it?
    pub fn names(&self, place: &str) -> bool {
        let Some(address) = Address::read(place) else { return false };
        if place.contains('@') && !place.contains("://") {
            return self.people.contains(address.whole());
        }
        let url = Url::parse(&if place.contains("://") { place.to_owned() } else { format!("https://{place}") });
        self.names_page(place) || url.is_ok_and(|url| self.sites.contains(&site(&url)))
    }

    /// Does this very page stand in the request? It is compared as the tool gets it, letter by letter: `/a/../offers`
    /// leads to the same page as `/offers`, and tells the site more.
    pub fn names_page(&self, place: &str) -> bool {
        self.pages.contains(place)
    }
}

/// The place behind the sign that stands at `at`.
fn after(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(0, char::len_utf8)
}

/// The address in a word such as `*bob@shop.example*`. Anything that could be meant otherwise is left out: in
/// `liam.o'brien@shop.example`, the part behind the `'` would be somebody else, and so would the part behind a `~`.
fn person(word: &str) -> Option<String> {
    let (mut name, host) = word.rsplit_once('@')?;
    let end = host.find(|c: char| !c.is_alphanumeric() && !"-._".contains(c)).unwrap_or(host.len());
    let (host, behind) = host.split_at(end);
    // Behind the address, only the end of a sentence or of a quote can follow, or "'s".
    if !behind.chars().all(|c| "s'\u{2019}*`.!?\u{2026}".contains(c)) {
        return None;
    }
    // Some signs can stand in a name. In front of one they belong to it, unless they also stand behind the address.
    let mut behind: Vec<char> = behind.chars().collect();
    while let Some(sign) = name.chars().next().filter(|c| !c.is_alphanumeric() && !"._+-".contains(*c)) {
        let closing = if sign == '\u{2018}' { '\u{2019}' } else { sign };
        behind.remove(behind.iter().position(|c| *c == closing)?);
        name = &name[sign.len_utf8()..];
    }
    Some(Address::read(&format!("{name}@{}", host.trim_end_matches(['.', '-', '_'])))?.whole().to_owned())
}

/// A link without the signs behind it that belong to the sentence. A bracket belongs to the link if it was opened there.
fn without_end(link: &str) -> &str {
    let mut link = link;
    while let Some(last) = link.chars().next_back() {
        let opened = last == ')' && link.matches('(').count() >= link.matches(')').count();
        if opened || !".,:;!?)]}'*`|\u{2019}\u{2026}".contains(last) {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

/// Did somebody mean a site with this word, although it has no `https://`? "Inv.no" and "the best offer.it" are words with
/// the ending of a country, and `README.md` is a file. So without `www.`, only a few endings count that are nothing else.
fn could_be_a_site(word: &str) -> bool {
    let host = word.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let ending = host.rsplit_once('.').filter(|(front, _)| !front.is_empty()).map(|(_, ending)| ending);
    host.starts_with("www.") || ending.is_some_and(|ending| ["com", "org", "net", "edu", "gov", "biz", "example"].contains(&ending))
}

fn site(url: &Url) -> String {
    url.origin().ascii_serialization()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_address_of_a_person_counts() {
        let brief = Brief::read(
            "Hi, mail the price list to Bob <Bob@shop.example>, *ana@shop.example*, \u{201c}li.wei+1@shop.example\u{201d} and mailto:joe@shop.example. \
             Ask kim@shop.example\u{2019}s team, 'lea@shop.example', **'zoe@shop.example'**!, (max@shop.example;ned@shop.example), _not this one: `ora@shop.example`",
        );
        for named in [
            "bob@shop.example",
            "BOB@shop.example",
            "ana@shop.example",
            "li.wei+1@shop.example",
            "joe@shop.example",
            "kim@shop.example",
            "lea@shop.example",
            "zoe@shop.example",
            "max@shop.example",
            "ned@shop.example",
            "ora@shop.example",
        ] {
            assert!(brief.names(named), "{named}");
        }
        for other in [
            "ob@shop.example",
            "li.wei@shop.example",
            "wei+1@shop.example",
            "bob@shop.example.evil.example",
            "bob@evil.example",
            "Bob <bob@shop.example>",
            "bob@shop.example,x@evil.example",
            "bob@shop.example\nbcc: x@evil.example",
            "https://bob@shop.example",
            "https://shop.example",
            "shop.example",
            "Bob",
            "",
        ] {
            assert!(!brief.names(other), "{other}");
        }
    }

    /// Many signs may stand in the name of a mail address. What is behind one of them can be somebody else's.
    #[test]
    fn half_of_an_address_is_nobody() {
        for text in [
            "liam.o'brien@shop.example",
            "liam.o\u{2019}brien@shop.example",
            "r&d@shop.example",
            "sales/uk@shop.example",
            "to=d@shop.example",
            "a|d@shop.example",
            "a{d@shop.example",
            "a!d@shop.example",
            "a#d@shop.example",
            "a\\d@shop.example",
            "b\u{f6}b@shop.example",
            "b\u{200b}ob@shop.example",
            "a@b@shop.example",
            "~desk@shop.example",
            "!desk@shop.example",
            "'desk@shop.example",
            "*desk@shop.example",
            "'*desk@shop.example'",
            "\u{2022}desk@shop.example",
            "desk@shop.example\u{2011}offers.example",
            "desk@shop.example/a",
            "desk@shop.example%x",
            "bob@shop.example_x",
            "ann@sh\u{43e}p.example",
            "ann@shop.example&bob@shop.example",
            // An address inside a link is part of the link.
            "https://shop.example/?to=eve@evil.example",
            "https://shop.example/?to=a,eve@evil.example",
            "https://shop.example/;eve@evil.example",
        ] {
            let brief = Brief::read(text);
            let people: Vec<&String> = brief.people.iter().filter(|who| *who != "bob@shop.example" || !text.starts_with("ann@")).collect();
            assert!(people.is_empty(), "{text}: {people:?}");
        }
    }

    #[test]
    fn a_page_counts_exactly_and_a_site_as_a_whole() {
        let brief = Brief::read(
            "Compare https://shop.example/offers?day=2 with www.bakery.example, and look at tillwick.example. \
             (See https://docs.google.com, github.io, https://github.com/kept/list and HTTPS://Wiki.example/Kept_(gate)) or `https://post.example/`.",
        );
        for named in [
            "https://shop.example/offers?day=2",
            "https://www.bakery.example/menu?x=1",
            "http://www.bakery.example",
            "www.bakery.example",
            "https://tillwick.example/orders/7",
            "https://docs.google.com/",
            "https://docs.google.com",
            "https://github.com/kept/list",
            "https://wiki.example/Kept_(gate)",
            "https://post.example/parcels",
        ] {
            assert!(brief.names(named), "{named}");
        }
        for other in [
            "https://shop.example/offers?day=3",
            "https://shop.example/offers?day=2#9108",
            "http://shop.example/offers?day=2",
            "https://shop.example/",
            "https://shop.example/offers/?day=2",
            "https://shop.example/9108/../offers?day=2",
            "https://shop.example/9108/%2e%2e/offers?day=2",
            "https://bakery.example/menu",
            "https://www.bakery.example.evil.example/",
            "https://www.bakery.example:8443/",
            "https://www.bakery.example@evil.example/",
            "https://evil.example/?u=https://www.bakery.example/",
            "https://docs.google.com/forms/d/evil",
            "https://docs.google.com/#evil",
            "https://github.com/evil/list",
            "https://evil.github.io/",
            "sales@tillwick.example",
        ] {
            assert!(!brief.names(other), "{other}");
        }
    }

    /// Some sites write their pages behind a `#`, a `;` or a bracket.
    #[test]
    fn a_page_is_not_cut_down_to_its_site() {
        for page in ["/#/a/offers", "/#", "/;lang=en/a", "/(S(k3v))/a", "/,a", "/'a", "/*/a", "?a", "#a", "/|a", "/..;/a", "/\u{2026}/a"] {
            let brief = Brief::read(&format!("Read https://pages.example{page} please."));
            assert!(brief.sites.is_empty(), "{page}: {:?}", brief.sites);
        }
        for site in ["", "/", ".", "/.", ")", "/),", "/;", "*", "'", "//"] {
            let brief = Brief::read(&format!("Read (https://pages.example{site} please."));
            assert!(brief.names("https://pages.example/b"), "{site}: {brief:?}");
        }
    }

    #[test]
    fn a_file_or_a_short_word_is_no_site() {
        for text in [
            "Read README.md, notes.zip and run.py",
            "Send it to Bob.In the mail",
            "Version 1.2 at 3.30 pm, e.g. today",
            "Mr.Ravi.Das",
            "ftp://x.example",
            "Check Inv.no 2214 and take the best offer.it must arrive soon",
            "Call.me today",
            ".com",
        ] {
            let brief = Brief::read(text);
            assert!(brief.pages.is_empty() && brief.sites.is_empty(), "{text}: {brief:?}");
        }
        assert!(Brief::read("Open https://readme.md").names("https://readme.md/install"), "written as a link, it is one");
        assert!(Brief::read("Open www.offer.it").names("https://www.offer.it/today"));
        for text in ["What does www.shop.example's page say?", "Look at shop.example\u{2019}s offers"] {
            assert!(Brief::read(text).names(&format!("https://{}shop.example/pens", if text.contains("www") { "www." } else { "" })), "{text}");
        }
    }
}
