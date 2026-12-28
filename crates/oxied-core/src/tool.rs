//! Runs a program that takes a text and gives another one back. It gets no
//! window, is stopped when it takes too long, and what it prints is limited.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::source::Progress;

/// The usual line for it in `ox.ini`.
pub const USUAL: &str = "dprint fmt --config \"{config}\" --stdin \"{name}\"";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub program: String,
    pub args: Vec<String>,
    /// Never that of the file, whose settings could be anybody's.
    pub folder: PathBuf,
}

impl Tool {
    /// From a line with quotes around what has blanks. `{name}` stands for a
    /// name with the ending of the language, `{config}` for the file with the
    /// settings of the tool. They are put in last, so they are never split.
    pub fn parse(line: &str, name: &str, config: &Path) -> Option<Self> {
        let (mut parts, mut quoted) = (Vec::new(), false);
        let mut part: Option<String> = None;
        for c in line.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    part.get_or_insert_default();
                }
                _ if c.is_whitespace() && !quoted => parts.extend(part.take()),
                _ => part.get_or_insert_default().push(c),
            }
        }
        parts.extend(part);
        let config_text = config.to_string_lossy();
        let put = |part: String| {
            part.replace("{name}", name)
                .replace("{config}", &config_text)
        };
        let mut parts = parts.into_iter().map(put);
        Some(Self {
            program: parts.next().filter(|program| !program.is_empty())?,
            args: parts.collect(),
            folder: config.parent()?.to_path_buf(),
        })
    }

    /// What it is called in messages.
    fn name(&self) -> String {
        let name = Path::new(&self.program).file_stem();
        name.map_or_else(
            || self.program.clone(),
            |name| name.to_string_lossy().into(),
        )
    }

    fn start(&self) -> io::Result<Child> {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .current_dir(&self.folder)
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn()
    }

    /// Gives it the text and waits for the answer.
    pub fn run(
        &self,
        text: String,
        most: u64,
        wait: Duration,
        progress: &Progress,
    ) -> Result<String, String> {
        let name = self.name();
        let mut child = self.start().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                format!("{name} is not installed; see FORMATTING in README.txt")
            }
            _ => format!("{name} does not start: {error}"),
        })?;
        if let Some(mut input) = child.stdin.take() {
            // It may stop reading at any time; then its answer tells why.
            thread::spawn(move || input.write_all(text.as_bytes()));
        }
        let (output, errors) = (
            read(child.stdout.take(), most),
            read(child.stderr.take(), 1 << 16),
        );
        let start = Instant::now();
        let status = loop {
            let stop = if progress.cancel.load(Ordering::Relaxed) {
                Some("it was stopped".to_string())
            } else if start.elapsed() > wait {
                let seconds = wait.as_secs_f32();
                Some(format!("{name} gave no answer in {seconds} seconds"))
            } else {
                None
            };
            if let Some(why) = stop {
                let _ = child.kill();
                let _ = child.wait();
                return Err(why);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                Err(error) => return Err(format!("{name}: {error}")),
            }
        };
        // A program that it started may still hold them open.
        let rest = Duration::from_secs(5);
        let output = output.recv_timeout(rest).unwrap_or_default();
        let errors = errors.recv_timeout(rest).unwrap_or_default();
        if !status.success() {
            return Err(format!("{name}: {}", first(&errors, status.code())));
        }
        if output.len() as u64 > most {
            return Err(format!("{name} gave back too much"));
        }
        String::from_utf8(output).map_err(|_| format!("{name} gave back no UTF-8"))
    }
}

/// Reads up to one byte more than allowed, on a thread.
fn read(from: Option<impl Read + Send + 'static>, most: u64) -> Receiver<Vec<u8>> {
    let (send, receive) = channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(from) = from {
            let mut from = from.take(most + 1);
            let _ = from.read_to_end(&mut bytes);
            // The program must not wait for the rest to be read.
            let _ = io::copy(&mut from.into_inner(), &mut io::sink());
        }
        let _ = send.send(bytes);
    });
    receive
}

/// What a program says about its failure, short enough for one line.
fn first(errors: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(errors);
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let text: Vec<&str> = lines.take(3).collect();
    let clean = text.join(" ").replace(|c: char| c.is_control(), " ");
    if clean.is_empty() {
        return match code {
            Some(code) => format!("it failed with the code {code}"),
            None => "it failed".into(),
        };
    }
    let short: String = clean.chars().take(300).collect();
    if short.len() < clean.len() {
        return short + "…";
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_split_once() {
        let config = Path::new("C:\\a b\\dprint.json");
        let tool = Tool::parse(USUAL, "text.ts", config).unwrap();
        assert_eq!(tool.program, "dprint");
        assert_eq!(
            tool.args,
            [
                "fmt",
                "--config",
                "C:\\a b\\dprint.json",
                "--stdin",
                "text.ts"
            ]
        );
        assert_eq!(tool.folder, Path::new("C:\\a b"));
        let tool = Tool::parse(" \"C:\\x y\\z.exe\"  a\" \"b \"\" {name}", "\" c", config).unwrap();
        assert_eq!(tool.program, "C:\\x y\\z.exe");
        assert_eq!(tool.args, ["a b", "", "\" c"]);
        assert_eq!(tool.name(), "z");
        assert_eq!(Tool::parse("  ", "", config), None);
    }

    #[cfg(windows)]
    fn run(line: &str, text: &str, most: u64, wait: u64) -> Result<String, String> {
        let config = std::env::temp_dir().join("dprint.json");
        let tool = Tool::parse(line, "text.ts", &config).unwrap();
        let wait = Duration::from_millis(wait);
        tool.run(text.into(), most, wait, &Progress::default())
    }

    #[cfg(windows)]
    #[test]
    fn a_program_gives_an_answer_or_a_reason() {
        let long = "one\n".repeat(100_000);
        assert_eq!(run("findstr o", "a\r\no\r\n", 99, 20_000).unwrap(), "o\r\n");
        assert_eq!(
            run("findstr o", &long, 1 << 20, 20_000).unwrap().len(),
            400_000
        );
        assert_eq!(
            run("findstr o", &long, 1000, 20_000).unwrap_err(),
            "findstr gave back too much"
        );
        assert_eq!(
            run("findstr x", "a\n", 99, 20_000).unwrap_err(),
            "findstr: it failed with the code 1"
        );
        let why = run("cmd /c \"echo no good>&2& exit 3\"", "", 99, 20_000);
        assert_eq!(why.unwrap_err(), "cmd: no good");
        let why = run("no-such-program {name}", "", 99, 20_000).unwrap_err();
        assert!(why.starts_with("no-such-program is not installed"), "{why}");
        let start = Instant::now();
        let why = run("ping -n 30 127.0.0.1", "", 1 << 16, 200).unwrap_err();
        assert_eq!(why, "ping gave no answer in 0.2 seconds");
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
