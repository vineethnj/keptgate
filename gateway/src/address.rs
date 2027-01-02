//! Where a message goes. An address is read exactly or not at all, because a gate that guesses what was
//! meant and a mail program that guesses differently would send the message to two places.

use std::collections::BTreeSet;

use crate::values::{is_hidden, plain};

/// One email address or web host.
pub struct Address {
    whole: String,
    host: String,
}

fn host_ok(host: &str) -> bool {
    !host.is_empty() && !host.starts_with(['.', '-']) && !host.ends_with('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
}

impl Address {
    /// Reads exactly one address. Lists, line breaks, display names and odd characters are refused.
    pub fn read(text: &str) -> Option<Self> {
        if !text.bytes().all(|b| b.is_ascii_graphic()) || text.contains('\\') {
            return None;
        }
        if text.contains("://") {
            let url = reqwest::Url::parse(text).ok()?;
            let host = url.host_str()?.to_ascii_lowercase();
            // https://bank.example@evil.example goes to evil.example, and other programs read some odd
            // links differently. So the text itself must show the host, straight after the slashes.
            let shown = text.split_once("://")?.1.split(['/', '?', '#']).next()?.to_ascii_lowercase();
            let shown = shown.strip_suffix(&format!(":{}", url.port_or_known_default()?)).unwrap_or(&shown);
            let clean = matches!(url.scheme(), "https" | "http") && shown == host && host_ok(&host);
            return clean.then(|| Address { whole: host.clone(), host });
        }
        let (name, host) = text.split_once('@').unwrap_or(("", text));
        let host = host.to_ascii_lowercase();
        let name_ok = name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b)) && name.is_empty() != text.contains('@');
        (name_ok && host_ok(&host)).then(|| Address { whole: text.to_ascii_lowercase(), host })
    }

    /// The mail address, or the place that a web address leads to, in small letters.
    pub fn whole(&self) -> &str {
        &self.whole
    }

    /// Is this address on a list? An entry is a full address, a domain, or `*.domain`.
    pub fn is(&self, entry: &str) -> bool {
        let entry = entry.trim().to_ascii_lowercase();
        match entry.strip_prefix("*.") {
            Some(parent) => self.host.strip_suffix(parent).is_some_and(|rest| rest.ends_with('.')),
            None if entry.contains('@') => self.whole == entry,
            None => self.host == entry,
        }
    }
}

/// The form in which a customer's own address or phone number is compared. A moved dot or @ can make
/// it somebody else's, so nothing is left out of an address.
pub fn contact(text: &str) -> Option<String> {
    let text = text.trim();
    if text.contains('@') {
        return Address::read(text).map(|a| a.whole);
    }
    let phone = text.chars().all(|c| c.is_ascii_digit() || "+-(). ".contains(c));
    let digits = plain(text);
    (phone && (7..=15).contains(&digits.len())).then_some(digits)
}

/// The one address of whoever wrote something: `bob@shop.example` or `Bob <bob@shop.example>`.
pub fn writer(text: &str) -> Option<Address> {
    let text = text.trim();
    let address = match text.split_once('<') {
        None => text,
        // A name that looks like an address says that somebody else wrote it.
        Some((name, _)) if name.contains('@') || name.chars().any(is_hidden) => return None,
        Some((_, rest)) => rest.strip_suffix('>')?,
    };
    Address::read(address).filter(|a| a.whole.contains('@'))
}

/// Does a program write under this address, such as the form on a web page? Then many people can be behind it.
pub fn is_a_program(address: &Address) -> bool {
    const TOGETHER: [&str; 4] = ["noreply", "donotreply", "notreply", "contactform"];
    const PARTS: [&str; 8] = ["notification", "notify", "mailer", "daemon", "postmaster", "bounce", "webform", "automated"];
    const WHOLE: [&str; 11] = ["form", "forms", "formular", "alerts", "alert", "bot", "robot", "system", "updates", "news", "newsletter"];
    let (name, _) = address.whole.split_once('@').unwrap_or_default();
    let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphabetic()).collect();
    // `no-reply` is one word in two parts, and `rob.otto` is no robot.
    let together = words.concat();
    TOGETHER.iter().any(|one| together.contains(one)) || words.iter().any(|word| WHOLE.contains(word) || PARTS.iter().any(|part| word.contains(part)))
}

/// Every email address in a text, with the name of the place also in the form that computers use for letters
/// outside the alphabet.
pub fn people(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for word in text.split(|c: char| c.is_whitespace() || ",;:<>()[]{}\"'|=&/?".contains(c)) {
        let Some((name, host)) = word.rsplit_once('@').filter(|(name, host)| !name.is_empty() && !host.is_empty()) else { continue };
        let host = host.trim_end_matches(|c: char| !c.is_alphanumeric());
        found.insert(format!("{name}@{host}"));
        if !host.is_ascii()
            && let Some(plain) = reqwest::Url::parse(&format!("https://{host}")).ok().as_ref().and_then(|url| url.host_str())
        {
            found.insert(format!("{name}@{plain}"));
        }
    }
    found
}

