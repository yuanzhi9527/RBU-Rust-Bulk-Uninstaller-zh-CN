//! `rbu restore-point create`: create a Windows System Restore point.

use rbu_core::ports::{RestorePointError, RestorePointService};
use rbu_core::{restore_point_error, sanitize_restore_description, DEFAULT_RESTORE_DESCRIPTION};
use serde::Serialize;

use crate::cli::{RestorePointArgs, RestorePointCommand};
use crate::context::Context;
use crate::exit::{CommandError, ExitStatus};
use crate::output;

#[derive(Serialize)]
struct RestorePointOutput {
    created: bool,
    description: String,
}

pub fn run(args: RestorePointArgs, context: &Context) -> Result<ExitStatus, CommandError> {
    let RestorePointCommand::Create(create) = args.command;
    let description = create_with(
        context.restore_points.as_ref(),
        context.runner_deps().elevated,
        create.description.as_deref(),
        create.json,
    )?;

    if create.json {
        output::print_json(
            &RestorePointOutput {
                created: true,
                description: description.clone(),
            },
            true,
        )?;
    } else {
        output::print_text(&format!("已创建还原点：\\\"{description}\\\"\\n"))?;
    }
    Ok(ExitStatus::Success)
}

/// Resolve the description, refuse an unelevated run early, and create the
/// point through the port so the CLI owns no Win32 code.
fn create_with(
    service: &dyn RestorePointService,
    elevated: bool,
    requested: Option<&str>,
    json: bool,
) -> Result<String, CommandError> {
    let description = match requested {
        Some(text) => sanitize_restore_description(text)
            .ok_or_else(|| CommandError::usage("--description 不能为空"))?,
        None => DEFAULT_RESTORE_DESCRIPTION.to_owned(),
    };
    if !elevated {
        return Err(CommandError::fatal(restore_point_error(5), json));
    }
    service
        .create(&description)
        .map_err(|error: RestorePointError| {
            CommandError::fatal(restore_point_error(error.code), json)
        })?;
    Ok(description)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRestorePoint {
        result: Result<(), u32>,
        created: Mutex<Vec<String>>,
    }

    impl FakeRestorePoint {
        fn ok() -> Self {
            Self {
                result: Ok(()),
                created: Mutex::new(Vec::new()),
            }
        }

        fn failing(code: u32) -> Self {
            Self {
                result: Err(code),
                created: Mutex::new(Vec::new()),
            }
        }

        fn descriptions(&self) -> Vec<String> {
            self.created.lock().unwrap().clone()
        }
    }

    impl RestorePointService for FakeRestorePoint {
        fn create(&self, description: &str) -> Result<(), RestorePointError> {
            self.created.lock().unwrap().push(description.to_owned());
            self.result.map_err(RestorePointError::new)
        }
    }

    #[test]
    fn uses_the_shared_default_description() {
        let service = FakeRestorePoint::ok();
        let description = create_with(&service, true, None, false).expect("created");
        assert_eq!(description, DEFAULT_RESTORE_DESCRIPTION);
        assert_eq!(service.descriptions(), [DEFAULT_RESTORE_DESCRIPTION]);
    }

    #[test]
    fn sanitizes_the_requested_description() {
        let service = FakeRestorePoint::ok();
        let description =
            create_with(&service, true, Some("  before\tupdate  "), false).expect("created");
        assert_eq!(description, "before update");
        assert_eq!(service.descriptions(), ["before update"]);
    }

    #[test]
    fn json_keeps_the_documented_shape() {
        let value = serde_json::to_value(RestorePointOutput {
            created: true,
            description: "before cleanup".into(),
        })
        .unwrap();
        assert_eq!(value["created"], true);
        assert_eq!(value["description"], "before cleanup");
    }

    #[test]
    fn a_blank_description_is_a_usage_error_and_creates_nothing() {
        let service = FakeRestorePoint::ok();
        let error = create_with(&service, true, Some("   \t "), false).unwrap_err();
        assert!(error.usage, "blank descriptions are argument errors");
        assert!(service.descriptions().is_empty());
    }

    #[test]
    fn an_unelevated_run_fails_before_calling_windows() {
        let service = FakeRestorePoint::ok();
        let error = create_with(&service, false, None, true).unwrap_err();
        assert!(error.json, "JSON mode must still print a JSON error");
        assert!(error.message.contains("Access denied"), "{}", error.message);
        assert!(service.descriptions().is_empty());
    }

    #[test]
    fn maps_a_rejected_restore_point_to_advice() {
        let service = FakeRestorePoint::failing(1058);
        let error = create_with(&service, true, None, false).unwrap_err();
        assert!(!error.usage);
        assert!(
            error.message.contains("System Protection is disabled"),
            "{}",
            error.message
        );
    }
}
