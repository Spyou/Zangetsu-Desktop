//! Zangetsu: per-stream request headers, ClearKey keys and styled subtitles.
//!
//! One mpv instance plays many videos, so every option is set again for each one.
//! Otherwise a header or key from the last video would leak into the next.

use libmpv2::Mpv;
use media_core::source::StreamOptions;

pub(super) fn apply(mpv: &Mpv, stream: &StreamOptions) -> libmpv2::Result<()> {
    mpv.command("change-list", &["http-header-fields", "clr", ""])?;
    for (name, value) in &stream.headers {
        if header_is_safe(name, value) {
            let field = format!("{name}: {value}");
            mpv.command("change-list", &["http-header-fields", "append", &field])?;
        }
    }
    mpv.set_property("options/demuxer-lavf-o", demuxer_options(stream).as_str())?;
    // Without this, mpv skips subtitles that the file doesn't mark as default.
    mpv.set_property("options/subs-fallback", "yes")?;
    mpv.set_property("sub-visibility", if stream.styled_subtitles { "yes" } else { "no" })?;
    mpv.set_property("sid", if stream.styled_subtitles { "auto" } else { "no" })
}

/// A line break would let a provider add headers of its own.
fn header_is_safe(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_graphic() && b != b':')
        && !value.contains(['\r', '\n', '\0'])
}

/// The DASH and MP4 readers name the same setting differently, and each ignores
/// the other's, so both are always given.
fn demuxer_options(stream: &StreamOptions) -> String {
    let mut options = String::from("http_proxy=");
    let Some(first) = stream.clear_keys.first() else {
        return options;
    };
    let by_kid = stream
        .clear_keys
        .iter()
        .map(|key| format!("{}={}", key.kid(), key.key()))
        .collect::<Vec<_>>()
        .join(":");
    for name in ["cenc_decryption_keys", "decryption_keys"] {
        options.push_str(&format!(",{name}=%{}%{by_kid}", by_kid.len()));
    }
    // Some files don't say which key they use, so one key is also the default.
    if stream.clear_keys.len() == 1 {
        for name in ["cenc_decryption_key", "decryption_key"] {
            options.push_str(&format!(",{name}={}", first.key()));
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use media_core::source::ClearKey;

    use super::*;

    #[test]
    fn keys_go_to_both_readers_and_only_a_single_key_is_the_default() {
        let [a, b] = ["a", "b"].map(|digit| digit.repeat(32));
        let mut stream = StreamOptions::default();
        assert_eq!(demuxer_options(&stream), "http_proxy=");
        stream.clear_keys.push(ClearKey::new(&a, &b).unwrap());
        let one = demuxer_options(&stream);
        assert!(one.contains(&format!("cenc_decryption_keys=%65%{a}={b}")));
        assert!(one.ends_with(&format!(",cenc_decryption_key={b},decryption_key={b}")));
        stream.clear_keys.push(ClearKey::new(&b, &a).unwrap());
        let two = demuxer_options(&stream);
        assert!(two.ends_with(&format!(",decryption_keys=%131%{a}={b}:{b}={a}")));
    }

    #[test]
    fn headers_cannot_add_other_headers() {
        assert!(header_is_safe("Origin", "https://example.com, a:b"));
        for (name, value) in [("", "x"), ("A:B", "x"), ("A", "x\r\nHost: y"), ("A B", "x")] {
            assert!(!header_is_safe(name, value));
        }
    }
}
