use rbu_core::JunkReport;

use crate::cli::ScanJunkArgs;
use crate::context::Context;
use crate::exit::{CommandError, ExitStatus};
use crate::output;

pub fn run(args: ScanJunkArgs, context: &Context) -> Result<ExitStatus, CommandError> {
    let discovered = context.discovery().discover();
    for failure in &discovered.failures {
        eprintln!("warning: {}: {}", failure.provider, failure.message);
    }

    let Some(app) = discovered
        .apps
        .iter()
        .find(|app| app.id.eq_ignore_ascii_case(&args.app_id))
        .cloned()
    else {
        return Err(CommandError::fatal(
            format!("未找到应用 ID：{}", args.app_id),
            args.json,
        ));
    };

    let uninstalled = vec![app.clone()];
    let remaining: Vec<_> = discovered
        .apps
        .into_iter()
        .filter(|entry| entry.id != app.id)
        .collect();
    let report = context.junk_scanner().scan(&uninstalled, &remaining);
    let candidates: Vec<_> = report
        .candidates
        .into_iter()
        .filter(|candidate| candidate.confidence >= args.min_confidence)
        .collect();
    let report = JunkReport {
        candidates,
        failures: report.failures,
    };

    if args.json {
        return output::print_json(&report, true).map(|()| ExitStatus::Success);
    }

    let mut text = String::from("置信度\\t类型\\t显示\\t目标\\t大小\\n");
    for candidate in &report.candidates {
        let target = candidate
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .or_else(|| candidate.registry_key.as_ref().map(|key| key.path.clone()))
            .or_else(|| {
                candidate
                    .target
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            candidate.confidence.label(),
            candidate.kind.label(),
            output::cell(&candidate.display),
            output::cell(&target),
            candidate
                .size_bytes
                .map(|size| size.to_string())
                .unwrap_or_else(|| "-".into()),
        ));
    }
    for failure in &report.failures {
        eprintln!("warning: {}: {}", failure.label, failure.message);
    }
    text.push_str(&format!("\\n{} 个候选项\\n", report.candidates.len()));
    output::print_text(&text).map(|()| ExitStatus::Success)
}
