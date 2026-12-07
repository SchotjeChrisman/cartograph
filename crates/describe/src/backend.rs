//! Running an agent CLI as a child process: the prompt goes to stdin, the reply comes from
//! stdout, so no HTTP client or API key handling lives here.

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug)]
pub enum BackendError {
    /// The program could not be started, usually because it is not installed.
    Spawn {
        program: String,
        source: std::io::Error,
    },
    /// Talking to the running program failed.
    Io(std::io::Error),
    /// The program ran and exited unsuccessfully.
    Failed {
        program: String,
        status: Option<i32>,
        stderr: String,
    },
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackendError::Spawn { program, source } => {
                write!(formatter, "cannot start `{program}`: {source}")
            }
            BackendError::Io(error) => write!(formatter, "agent io error: {error}"),
            BackendError::Failed {
                program,
                status,
                stderr,
            } => match status {
                Some(code) => write!(formatter, "`{program}` exited with status {code}: {stderr}"),
                None => write!(formatter, "`{program}` was killed by a signal: {stderr}"),
            },
        }
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BackendError::Spawn { source, .. } => Some(source),
            BackendError::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// What a finished program printed and how it exited.
pub(crate) struct ProgramOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ProgramOutput {
    pub(crate) fn failure(&self, program: &str) -> BackendError {
        BackendError::Failed {
            program: program.to_string(),
            status: self.status.code(),
            stderr: String::from_utf8_lossy(&self.stderr).trim().to_string(),
        }
    }
}

/// Runs `program` with `input` on stdin, in `folder` when given, and waits for it.
pub(crate) fn run_program(
    program: &str,
    args: &[String],
    folder: Option<&Path>,
    input: &str,
) -> Result<ProgramOutput, BackendError> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    let mut child = command.spawn().map_err(|source| BackendError::Spawn {
        program: program.to_string(),
        source,
    })?;
    let mut stdin = child.stdin.take().expect("stdin was requested as a pipe");
    // Written from a thread so a program that prints before it finishes reading cannot
    // deadlock against a full pipe.
    let (write_result, output) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input.as_bytes()));
        let output = child.wait_with_output();
        (writer.join().expect("stdin writer does not panic"), output)
    });
    let output = output.map_err(BackendError::Io)?;
    // A failed exit explains itself; after a clean exit a broken pipe just means the program
    // stopped reading early.
    if let Err(error) = write_result
        && output.status.success()
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(BackendError::Io(error));
    }
    Ok(ProgramOutput {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(program: &str, args: &[&str], input: &str) -> Result<ProgramOutput, BackendError> {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        run_program(program, &args, None, input)
    }

    #[test]
    fn the_input_goes_to_stdin_and_the_output_comes_from_stdout() {
        let output = run("cat", &[], "hello agent").unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"hello agent");
    }

    #[test]
    fn a_failing_program_reports_its_status_and_stderr() {
        let output = run("sh", &["-c", "echo boom >&2; exit 3"], "x").unwrap();
        match output.failure("sh") {
            BackendError::Failed { status, stderr, .. } => {
                assert_eq!(status, Some(3));
                assert_eq!(stderr, "boom");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn the_program_runs_in_the_given_folder() {
        let output = run_program("pwd", &[], Some(Path::new("/")), "").unwrap();
        assert_eq!(output.stdout, b"/\n");
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        assert!(matches!(
            run("cartograph-no-such-agent", &[], "x"),
            Err(BackendError::Spawn { .. })
        ));
    }
}
