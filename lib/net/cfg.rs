//! Compile-time knobs from the dhall config: duild exports the `limits`
//! entries the Rust crates read as MOOSK_CFG_<GROUP>_<NAME> env vars
//! (configs/moosk/ctx.dhall `limitsEnv`), and `cfg_usize!` parses them
//! during compilation. Host builds (cargo test) set none and fall back to
//! the defaults below, which mirror configs/base.dhall.

/// Decimal `s` as a usize, or `default` when `s` is empty or not all digits.
pub const fn parse_usize(s: &str, default: usize) -> usize {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return default;
    }
    let mut i = 0;
    let mut n = 0;
    while i < bytes.len() {
        let d = bytes[i];
        if !d.is_ascii_digit() {
            return default;
        }
        n = n * 10 + (d - b'0') as usize;
        i += 1;
    }
    n
}

/// `env` as a compile-time usize, `default` when the build did not set it.
macro_rules! cfg_usize {
    ($env:literal, $default:expr) => {{
        const VALUE: usize = $crate::cfg::parse_usize(
            match option_env!($env) {
                Some(text) => text,
                None => "",
            },
            $default,
        );
        VALUE
    }};
}

#[cfg(test)]
mod tests {
    use super::parse_usize;

    #[test]
    fn parses_decimal() {
        assert_eq!(parse_usize("4096", 0), 4096);
        assert_eq!(parse_usize("007", 0), 7);
    }

    #[test]
    fn falls_back_on_garbage() {
        assert_eq!(parse_usize("", 8), 8);
        assert_eq!(parse_usize("12x", 8), 8);
        assert_eq!(parse_usize("-3", 8), 8);
    }
}
