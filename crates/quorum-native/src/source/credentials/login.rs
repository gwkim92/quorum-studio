//! Logins that stand in an address or behind an option of a command.
use super::shown::harmless;
use super::value::{Form, plausible};
use super::{Range, below, reach};

// A login for this computer is no secret.
const LOCAL: &[&str] = &["localhost", "127.0.0.1", "[::1]"];

/// `scheme://user:password@host`. A token can stand in each part of it.
pub(super) fn in_addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.match_indices("://").filter_map(|(at, sign)| {
        let start = at + sign.len();
        // The path of a page can hold an `@`.
        let page = text[..at].ends_with("http") || text[..at].ends_with("https");
        let end = |c: char| page && c == '/' || ends_address(c);
        let place = reach(&text[start..]).split(end).next()?;
        // A mail address can be the user, and a password can have each sign.
        let before = |place: &'_ str| place.rfind('@');
        let whole = &place[..before(place)?];
        let login = whole.split_once(':');
        let login = login.filter(|(user, password)| !is_port(user, password));
        let found = match login {
            Some((user, password)) => secret(user, Some(password)),
            None => {
                let host = place.split(['/', '?', '#']).next()?;
                secret(&host[..before(host)?], None)
            }
        };
        found.map(|part| start + part.start..start + part.end)
    })
}

/// `//user:password@host` and `user:password@tcp(host)`
pub(super) fn in_short_addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let without_scheme = text.match_indices("//").filter_map(|(at, sign)| {
        let start = at + sign.len();
        let place = reach(&text[start..]);
        let place = place.split(|c| c == '/' || ends_address(c)).next()?;
        let named = text[..at].ends_with(':');
        (!named).then_some((start, &place[..place.rfind('@')?]))
    });
    let signs = ["@tcp(", "@udp(", "@unix("].into_iter();
    let to_host = signs.flat_map(|sign| text.match_indices(sign));
    let to_host = to_host.map(|(at, _)| {
        let line = below::start_of_line(&text[..at]).unwrap_or_default();
        let login = line.rsplit(ends_address).next().unwrap_or_default();
        (at - login.len(), login)
    });
    without_scheme.chain(to_host).filter_map(|(start, login)| {
        let (user, password) = login.split_once(':')?;
        secret(user, Some(password)).map(|part| start + part.start..start + part.end)
    })
}

fn ends_address(c: char) -> bool {
    c.is_whitespace() || "\"'`<>".contains(c)
}

/// The number behind a host
fn is_port(user: &str, password: &str) -> bool {
    let port = password.split_once('/').map(|(port, _)| port);
    port.is_some_and(|port| port.bytes().all(|c| c.is_ascii_digit())) && !user.is_empty()
}

/// The word is the user of an address with a login, like `https://token:x@host`.
pub(super) fn is_user(text: &str, word: &Range<usize>) -> bool {
    let end = |c: char| c.is_whitespace() || c == '/';
    let host = reach(&text[word.end..]).split(end).next();
    text[..word.start].ends_with("://") && host.is_some_and(|host| host.contains('@'))
}

/// `curl -u user:password` and `curl -uuser:password`
pub(super) fn in_options(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let joined = text.match_indices("curl ").filter_map(|(at, name)| {
        let start = at + name.len();
        let line = reach(&text[start..]).lines().next()?;
        let at = line.find(" -u").map_or_else(
            || line.starts_with("-u").then_some("-u".len()),
            |at| Some(at + " -u".len()),
        )?;
        Some((start + at, line[at..].split([' ', '"', '\'']).next()?))
    });
    options(text).chain(joined).filter_map(|(start, login)| {
        let (user, password) = login.split_once(':')?;
        // Other commands name a user and a group like this.
        let number = |name: &str| name.bytes().all(|c| c.is_ascii_digit());
        if number(user) && number(password) && !user.is_empty() {
            return None;
        }
        secret(user, Some(password)).map(|part| start + part.start..start + part.end)
    })
}

/// The same with a password that looks real, and not for this computer
pub(super) fn real_in_options(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    options(text).filter_map(|(start, login)| {
        let (_, password) = login.split_once(':')?;
        let line = reach(&text[start..]).lines().next()?;
        let local = LOCAL.iter().any(|name| line.contains(name));
        let end = start + login.len();
        let real = !local && plausible(password, Form::Bare, false);
        real.then(|| end - password.len()..end)
    })
}

fn options(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let options = ["-u ", "--user ", "--user="].into_iter();
    let places = options.flat_map(|option| text.match_indices(option));
    places.filter_map(|(at, option)| {
        let line = reach(&text[at + option.len()..]).lines().next()?;
        let login = line.trim_start_matches([' ', '"', '\'']);
        let start = at + option.len() + line.len() - login.len();
        Some((start, login.split([' ', '"', '\'']).next()?))
    })
}

/// The part of a login that nobody else may know. Only a plain name is none.
fn secret(user: &str, password: Option<&str>) -> Option<Range<usize>> {
    let end = user.len() + password.map_or(0, |password| 1 + password.len());
    if !user.is_empty() && !is_name(user) && !harmless::word(user, true) {
        return Some(0..end);
    }
    let known = |password: &str| {
        password.is_empty()
            || password == user
            || password == "pass"
            || harmless::word(password, true)
    };
    let password = password.filter(|password| !known(password))?;
    Some(end - password.len()..end)
}

/// `app`, `db_user2`, `ec2-user` or a mail address
fn is_name(user: &str) -> bool {
    let part = |part: &str| {
        let word = part.trim_end_matches(|c: char| c.is_ascii_digit());
        let capitals = word.bytes().skip(1).filter(u8::is_ascii_uppercase).count();
        let small = capitals < 2 || capitals + 1 == word.len();
        let letters = word.bytes().all(|c| c.is_ascii_alphabetic());
        let short = (1..14).contains(&word.len()) && part.len() - word.len() < 3;
        short && letters && small
    };
    let name = |name: &str| name.len() <= 20 && name.split(['.', '_', '-']).all(part);
    let (mail, host) = user.split_once('@').unwrap_or((user, user));
    name(mail) && name(host)
}
