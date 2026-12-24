//! Minimal RFC 4180 CSV output.
//!
//! Cells are also neutralized against spreadsheet formula injection: a value
//! that begins with `=`, `+`, `-`, `@`, a tab, or a carriage return is prefixed
//! with `'`, so Excel and LibreOffice import it as text instead of evaluating
//! it as a formula. Display names, publishers, and paths come from installed
//! applications and are not trusted.
//!
//! This module is the single owner of the rule: both `rbu export` and the GUI's
//! selection export call it, so a value that is neutralized on one surface is
//! neutralized identically on the other.

/// Prefixes a hostile leading character and applies RFC 4180 quoting.
pub fn escape(value: &str) -> String {
    let mut cell = String::with_capacity(value.len() + 2);
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        cell.push('\'');
    }
    cell.push_str(value);
    if cell.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell
    }
}

/// Joins already-ordered fields into one escaped CSV record.
pub fn line(values: &[String]) -> String {
    let mut fields = Vec::with_capacity(values.len());
    for value in values {
        fields.push(escape(value));
    }
    fields.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_commas_quotes_and_newlines() {
        assert_eq!(escape("plain"), "plain");
        assert_eq!(escape("a,b"), "\"a,b\"");
        assert_eq!(escape("a\"b"), "\"a\"\"b\"");
        assert_eq!(escape("a\r\nb"), "\"a\r\nb\"");
    }

    #[test]
    fn joins_fields() {
        assert_eq!(line(&["a".into(), "b,c".into(), "d".into()]), "a,\"b,c\",d");
    }

    #[test]
    fn neutralizes_spreadsheet_formulas() {
        // A display name or publisher comes from the registry and may be hostile.
        for value in ["=cmd|' /C calc'!A0", "+1+1", "-2+3", "@SUM(A1)"] {
            assert_eq!(escape(value), format!("'{value}"), "value {value:?}");
        }
        assert_eq!(escape("\t=1+1"), "'\t=1+1");
        // A comma still forces the RFC 4180 quoting on top of the prefix.
        assert_eq!(escape("=A1,B1"), "\"'=A1,B1\"");
        // "=" and friends inside the value stay untouched.
        assert_eq!(escape("a=b"), "a=b");
        assert_eq!(escape(""), "");
    }
}
