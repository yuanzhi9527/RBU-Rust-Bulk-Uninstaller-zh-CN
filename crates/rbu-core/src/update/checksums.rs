//! Parsing for the `SHA256SUMS.txt` manifest `sha256sum` produces.

/// One parsed line: lower-case hex digest and the file name it belongs to.
pub type ChecksumEntry = (String, String);

/// Read every well-formed line, skipping comments and blank lines.
///
/// Accepted shapes are what `sha256sum` writes (`<hex>  <name>`), its binary
/// mode (`<hex> *<name>`), and the same lines with CRLF endings or extra
/// spacing. Anything that is not a 64-digit hex digest followed by a name is
/// ignored rather than guessed at.
pub fn parse_checksums(text: &str) -> Vec<ChecksumEntry> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<ChecksumEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let split = line.find(char::is_whitespace)?;
    let digest = &line[..split];
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let name = line[split..]
        .trim_start()
        .strip_prefix('*')
        .unwrap_or_else(|| line[split..].trim_start())
        .trim();
    let name = name.strip_prefix("./").unwrap_or(name);
    if name.is_empty() {
        return None;
    }
    Some((digest.to_ascii_lowercase(), name.to_owned()))
}

/// The digest recorded for exactly this file name.
///
/// Comparison is case-sensitive on the name so a manifest cannot satisfy a
/// differently-cased artifact by accident.
pub fn expected_digest<'a>(entries: &'a [ChecksumEntry], name: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|(_, entry_name)| entry_name == name)
        .map(|(digest, _)| digest.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEX_B: &str = "BbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBbBb";

    #[test]
    fn parses_standard_sha256sum_output() {
        let text = format!("{HEX_A}  rbu-0.4.0-x86_64-setup.exe\n{HEX_B}  SHA256SUMS.txt\n");
        let entries = parse_checksums(&text);
        assert_eq!(entries.len(), 2);
        assert_eq!(
            expected_digest(&entries, "rbu-0.4.0-x86_64-setup.exe"),
            Some(HEX_A)
        );
        assert_eq!(
            expected_digest(&entries, "SHA256SUMS.txt"),
            Some(HEX_B.to_ascii_lowercase().as_str())
        );
    }

    #[test]
    fn parses_binary_mode_star_prefix() {
        let text = format!("{HEX_A} *rbu-0.4.0-x86_64-pc-windows-msvc.zip");
        let entries = parse_checksums(&text);
        assert_eq!(
            expected_digest(&entries, "rbu-0.4.0-x86_64-pc-windows-msvc.zip"),
            Some(HEX_A)
        );
    }

    #[test]
    fn parses_crlf_extra_spaces_and_dot_prefix() {
        let text = format!("{HEX_A}    ./rbu-0.4.0-x86_64-setup.exe\r\n\r\n");
        let entries = parse_checksums(&text);
        assert_eq!(
            expected_digest(&entries, "rbu-0.4.0-x86_64-setup.exe"),
            Some(HEX_A)
        );
    }

    #[test]
    fn lowercases_upper_case_digests() {
        let text = format!("{HEX_B}  rbu.zip");
        let entries = parse_checksums(&text);
        assert_eq!(
            expected_digest(&entries, "rbu.zip"),
            Some(HEX_B.to_ascii_lowercase().as_str())
        );
    }

    #[test]
    fn ignores_malformed_lines() {
        let text = format!(
            "not-a-digest  rbu.zip\n{HEX_A}\n{HEX_A} \n{}  rbu.zip\n# comment\n\n",
            &HEX_A[..63]
        );
        assert!(parse_checksums(&text).is_empty());
    }

    #[test]
    fn missing_entry_is_none() {
        let text = format!("{HEX_A}  other.zip");
        let entries = parse_checksums(&text);
        assert_eq!(
            expected_digest(&entries, "rbu-0.4.0-x86_64-setup.exe"),
            None
        );
        assert_eq!(expected_digest(&entries, "OTHER.ZIP"), None);
    }

    #[test]
    fn first_entry_wins_when_a_name_repeats() {
        let text = format!("{HEX_A}  rbu.zip\n{HEX_B}  rbu.zip");
        let entries = parse_checksums(&text);
        assert_eq!(expected_digest(&entries, "rbu.zip"), Some(HEX_A));
    }
}