/// Addresses written after a line break in the style of an email header, or of a guest in a calendar file.
/// A program that does not clean the subject or the title would send a copy there, so they count as
/// destinations.
pub fn hidden_copies(text: &str) -> Vec<String> {
    let mut lines = text.split(|c: char| (is_hidden(c) && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}'));
    lines.next();
    let lines: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    // A line that starts with a gap goes on with the line before it.
    let mut joined: Vec<String> = vec![];
    for line in &lines {
        match (line.strip_prefix([' ', '\t']), joined.last_mut()) {
            (Some(rest), Some(before)) => before.push_str(rest),
            _ => joined.push((*line).to_owned()),
        }
    }
    let found: BTreeSet<&str> = lines.into_iter().chain(joined.iter().map(String::as_str)).flat_map(copies_in).collect();
    found.into_iter().map(str::to_owned).collect()
}

fn copies_in(line: &str) -> Vec<&str> {
    let Some((name, rest)) = line.split_once([':', ';']) else { return vec![] };
    let name = name.trim().to_ascii_lowercase();
    if !matches!(name.strip_prefix("resent-").unwrap_or(&name), "to" | "cc" | "bcc" | "reply-to" | "attendee") {
        return vec![];
    }
    rest.split(|c: char| c.is_whitespace() || ",;:<>\"()".contains(c)).filter(|word| word.contains('@')).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn one_address_is_read_exactly() {
        let is = |text: &str, entry: &str| Address::read(text).is_some_and(|a| a.is(entry));
        assert!(is("Finance@Meridian.example", "meridian.example"));
        assert!(is("finance@meridian.example", "finance@meridian.example"));
        assert!(is("https://files.meridian.example/up?x=1", "*.meridian.example"));
        assert!(is("https://Files.meridian.example:443/up", "files.meridian.example"));
        for trick in [
            "finance@meridian.example.evil.example",
            "finance@evilmeridian.example",
            "finance@meridian.example, x@evil.example",
            "finance@meridian.example\nbcc: x@evil.example",
            "x@evil.example <finance@meridian.example>",
            "\"finance@meridian.example\"@evil.example",
            "https://meridian.example@evil.example/",
            "https://evil.example/?to=meridian.example",
            "https://evil.example#@meridian.example",
            "https://meridian.example\\@evil.example/",
            "https:\\\\meridian.example",
            "https://meridian.example:80:80/",
            "https:///meridian.example",
            " finance@meridian.example",
            "finance@m\u{435}ridian.example",
            "@meridian.example",
            "meridian.example/../evil",
            "",
        ] {
            assert!(!is(trick, "meridian.example") && !is(trick, "*.example.example"), "{trick}");
        }
        assert!(!is("x@meridian.example", "*.meridian.example"), "the wildcard is for subdomains only");
    }

    #[test]
    fn whoever_wrote_something_has_one_address() {
        let of = |text: &str| writer(text).map(|a| a.whole().to_owned());
        for text in ["bob@shop.example", " Bob@Shop.example ", "Bob <bob@shop.example>", "\"Bob, Sales\" <bob@shop.example>", "<bob@shop.example>"] {
            assert_eq!(of(text).as_deref(), Some("bob@shop.example"), "{text}");
        }
        for text in [
            "",
            "Bob",
            "shop.example",
            "https://shop.example",
            "ana@shop.example <bob@shop.example>",
            "Bob <bob@shop.example> <x@evil.example>",
            "Bob <bob@shop.example>, x@evil.example",
            "bob@shop.example, x@evil.example",
            "bob@shop.example x@evil.example",
            "Bob <bob@shop.example",
            "Bob\r\nCc: x <bob@shop.example>",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
    }

    #[test]
    fn a_program_is_not_one_person() {
        let is = |name: &str| is_a_program(&Address::read(&format!("{name}@shop.example")).unwrap());
        for name in
            ["no-reply", "noreply2", "do.not.reply", "orders-noreply", "form", "web-form", "contact.form", "MAILER-DAEMON", "bounces+12", "robot"]
        {
            assert!(is(name), "{name}");
        }
        for name in ["rob.otto", "bob", "meera.pillai", "informa", "norma.reply", "sally-stem", "abbot", "platform"] {
            assert!(!is(name), "{name}");
        }
    }

    #[test]
    fn a_contact_is_compared_exactly() {
        let file = contact("Meera.Pillai@homemail.example").unwrap();
        assert_eq!(contact("meera.pillai@HOMEMAIL.example").unwrap(), file);
        for other in
            ["meera@pillaihomemail.example", "meerapillai@homemail.example", "Meera <pillai@homemail.example>", "meera, pillai@homemail.example", ""]
        {
            assert_ne!(contact(other), Some(file.clone()), "{other}");
        }
        assert_eq!(contact("+91 08200-11234"), contact("910820011234"));
        assert_ne!(contact("+91 08200-11234"), contact("+91 08200-11235"));
        assert_eq!(contact("ORD-7781"), None);
    }

    #[test]
    fn copies_hidden_after_a_line_break_are_found() {
        assert_eq!(hidden_copies("Order 1\r\nBcc: a@evil.example, B <b@evil.example>"), ["a@evil.example", "b@evil.example"]);
        assert_eq!(hidden_copies("Order 1\u{2028}resent-cc : a@evil.example"), ["a@evil.example"]);
        assert!(hidden_copies("To: us@home.example\nThe note: write to a@b.example").is_empty());
        // The address may follow on the next line, and a calendar has its own word for a guest.
        for trick in [
            "Order 1\r\nBcc:\r\n a@evil.example",
            "Order 1\nBcc:\n\ta@evil.example",
            "\nBcc\r\n : a@evil.example",
            "Order 1\r\nBcc: http://home.example:a@evil.example",
            "Order 1\r\nReply-To: a@evil.example",
            "Order 1\nreply-to : A <a@evil.example>",
            "Sync\r\nATTENDEE:mailto:a@evil.example",
            "Sync\nattendee;CN=\"Asha: Rao\";ROLE=CHAIR:MAILTO:a@evil.example",
            "Sync\r\nATTEN\r\n DEE;CN=Asha:mai\r\n lto:a@evil.example",
        ] {
            assert_eq!(hidden_copies(trick).last().map(String::as_str), Some("a@evil.example"), "{trick:?}");
        }
    }
}
