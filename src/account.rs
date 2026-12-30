//! Who signs the comments typed in the window, free of GPUI: the name of the computer's account,
//! what a name may be, and the initials that stand where there is no picture.

use std::sync::OnceLock;

/// The most characters of a name: it stands on one line, beside a date.
const MOST: usize = 60;

/// The account's name: its full name, else its login name, else `$USER`, else "You". Read once, at
/// start, off the main thread.
pub fn name() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        // Never the machine's own from a test.
        if cfg!(test) {
            return "Reader".into();
        }
        // SAFETY: getuid has no precondition and cannot fail.
        let uid = unsafe { libc::getuid() };
        std::fs::read("/etc/passwd")
            .ok()
            .and_then(|passwd| named(&String::from_utf8_lossy(&passwd), uid))
            .or_else(|| check(&std::env::var("USER").ok()?).ok())
            .unwrap_or_else(|| "You".into())
    })
    .clone()
}

/// The name of the account `uid` in the text of `/etc/passwd`: the full name its GECOS field starts
/// with, up to a comma, else its login name. Any that is no name ([`check`]) is passed over.
fn named(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|line| {
        let mut fields = line.split(':');
        let login = fields.next()?;
        let id = fields.nth(1)?;
        if id.parse::<u32>().ok() != Some(uid) {
            return None;
        }
        let gecos = fields.nth(1).unwrap_or_default();
        let full = gecos.split(',').next().unwrap_or_default();
        check(full).or_else(|_| check(login)).ok()
    })
}

/// `typed` as a name, its spaces one each and none around it, or why it is refused.
pub fn check(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("A name is needed: it signs what you write.".into());
    }
    if typed
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err("A name is one line, with no control character.".into());
    }
    let name = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > MOST {
        return Err(format!("A name has {MOST} characters at most."));
    }
    Ok(name)
}

/// The initials of `name`, of its first and of its last word, in uppercase; "?" when it has none.
pub fn initials(name: &str) -> String {
    let mut letters = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .filter_map(|letter| letter.to_uppercase().next());
    let Some(first) = letters.next() else {
        return "?".into();
    };
    std::iter::once(first).chain(letters.next_back()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_is_named_by_its_full_name_else_by_its_login() {
        let passwd = "root:x:0:0::/root:/bin/sh\n\
                      # a comment\n\
                      ada:x:1000:1000:Ada  Lune,Room 12,,:/home/ada:/bin/sh\n\
                      robin:x:1001:1001:,,:/home/robin:/bin/sh\n\
                      wren:x:1002:1002\n\
                      odd:x:1003:1003:Od\u{7}d:/home/odd:/bin/sh\n";
        let name = |uid| named(passwd, uid);
        assert_eq!(name(1000).as_deref(), Some("Ada Lune"));
        assert_eq!(name(0).as_deref(), Some("root"));
        assert_eq!(name(1001).as_deref(), Some("robin"));
        assert_eq!(name(1002).as_deref(), Some("wren"));
        assert_eq!(name(1003).as_deref(), Some("odd"));
        assert_eq!(name(42), None);
        assert_eq!(named("", 0), None);
        assert_eq!(super::name(), "Reader", "never the machine's from a test");
    }

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(check("  Ada   Lune "), Ok("Ada Lune".into()));
        assert_eq!(check(&"é".repeat(MOST)), Ok("é".repeat(MOST)));
        for refused in [
            "",
            "  ",
            "Ada\nLune",
            "Ada\tLune",
            "Ada\u{1b}[0m",
            "a\u{2028}b",
        ] {
            assert!(check(refused).is_err(), "{refused:?}");
        }
        assert!(check(&"é".repeat(MOST + 1)).is_err());
    }

    #[test]
    fn initials_are_those_of_the_first_and_the_last_word() {
        for (name, shown) in [
            ("Ada", "A"),
            ("ada lune", "AL"),
            ("Ada van der Lune", "AL"),
            ("élan (ouest)", "ÉO"),
            ("robin 2", "R2"),
            ("", "?"),
            (" -- ", "?"),
        ] {
            assert_eq!(initials(name), shown, "{name:?}");
        }
    }
}
