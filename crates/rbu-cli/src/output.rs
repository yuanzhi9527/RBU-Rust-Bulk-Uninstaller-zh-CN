//! Stdout helpers. Broken pipes are treated as a clean exit.

use std::io::{self, Write};

use serde::Serialize;

use crate::exit::CommandError;

pub fn print_text(text: &str) -> Result<(), CommandError> {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(CommandError::fatal(
            format!("写入 stdout 失败：{error}"),
            false,
        )),
    }
}

pub fn print_json<T: Serialize>(value: &T, json: bool) -> Result<(), CommandError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| CommandError::fatal(format!("编码 JSON 失败：{error}"), json))?;
    print_text(&format!("{text}\n"))
}

pub fn cell(value: &str) -> String {
    value.replace(['\r', '\n', '\t'], " ")
}

pub fn optional(value: Option<&str>) -> &str {
    value.unwrap_or("-")
}
