//! Pre-parse CLI usage diagnostics (issue #160 M1).
//!
//! Argument parsing happens before a project is opened and before any output
//! mode is negotiated. This module turns one `clap` failure into the same
//! structured `Diagnostic` + `Guidance` model the rest of the CLI uses, with
//! real current usage and (where it can prove it) a real corrective command.
//!
//! It never fakes a run: a usage failure produces no Observation stream and no
//! `run.*` event, and always exits non-zero. `--help`/`--version` are not
//! failures and keep their normal stdout/zero-exit behavior.

use std::ffi::OsString;
use std::path::Path;

use clap::error::ErrorKind;

use marqdo_value::codes::{
    CLI_CALL_INVALID_TARGET, CLI_INVALID_ARGUMENT, CLI_MISSING_ARGUMENT, CLI_UNKNOWN_OPTION,
    CLI_USAGE,
};
use marqdo_value::guidance::{Applicability, Candidate, Guidance, RetrySafety, Suggestion};
use marqdo_value::Diagnostic;

use crate::output;

/// One usage failure is always a failure exit code.
const USAGE_EXIT: i32 = 2;

/// Report one parser failure and return the process exit code.
pub fn report(error: clap::Error, argv: &[OsString]) -> i32 {
    match error.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            print!("{error}");
            0
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            print!("{error}");
            USAGE_EXIT
        }
        _ => {
            let diagnostic = diagnose(&error, argv);
            eprint!("{}", output::render_standalone(&diagnostic));
            USAGE_EXIT
        }
    }
}

/// Build the structured usage diagnostic for one parser failure.
pub fn diagnose(error: &clap::Error, argv: &[OsString]) -> Diagnostic {
    let args = commands_and_args(argv);
    let subcommand = args.first().map(String::as_str);
    let rest = args.get(1..).unwrap_or(&[]);
    let usage = clap_usage(error);
    let text = error.to_string();
    let message = first_line(&text)
        .trim_start_matches("error: ")
        .trim_end_matches(" found")
        .to_string();

    if let Some(diagnostic) = call_joined_target(subcommand, rest, &usage) {
        return diagnostic;
    }

    let (code, reason) = match error.kind() {
        ErrorKind::UnknownArgument
        | ErrorKind::InvalidSubcommand
        | ErrorKind::NoEquals
        | ErrorKind::TooManyValues
        | ErrorKind::WrongNumberOfValues => (
            CLI_UNKNOWN_OPTION,
            "the selected command does not define this option or value form; the current \
             parameter declaration is authoritative",
        ),
        ErrorKind::MissingRequiredArgument | ErrorKind::MissingSubcommand => (
            CLI_MISSING_ARGUMENT,
            "a required argument of the selected command was not supplied",
        ),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation | ErrorKind::TooFewValues => (
            CLI_INVALID_ARGUMENT,
            "an argument value is not valid for its declared type or allowed set",
        ),
        _ => (
            CLI_USAGE,
            "the invocation does not match the current command grammar",
        ),
    };

    let mut diagnostic = Diagnostic::error(code, None, message)
        .with_hint(usage.clone())
        .with_hint(help_hint(subcommand));
    let mut guidance = Guidance::new(reason)
        .with_retry(RetrySafety::Conditional)
        .with_suggestion(Suggestion::Inspect {
            applicability: Applicability::Exact,
            message: format!(
                "read the current `{}` options and positional arguments, then retry",
                subcommand.unwrap_or("marqdo")
            ),
            argv: Some(help_argv(subcommand)),
        });
    if let Some(subcommand) = subcommand {
        guidance = guidance.with_reference("CLI help", format!("marqdo {subcommand} --help"));
    }
    diagnostic = diagnostic.with_guidance(guidance);
    diagnostic
}

/// `call FILE#FUNCTION` is a common consumer-side spelling confusion. Only
/// recommend splitting when the real filesystem state proves it is a repair;
/// if the literal path and the split path both exist, report the ambiguity
/// instead of choosing.
fn call_joined_target(
    subcommand: Option<&str>,
    rest: &[String],
    usage: &str,
) -> Option<Diagnostic> {
    if subcommand != Some("call") {
        return None;
    }
    let positional = first_positional(rest)?;
    let (file, function) = positional.rsplit_once('#')?;
    if file.is_empty() || function.is_empty() {
        return None;
    }
    let literal_exists = Path::new(positional).exists();
    let prefix_exists = Path::new(file).exists();
    let mut guidance = Guidance::new(
        "`call` takes the document path and the function name as two separate \
         arguments; a Markdown anchor spelling is not a CLI call target",
    )
    .with_facts(
        serde_json::json!({"arguments": ["FILE", "FUNCTION"]}),
        serde_json::json!({"arguments": [positional]}),
    )
    .with_retry(RetrySafety::Conditional)
    .with_reference("CLI help", "marqdo call --help");

    let mut diagnostic = Diagnostic::error(
        CLI_CALL_INVALID_TARGET,
        None,
        "`call` requires FILE and FUNCTION separately",
    )
    .with_hint(usage.to_string());

    if literal_exists && prefix_exists {
        let candidates = vec![
            Candidate::new(positional.to_string()).with_detail("literal file path"),
            Candidate::new(file.to_string()).with_detail("document path before `#`"),
        ];
        guidance = guidance.with_suggestion(Suggestion::ChooseCandidate {
            applicability: Applicability::Ambiguous,
            message: "both a real file named with `#` and the split path exist; choose the \
                      intended document explicitly"
                .to_string(),
            candidates,
        });
        diagnostic = diagnostic
            .with_hint("a legal file name may contain `#`; do not split it automatically");
    } else if prefix_exists {
        guidance = guidance
            .with_suggestion(Suggestion::Inspect {
                applicability: Applicability::Exact,
                message: "inspect the real function signature of the document".to_string(),
                argv: Some(vec![
                    "marqdo".to_string(),
                    "inspect".to_string(),
                    file.to_string(),
                    "--signature".to_string(),
                ]),
            })
            .with_suggestion(Suggestion::ReplaceInvocation {
                applicability: Applicability::Likely,
                message: format!(
                    "pass `{file}` and `{function}` as two arguments; verify the function \
                     and bind all required parameters before running"
                ),
                argv: None,
            });
        diagnostic = diagnostic.with_hint(format!("document path before `#`: {file}"));
        diagnostic = diagnostic.with_hint(format!("function name after `#`: {function}"));
    } else {
        guidance = guidance.with_suggestion(Suggestion::Inspect {
            applicability: Applicability::Likely,
            message: if literal_exists {
                format!(
                    "`{positional}` exists as a document; pass the function name as a second \
                     argument"
                )
            } else {
                format!(
                    "no file named `{positional}` and no document named `{file}` was found; \
                     check the path first"
                )
            },
            argv: literal_exists.then(|| {
                vec![
                    "marqdo".to_string(),
                    "inspect".to_string(),
                    positional.to_string(),
                    "--signature".to_string(),
                ]
            }),
        });
    }
    diagnostic = diagnostic.with_guidance(guidance);
    Some(diagnostic)
}

