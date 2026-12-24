use std::collections::BTreeMap;

use thiserror::Error;

/// A Valve KeyValues value: either a string or a nested object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VdfValue {
    String(String),
    Object(BTreeMap<String, VdfValue>),
}

impl VdfValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            Self::Object(_) => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, VdfValue>> {
        match self {
            Self::Object(value) => Some(value),
            Self::String(_) => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&VdfValue> {
        self.as_object().and_then(|object| object_get(object, key))
    }
}

/// Case-insensitive lookup used by Steam manifests.
pub fn object_get<'a>(object: &'a BTreeMap<String, VdfValue>, key: &str) -> Option<&'a VdfValue> {
    object.get(key).or_else(|| {
        object
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("VDF parse error at byte {offset}: {message}")]
pub struct VdfError {
    pub offset: usize,
    pub message: String,
}

impl VdfError {
    fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}

/// Parse Valve KeyValues text. Both bare-root and brace-wrapped documents are
/// accepted; duplicate keys keep the last value.
pub fn parse(input: &str) -> Result<VdfValue, VdfError> {
    Parser {
        bytes: input.as_bytes(),
        pos: 0,
    }
    .parse_document()
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn parse_document(mut self) -> Result<VdfValue, VdfError> {
        self.skip_trivia();
        if self.peek() == Some(b'{') {
            self.pos += 1;
            Ok(VdfValue::Object(self.parse_object(true)?))
        } else {
            Ok(VdfValue::Object(self.parse_object(false)?))
        }
    }

    fn parse_object(&mut self, terminated: bool) -> Result<BTreeMap<String, VdfValue>, VdfError> {
        let mut object = BTreeMap::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                None if terminated => {
                    return Err(VdfError::new(self.pos, "unterminated object"));
                }
                None => return Ok(object),
                Some(b'}') if terminated => {
                    self.pos += 1;
                    return Ok(object);
                }
                Some(b'}') => {
                    return Err(VdfError::new(self.pos, "unexpected closing brace"));
                }
                Some(b'"') => {
                    let key = self.parse_string()?;
                    self.skip_trivia();
                    let value = match self.peek() {
                        Some(b'{') => {
                            self.pos += 1;
                            VdfValue::Object(self.parse_object(true)?)
                        }
                        Some(b'"') => VdfValue::String(self.parse_string()?),
                        Some(_) => {
                            return Err(VdfError::new(self.pos, "expected a string or object"));
                        }
                        None => return Err(VdfError::new(self.pos, "expected a value")),
                    };
                    object.insert(key, value);
                }
                Some(_) => return Err(VdfError::new(self.pos, "expected a quoted key")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, VdfError> {
        if self.peek() != Some(b'"') {
            return Err(VdfError::new(self.pos, "expected an opening quote"));
        }
        self.pos += 1;
        let mut bytes = Vec::new();

        loop {
            let Some(byte) = self.peek() else {
                return Err(VdfError::new(self.pos, "unterminated string"));
            };
            self.pos += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let Some(escaped) = self.peek() else {
                        return Err(VdfError::new(self.pos, "unterminated escape"));
                    };
                    self.pos += 1;
                    bytes.push(match escaped {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        other => other,
                    });
                }
                other => bytes.push(other),
            }
        }

        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn skip_trivia(&mut self) {
        loop {
            while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                self.pos += 1;
            }
            if self.bytes.get(self.pos..self.pos + 2) == Some(b"//") {
                while !matches!(self.peek(), None | Some(b'\n')) {
                    self.pos += 1;
                }
            } else {
                return;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_library_folders() {
        let document = include_str!("../../../../tests/fixtures/steam/libraryfolders.vdf");
        let parsed = parse(document).unwrap();
        let folders = parsed.get("libraryfolders").unwrap().as_object().unwrap();
        assert_eq!(
            object_get(folders, "1").and_then(VdfValue::as_str),
            Some(r"C:\Program Files (x86)\Steam")
        );
        assert_eq!(
            object_get(folders, "2").and_then(VdfValue::as_str),
            Some(r"D:\SteamLibrary")
        );
    }

    #[test]
    fn parses_v2_library_folders_with_comments() {
        let document = r#"
// root comment
"libraryfolders"
{
    "0"
    {
        "path" "C:\\Program Files (x86)\\Steam"
        "label" ""
        "apps" { "730" "123" }
    }
    "1"
    {
        "path" "E:\\Games\\Steam"
    }
}
"#;
        let parsed = parse(document).unwrap();
        let folders = parsed.get("libraryfolders").unwrap();
        let first = folders.get("0").unwrap();
        assert_eq!(
            first.get("path").and_then(VdfValue::as_str),
            Some(r"C:\Program Files (x86)\Steam")
        );
        assert_eq!(
            folders
                .get("1")
                .and_then(|value| value.get("path"))
                .and_then(VdfValue::as_str),
            Some(r"E:\Games\Steam")
        );
    }

    #[test]
    fn parses_bare_root_and_escapes() {
        let parsed =
            parse(r#""AppState" { "name" "A \"quoted\" name" "path" "C:\\Games" }"#).unwrap();
        let state = parsed.get("AppState").unwrap();
        assert_eq!(
            state.get("name").and_then(VdfValue::as_str),
            Some(r#"A "quoted" name"#)
        );
        assert_eq!(
            state.get("path").and_then(VdfValue::as_str),
            Some(r"C:\Games")
        );
    }

    #[test]
    fn rejects_unterminated_documents() {
        assert!(parse(r#""libraryfolders" { "0" "C:\\Steam""#).is_err());
        assert!(parse(r#""key" "unterminated"#).is_err());
        assert!(parse(r#"}""#).is_err());
    }
}
