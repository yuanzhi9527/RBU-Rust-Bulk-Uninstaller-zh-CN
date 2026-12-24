use std::collections::HashSet;

use serde::Serialize;

use crate::cli::{StartupArgs, StartupCommand, StartupListArgs, StartupMutateArgs};
use crate::context::Context;
use crate::exit::{CommandError, ExitStatus};
use crate::output;

#[derive(Serialize)]
struct StartupOutcome {
    id: String,
    name: String,
    action: &'static str,
    status: &'static str,
    message: String,
}

pub fn run(args: StartupArgs, context: &Context) -> Result<ExitStatus, CommandError> {
    match args.command {
        StartupCommand::List(args) => list(args, context),
        StartupCommand::Disable(args) => mutate(args, context, "disable", Some(false)),
        StartupCommand::Enable(args) => mutate(args, context, "enable", Some(true)),
        StartupCommand::Delete(args) => mutate(args, context, "delete", None),
    }
}

fn list(args: StartupListArgs, context: &Context) -> Result<ExitStatus, CommandError> {
    let listing = context.startup.list();
    if args.json {
        return output::print_json(&listing, true).map(|()| ExitStatus::Success);
    }

    let mut text = String::from("已启用\\t来源\\t范围\\t名称\\tID\\t命令\\t位置\\n");
    for entry in &listing.entries {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            if entry.enabled { "yes" } else { "no" },
            entry.source.label(),
            entry.scope.label(),
            output::cell(&entry.name),
            entry.id,
            output::cell(&entry.command),
            output::cell(&entry.location),
        ));
    }
    for failure in &listing.failures {
        eprintln!("warning: {}: {}", failure.source.label(), failure.message);
    }
    text.push_str(&format!(
        "\\n{} 个启动项{}\\n",
        listing.entries.len(),
        if listing.entries.len() == 1 {
            "y"
        } else {
            "ies"
        }
    ));
    output::print_text(&text).map(|()| ExitStatus::Success)
}

fn mutate(
    args: StartupMutateArgs,
    context: &Context,
    action: &'static str,
    enabled: Option<bool>,
) -> Result<ExitStatus, CommandError> {
    let listing = context.startup.list();
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut unknown = Vec::new();
    for id in &args.ids {
        if !seen.insert(id.to_ascii_lowercase()) {
            continue;
        }
        match listing
            .entries
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(id))
        {
            Some(entry) => entries.push(entry.clone()),
            None => unknown.push(id.clone()),
        }
    }
    if !unknown.is_empty() {
        return Err(CommandError::fatal(
            unknown_ids_message(&unknown, &listing.failures),
            args.json,
        ));
    }

    let mut outcomes = Vec::new();
    let mut failed = false;
    for entry in entries {
        let result = match enabled {
            Some(value) => context.startup.set_enabled(&entry, value, args.dry_run),
            None => context.startup.delete(&entry, args.dry_run),
        };
        let (status, message) = match result {
            Ok(()) if args.dry_run => ("dry-run", "未作任何更改".to_string()),
            Ok(()) => ("ok", String::new()),
            Err(error) => {
                failed = true;
                let mut message = error.to_string();
                if error.is_access_denied() {
                    message.push_str("；以管理员身份运行以处理全机范围的条目");
                }
                ("failed", message)
            }
        };
        outcomes.push(StartupOutcome {
            id: entry.id,
            name: entry.name,
            action,
            status,
            message,
        });
    }

    if args.json {
        output::print_json(&outcomes, true)?;
    } else {
        let mut text = String::new();
        for outcome in &outcomes {
            text.push_str(&format!(
                "{} {}: {} ({})\n",
                outcome.status, outcome.action, outcome.name, outcome.id
            ));
            if !outcome.message.is_empty() {
                text.push_str(&format!("  {}\n", outcome.message));
            }
        }
        output::print_text(&text)?;
    }

    Ok(if failed {
        ExitStatus::Partial
    } else {
        ExitStatus::Success
    })
}

/// Explain unknown ids in light of sources that could not be enumerated: an
/// entry in an unreadable hive looks missing even though it still exists.
fn unknown_ids_message(unknown: &[String], failures: &[rbu_core::StartupFailure]) -> String {
    let mut message = format!("未知启动项 ID：{}", unknown.join(", "));
    if failures.is_empty() {
        return message;
    }
    let unreadable: Vec<String> = failures
        .iter()
        .map(|failure| format!("{}: {}", failure.source.label(), failure.message))
        .collect();
    message.push_str("；无法读取的启动来源：");
    message.push_str(&unreadable.join("; "));
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbu_core::{StartupFailure, StartupSource};

    #[test]
    fn unknown_id_message_mentions_sources_that_failed_to_load() {
        let unknown = vec!["run:abc".to_string()];
        let failures = vec![StartupFailure {
            source: StartupSource::Run,
            message: "access denied".into(),
        }];
        let message = unknown_ids_message(&unknown, &failures);
        assert!(message.contains("run:abc"), "{message}");
        assert!(message.contains("access denied"), "{message}");
        assert!(message.contains("could not be read"), "{message}");
    }

    #[test]
    fn unknown_id_message_stays_plain_without_failures() {
        let unknown = vec!["run:abc".to_string()];
        assert_eq!(
            unknown_ids_message(&unknown, &[]),
            "unknown startup entry id(s): run:abc"
        );
    }
}
