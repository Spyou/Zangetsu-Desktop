//! Takes personal things out of the log, because people share it.

use std::sync::LazyLock;

use regex::{Captures, Regex};

static RULES: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    let rule = |pattern: &str| Regex::new(pattern).expect("the pattern is fixed and tested");
    [
        (
            rule(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
            "<email>",
        ),
        (rule(r"\bstandard_[A-Fa-f0-9]{16,}\b"), "<key>"),
        (
            rule(r"\bey[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{4,}"),
            "<jwt>",
        ),
    ]
});
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)("(?:[a-z_-]*token|password|passwd|session|api[_-]?key)"\s*:\s*")[^"]*"#)
        .expect("the pattern is fixed and tested")
});
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b((?:access|refresh)[_-]?token|authorization|bearer|token|password|passwd|session|api[_-]?key)\b(["\s:=]+)(?:bearer\s+)?([^\s"&]+)"#,
    )
    .expect("the pattern is fixed and tested")
});

pub fn redact(message: &str) -> String {
    let mut out = message.to_owned();
    for (pattern, name) in RULES.iter() {
        out = pattern.replace_all(&out, *name).into_owned();
    }
    let out = QUOTED.replace_all(&out, "$1<redacted>");
    NAMED
        .replace_all(&out, |found: &Captures<'_>| {
            format!("{}{}<redacted>", &found[1], &found[2])
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn hides_logins_and_keeps_the_rest() {
        for (message, expected) in [
            ("login of a.b@c.org failed", "login of <email> failed"),
            ("token=abc123 next", "token=<redacted> next"),
            ("Authorization: Bearer abc.def", "Authorization: <redacted>"),
            (r#"{"password":"x y"}"#, r#"{"password":"<redacted>"}"#),
            (
                "GET /x?access_token=abc&page=2",
                "GET /x?access_token=<redacted>&page=2",
            ),
            ("key eyJhbGciOiJI.eyJyb2xlIjoi.S8o9Tc1kJ3", "key <jwt>"),
            ("12 titles in 3.5 ms", "12 titles in 3.5 ms"),
        ] {
            assert_eq!(redact(message), expected);
        }
    }
}