fn commands_and_args(argv: &[OsString]) -> Vec<String> {
    argv.iter()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

/// First positional token, skipping options and the values of known
/// value-taking options. The special case only needs the call command.
fn first_positional(rest: &[String]) -> Option<&String> {
    const VALUE_OPTIONS: &[&str] = &[
        "--arg",
        "--output",
        "--observation-file",
        "--observe-variable",
        "--observe-parameter",
        "--observe-max-value-bytes",
        "--observe-max-events",
        "--observe-max-bytes",
        "--mode",
        "--sandbox",
        "--max-output",
        "--max-memory",
        "--max-region-memory",
        "--max-steps",
        "--plugin",
        "--provider",
    ];
    let mut skip_value = false;
    for argument in rest {
        if skip_value {
            skip_value = false;
            continue;
        }
        if VALUE_OPTIONS.contains(&argument.as_str()) {
            skip_value = true;
            continue;
        }
        if argument.starts_with('-') {
            continue;
        }
        return Some(argument);
    }
    None
}

fn clap_usage(error: &clap::Error) -> String {
    for line in error.to_string().lines() {
        let line = line.trim();
        if line.starts_with("Usage:") {
            return line.to_string();
        }
    }
    "Usage: marqdo <COMMAND>".to_string()
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text).trim()
}

fn help_hint(subcommand: Option<&str>) -> String {
    match subcommand {
        Some(subcommand) => format!("run `marqdo {subcommand} --help` for the current grammar"),
        None => "run `marqdo --help` for the current command list".to_string(),
    }
}

fn help_argv(subcommand: Option<&str>) -> Vec<String> {
    match subcommand {
        Some(subcommand) => vec![
            "marqdo".to_string(),
            subcommand.to_string(),
            "--help".to_string(),
        ],
        None => vec!["marqdo".to_string(), "--help".to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Debug, Parser)]
    #[command(name = "demo")]
    struct Demo {
        #[command(subcommand)]
        command: DemoCommand,
    }

    #[derive(Debug, clap::Subcommand)]
    enum DemoCommand {
        Call { file: String, function: String },
    }

    fn parse_error(argv: &[&str]) -> clap::Error {
        Demo::try_parse_from(argv).unwrap_err()
    }

    #[test]
    fn joined_target_becomes_an_actionable_split_suggestion() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("demo.mq.md");
        std::fs::write(&file, "# demo\n").unwrap();
        let joined = format!("{}#fun", file.display());
        let argv = ["demo".to_string(), "call".to_string(), joined];
        let diagnostic = call_joined_target(
            Some("call"),
            argv.get(2..).unwrap(),
            "Usage: demo call <FILE> <FUNCTION>",
        )
        .expect("joined target");
        assert_eq!(diagnostic.code, "cli.call.invalid_target");
        let guidance = diagnostic.guidance().expect("guidance");
        assert_eq!(guidance.retry, RetrySafety::Conditional);
        let inspect = guidance
            .suggestions
            .iter()
            .find(|suggestion| matches!(suggestion, Suggestion::Inspect { argv: Some(_), .. }))
            .expect("inspect argv");
        assert_eq!(
            inspect.argv().unwrap(),
            [
                "marqdo".to_string(),
                "inspect".to_string(),
                file.to_str().unwrap().to_string(),
                "--signature".to_string(),
            ]
        );
    }

    #[test]
    fn missing_argument_has_real_usage_and_help_command() {
        let error = parse_error(&["demo", "call"]);
        let diagnostic = diagnose(&error, &[OsString::from("demo"), OsString::from("call")]);
        assert_eq!(diagnostic.code, CLI_MISSING_ARGUMENT);
        assert!(diagnostic.hints.iter().any(|hint| hint.contains("Usage:")));
        let guidance = diagnostic.guidance().expect("guidance");
        assert_eq!(
            guidance.suggestions[0].argv().unwrap(),
            [
                "marqdo".to_string(),
                "call".to_string(),
                "--help".to_string()
            ]
        );
    }

    #[test]
    fn clap_help_is_not_a_failure() {
        let error = parse_error(&["demo", "call", "--help"]);
        assert!(matches!(
            error.kind(),
            ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        ));
    }
}
