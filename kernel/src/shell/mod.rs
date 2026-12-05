//! Interactive command-line shell.
//!
//! ```text
//! Keyboard / serial ─► input queue ─► line editor ─► parser ─► validation
//!                                                                 │
//!                         output ◄─ command handler ◄─ confirmation (if required)
//! ```
//!
//! The shell uses only fixed-size buffers, so it keeps working when the heap
//! is unavailable or exhausted.

pub mod autocomplete;
pub mod commands;
pub mod history;
pub mod parser;

use crate::fixed::FixedString;
use crate::input::{self, Key};
use crate::logger::{self, Level, Subsystem};
use crate::{print, println};
use autocomplete::Completion;
use history::History;
use parser::MAX_LINE_LENGTH;

const PROMPT: &str = "psydian> ";

type Line = FixedString<MAX_LINE_LENGTH>;

/// What happened to a submitted line. Returned by [`Shell::execute`] so the
/// behaviour can be tested without inspecting console output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The line was blank.
    Empty,
    /// The command ran and succeeded.
    Executed,
    /// The line could not be parsed.
    ParseError,
    /// No command has this name.
    UnknownCommand,
    /// The command exists but was given a wrong number of arguments.
    InvalidArguments,
    /// The user did not confirm a command that requires confirmation.
    Cancelled,
    /// The command ran and reported an error.
    Failed,
}

pub struct Shell {
    /// The line being edited.
    line: Line,
    history: History,
    /// Commands from the latest AI answer, for `run <n>`.
    suggested: commands::Suggested,
}

impl Shell {
    pub const fn new() -> Self {
        Self {
            line: FixedString::new(),
            history: History::new(),
            suggested: commands::Suggested::new(),
        }
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// Runs the shell forever: prompt, read a line, execute it.
    pub fn run(&mut self) -> ! {
        println!();
        println!(
            "PsyDian OS v{} - AI-assisted operating system prototype",
            env!("CARGO_PKG_VERSION")
        );
        println!("Type 'help' to list the available commands.");
        println!();

        loop {
            print!("{}", PROMPT);
            let line = self.read_line(true);
            self.history.push(line.as_str());
            self.execute(line.as_str());
        }
    }

    /// Reads one line with editing. `interactive` enables history browsing
    /// and tab completion (off while answering a yes/no question).
    fn read_line(&mut self, interactive: bool) -> Line {
        self.line.clear();
        self.history.reset_cursor();

        loop {
            match input::read_key() {
                Key::Char(c) => {
                    // A full line ignores further characters instead of
                    // silently dropping the end of a command.
                    if self.line.push(c) {
                        print!("{}", c);
                    }
                }
                Key::Backspace => {
                    if self.line.pop().is_some() {
                        print!("\u{8}");
                    }
                }
                Key::Enter => {
                    println!();
                    return self.line;
                }
                Key::Interrupt => {
                    println!("^C");
                    self.line.clear();
                    return self.line;
                }
                Key::ClearScreen => {
                    crate::console::clear();
                    print!("{}{}", PROMPT, self.line);
                }
                Key::Tab if interactive => self.complete(),
                Key::Up if interactive => {
                    if let Some(entry) = self.history.previous() {
                        let entry = Line::from_str_truncated(entry);
                        self.replace_line(entry.as_str());
                    }
                }
                Key::Down if interactive => {
                    let entry = Line::from_str_truncated(self.history.next().unwrap_or(""));
                    self.replace_line(entry.as_str());
                }
                // No cursor movement inside the line yet.
                _ => {}
            }
        }
    }

    /// Replaces the edited line on screen and in the buffer.
    fn replace_line(&mut self, text: &str) {
        for _ in 0..self.line.as_str().chars().count() {
            print!("\u{8}");
        }
        self.line.clear();
        self.line.push_str(text);
        print!("{}", self.line);
    }

    /// Tab: completes the command name (also after `help `).
    fn complete(&mut self) {
        let typed = self.line;
        let typed = typed.as_str();
        let (head, word) = match typed.strip_prefix("help ") {
            Some(argument) => ("help ", argument),
            None => ("", typed),
        };
        if word.contains(' ') {
            return; // arguments of other commands are free text
        }

        let completed = match autocomplete::complete(word, commands::names()) {
            Completion::NoMatch => return,
            Completion::Unique(name) => {
                let mut line = Line::new();
                line.push_str(head);
                line.push_str(name);
                line.push(' ');
                line
            }
            Completion::Ambiguous { common_prefix, .. } => {
                if common_prefix.len() == word.len() {
                    // Nothing more to add: show the choices instead.
                    println!();
                    for name in commands::names().filter(|name| name.starts_with(word)) {
                        print!("{}  ", name);
                    }
                    println!();
                    print!("{}{}", PROMPT, typed);
                    return;
                }
                let mut line = Line::new();
                line.push_str(head);
                line.push_str(common_prefix);
                line
            }
        };
        self.replace_line(completed.as_str());
    }

    /// Asks a yes/no question. Only an explicit "y" or "yes" counts as yes.
    fn confirm(&mut self, warning: &str) -> bool {
        println!("[WARN] {}", warning);
        print!("Proceed? [y/N] ");
        let answer = self.read_line(false);
        let answer = answer.as_str().trim();
        answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes")
    }

    /// Parses, validates and runs one command line.
    ///
    /// Every command, whoever suggests it (typed by the user or picked from
    /// an AI answer with `run`), goes through this single path, so validation
    /// and confirmation cannot be bypassed.
    pub fn execute(&mut self, line: &str) -> Outcome {
        let command = match parser::parse(line) {
            Ok(Some(command)) => command,
            Ok(None) => return Outcome::Empty,
            Err(err) => {
                println!("[ERROR] Invalid command: {}.", err);
                logger::record(
                    Level::Warn,
                    Subsystem::Shell,
                    "CMD-001",
                    format_args!("Invalid command: {}", err),
                );
                return Outcome::ParseError;
            }
        };

        let Some(entry) = commands::find(command.name) else {
            println!("[ERROR] Unknown command: {}", command.name);
            println!("Type 'help' to list the available commands.");
            logger::record(
                Level::Warn,
                Subsystem::Shell,
                "CMD-001",
                format_args!("Unknown command: {}", command.name),
            );
            return Outcome::UnknownCommand;
        };

        let arg_count = command.arg_count();
        if arg_count < entry.min_args || arg_count > entry.max_args {
            println!("[ERROR] Invalid command arguments.");
            println!("Usage: {}", entry.usage);
            logger::record(
                Level::Warn,
                Subsystem::Shell,
                "CMD-002",
                format_args!("Invalid arguments for '{}'", entry.name),
            );
            return Outcome::InvalidArguments;
        }

        if let Some(warning) = entry.confirmation {
            if !self.confirm(warning) {
                println!("Cancelled.");
                logger::record(
                    Level::Info,
                    Subsystem::Shell,
                    "CMD-004",
                    format_args!("Command '{}' cancelled at confirmation", entry.name),
                );
                return Outcome::Cancelled;
            }
        }

        match (entry.handler)(self, &command) {
            Ok(()) => {
                logger::record(
                    Level::Info,
                    Subsystem::Shell,
                    "CMD-010",
                    format_args!("Command executed: {}", entry.name),
                );
                Outcome::Executed
            }
            Err(commands::CommandError::Cancelled) => {
                println!("Cancelled.");
                logger::record(
                    Level::Info,
                    Subsystem::Shell,
                    "CMD-004",
                    format_args!("Command '{}' cancelled at confirmation", entry.name),
                );
                Outcome::Cancelled
            }
            Err(err) => {
                println!("[ERROR] {}", err);
                if matches!(err, commands::CommandError::InvalidArguments(_)) {
                    println!("Usage: {}", entry.usage);
                }
                logger::record(
                    Level::Warn,
                    Subsystem::Shell,
                    "CMD-003",
                    format_args!("Command '{}' failed: {}", entry.name, err),
                );
                Outcome::Failed
            }
        }
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
fn type_text(text: &str) {
    for c in text.chars() {
        input::push_key(Key::from_char(c).expect("test input must be typable"));
    }
}

#[test_case]
fn blank_line_does_nothing() {
    let mut shell = Shell::new();
    assert_eq!(shell.execute(""), Outcome::Empty);
    assert_eq!(shell.execute("    "), Outcome::Empty);
}

#[test_case]
fn valid_commands_execute() {
    let mut shell = Shell::new();
    for line in ["help", "help meminfo", "info", "meminfo", "uptime", "echo hi there", "history", "logs 3 warn"] {
        assert_eq!(shell.execute(line), Outcome::Executed);
    }
}

#[test_case]
fn unknown_command_is_reported() {
    let mut shell = Shell::new();
    assert_eq!(shell.execute("xyz"), Outcome::UnknownCommand);
    // Commands are case-sensitive and never matched by prefix.
    assert_eq!(shell.execute("HELP"), Outcome::UnknownCommand);
    assert_eq!(shell.execute("hel"), Outcome::UnknownCommand);
}

#[test_case]
fn malformed_input_is_rejected() {
    let mut shell = Shell::new();
    assert_eq!(shell.execute("echo \"unterminated"), Outcome::ParseError);
    assert_eq!(shell.execute("help;shutdown"), Outcome::ParseError);
}

#[test_case]
fn wrong_argument_count_is_rejected() {
    let mut shell = Shell::new();
    assert_eq!(shell.execute("meminfo now"), Outcome::InvalidArguments);
    assert_eq!(shell.execute("help a b"), Outcome::InvalidArguments);
    assert_eq!(shell.execute("ai"), Outcome::InvalidArguments);
    // More words than the parser stores still count against a command's limit.
    assert_eq!(
        shell.execute("uptime 1 2 3 4 5 6 7 8 9"),
        Outcome::InvalidArguments
    );
    assert_eq!(
        shell.execute("logs 1 2 3 4 5 6 7 8 9 10"),
        Outcome::InvalidArguments
    );
}

#[test_case]
fn long_free_text_commands_are_accepted() {
    let mut shell = Shell::new();
    assert_eq!(
        shell.execute("echo one two three four five six seven eight nine ten"),
        Outcome::Executed
    );
    with_short_ai_timeouts(|| {
        input::clear();
        let frames = crate::protocol::frames_sent();
        // Ten words: before the fix this failed in the parser and never left the kernel.
        assert_eq!(
            shell.execute("ai why did my kernel heap allocation fail so badly today"),
            Outcome::Failed
        );
        assert_eq!(crate::protocol::frames_sent(), frames + 1);
    });
}

#[test_case]
fn bad_argument_values_fail_cleanly() {
    let mut shell = Shell::new();
    assert_eq!(shell.execute("help nosuchcommand"), Outcome::Failed);
    assert_eq!(shell.execute("logs verbose"), Outcome::Failed);
    assert_eq!(shell.execute("logs 0"), Outcome::Failed);
}

/// Delivers a frame to the kernel as the AI Bridge would: byte by byte over
/// the serial input. `{id}` in `body` is replaced with the id the next AI
/// request will get.
#[cfg(test)]
fn bridge_sends(body: &str) {
    use core::fmt::Write;
    let id = crate::protocol::peek_next_request_id();
    let mut frame: crate::fixed::FixedString<1024> = crate::fixed::FixedString::new();
    let mut parts = body.split("{id}");
    frame.push_str("\r@PSY ");
    frame.push_str(parts.next().unwrap_or(""));
    for part in parts {
        let _ = write!(frame, "{}", id);
        frame.push_str(part);
    }
    frame.push('\n');
    for byte in frame.as_str().bytes() {
        input::serial::handle_byte(byte);
    }
}

/// Runs `f` with short reply timeouts so failing paths do not slow the suite.
#[cfg(test)]
fn with_short_ai_timeouts(f: impl FnOnce()) {
    use crate::protocol::inbound;
    inbound::set_timeouts(300, 300);
    f();
    inbound::set_timeouts(inbound::DEFAULT_BRIDGE_TIMEOUT_MS, inbound::DEFAULT_NO_BRIDGE_TIMEOUT_MS);
}

#[test_case]
fn ai_request_is_sent_and_failure_does_not_break_the_shell() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        let frames = crate::protocol::frames_sent();
        assert_eq!(shell.execute("ai why did the kernel panic?"), Outcome::Failed);
        // The request left the kernel as a protocol frame ...
        assert_eq!(crate::protocol::frames_sent(), frames + 1);
        // ... and with no answer arriving, the shell simply carries on.
        assert_eq!(shell.execute("help"), Outcome::Executed);
    });
}

#[test_case]
fn ai_answer_from_the_bridge_is_shown() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        let received = crate::protocol::inbound::frames_received();
        bridge_sends(
            r#"{"type":"ai_response","version":1,"id":"{id}","payload":{"summary":"The heap is too small for this request.","suggestions":["Run meminfo"],"commands":["meminfo"],"requiresConfirmation":false}}"#,
        );
        // The frame bytes never reached the shell as keystrokes.
        assert_eq!(input::pending(), 1); // only the leading line break
        input::clear();
        assert_eq!(shell.execute("ai why did the heap allocation fail?"), Outcome::Executed);
        assert_eq!(crate::protocol::inbound::frames_received(), received + 1);
    });
}

#[test_case]
fn no_empty_command_line_is_left_after_an_answer() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        // The answer arrives in one burst with the bridge's leading line
        // break, which is queued as an Enter key.
        bridge_sends(
            r#"{"type":"ai_response","version":1,"id":"{id}","payload":{"summary":"Done.","suggestions":[],"commands":[],"requiresConfirmation":false}}"#,
        );
        assert_eq!(input::pending(), 1);
        assert_eq!(shell.execute("ai hello"), Outcome::Executed);
        // Nothing is left for the shell, so it shows exactly one prompt.
        assert_eq!(input::pending(), 0);
    });
}

#[test_case]
fn ai_bridge_errors_and_invalid_answers_fail_cleanly() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        bridge_sends(
            r#"{"type":"error","version":1,"id":"{id}","payload":{"code":"AI_TIMEOUT","message":"The AI service request timed out."}}"#,
        );
        input::clear();
        assert_eq!(shell.execute("ai hello"), Outcome::Failed);

        bridge_sends(r#"{"type":"ai_response","version":1,"id":"{id}","payload":{"summary":""}}"#);
        input::clear();
        assert_eq!(shell.execute("ai hello again"), Outcome::Failed);
        // The rejected answer is logged as AI-003, then the failed command.
        let len = crate::logger::history_len();
        assert_eq!(crate::logger::history_get(len - 2).unwrap().code, "AI-003");
        assert_eq!(crate::logger::history_get(len - 1).unwrap().code, "CMD-003");

        assert_eq!(shell.execute("help"), Outcome::Executed);
    });
}

#[test_case]
fn ai_wait_can_be_cancelled() {
    with_short_ai_timeouts(|| {
        crate::protocol::inbound::set_timeouts(60_000, 60_000);
        let mut shell = Shell::new();
        input::clear();
        type_text("\u{3}"); // Ctrl+C already waiting
        let started = crate::time::uptime_ms();
        assert_eq!(shell.execute("ai never answered"), Outcome::Failed);
        assert!(crate::time::uptime_ms() - started < 5_000);
    });
}

/// Asks the shell a question and has the bridge answer it with `commands`.
#[cfg(test)]
fn answer_with_commands(shell: &mut Shell, commands: &str, requires_confirmation: bool) {
    let mut body: crate::fixed::FixedString<512> = crate::fixed::FixedString::new();
    body.push_str(r#"{"type":"ai_response","version":1,"id":"{id}","payload":{"summary":"Try these.","commands":["#);
    body.push_str(commands);
    body.push_str(r#"],"requiresConfirmation":"#);
    body.push_str(if requires_confirmation { "true" } else { "false" });
    body.push_str("}}");
    bridge_sends(body.as_str());
    input::clear();
    assert_eq!(shell.execute("ai what should I check?"), Outcome::Executed);
}

#[cfg(test)]
fn last_log_code() -> &'static str {
    let len = crate::logger::history_len();
    crate::logger::history_get(len - 1).unwrap().code
}

#[test_case]
fn suggested_commands_run_only_through_run() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        assert_eq!(shell.execute("run"), Outcome::Executed); // lists nothing
        assert_eq!(shell.execute("run 1"), Outcome::Failed); // nothing to run yet

        let executed = crate::logger::count(Level::Info);
        answer_with_commands(&mut shell, r#""meminfo","diag last""#, false);
        // Receiving the answer ran nothing: only the `ai` command itself.
        assert_eq!(crate::logger::count(Level::Info), executed + 1);
        assert_eq!(shell.suggested.len(), 2);

        assert_eq!(shell.execute("run"), Outcome::Executed);
        // A safe suggestion runs straight away, through the normal path.
        assert_eq!(shell.execute("run 1"), Outcome::Executed);
        let len = crate::logger::history_len();
        assert_eq!(crate::logger::history_get(len - 3).unwrap().code, "AI-010");
        assert_eq!(crate::logger::history_get(len - 2).unwrap().code, "CMD-010"); // meminfo
        assert_eq!(crate::logger::history_get(len - 1).unwrap().code, "CMD-010"); // run

        assert_eq!(shell.execute("run 0"), Outcome::Failed);
        assert_eq!(shell.execute("run 3"), Outcome::Failed);
        assert_eq!(shell.execute("run one"), Outcome::Failed);
        assert_eq!(shell.execute("run 1 2"), Outcome::InvalidArguments);

        // A new question throws the old suggestions away, even if it fails.
        assert_eq!(shell.execute("ai unanswered"), Outcome::Failed);
        assert!(shell.suggested.is_empty());
        assert_eq!(shell.execute("run 1"), Outcome::Failed);
    });
}

#[test_case]
fn dangerous_suggestions_are_blocked_or_confirmed() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        answer_with_commands(&mut shell, r#""panic-test","shutdown","rm -rf /""#, false);

        // Destructive: never runs, not even with a "y" waiting.
        let panics = crate::logger::count(Level::Panic);
        type_text("y\n");
        assert_eq!(shell.execute("run 1"), Outcome::Failed);
        input::clear();
        let len = crate::logger::history_len();
        assert_eq!(crate::logger::history_get(len - 2).unwrap().code, "AI-011");
        assert_eq!(crate::logger::count(Level::Panic), panics);

        // Privileged: asks first; anything but "y" keeps the system running.
        type_text("\n");
        assert_eq!(shell.execute("run 2"), Outcome::Cancelled);
        type_text("no\n");
        assert_eq!(shell.execute("run 2"), Outcome::Cancelled);
        let len = crate::logger::history_len();
        assert_eq!(crate::logger::history_get(len - 2).unwrap().code, "AI-012");
        assert_eq!(last_log_code(), "CMD-004");

        // Not a PsyDian command at all.
        assert_eq!(shell.execute("run 3"), Outcome::Failed);
    });
}

#[test_case]
fn confirmation_requested_by_the_answer_is_honoured() {
    with_short_ai_timeouts(|| {
        let mut shell = Shell::new();
        input::clear();
        answer_with_commands(&mut shell, r#""uptime""#, true);
        // Even a safe command waits for a yes when the answer asks for it.
        type_text("n\n");
        assert_eq!(shell.execute("run 1"), Outcome::Cancelled);
        type_text("y\n");
        assert_eq!(shell.execute("run 1"), Outcome::Executed);

        // A sensitive suggestion (it would send data out) also asks.
        answer_with_commands(&mut shell, r#""ai tell me more""#, false);
        type_text("n\n");
        assert_eq!(shell.execute("run 1"), Outcome::Cancelled);
        assert_eq!(shell.suggested.len(), 1);
    });
}

#[test_case]
fn recoverable_faults_produce_diagnostics_and_return() {
    let mut shell = Shell::new();
    input::clear();

    let reported = crate::diagnostics::total_reported();
    type_text("y\n");
    assert_eq!(shell.execute("fault-test breakpoint"), Outcome::Executed);
    assert_eq!(crate::diagnostics::total_reported(), reported + 1);
    assert_eq!(crate::diagnostics::last().unwrap().code, "EXC-003");

    type_text("yes\n");
    assert_eq!(shell.execute("fault-test heap"), Outcome::Executed);
    let record = crate::diagnostics::last().unwrap();
    assert_eq!(record.code, "MEM-003");
    assert_eq!(record.severity, Level::Error);
    assert_eq!(record.message, "Heap allocation failed");
    assert!(record.context_value("size").is_some());

    type_text("y\n");
    assert_eq!(shell.execute("fault-test nonsense"), Outcome::Failed);
    type_text("n\n");
    assert_eq!(shell.execute("fault-test page-fault"), Outcome::Cancelled);
    assert_eq!(shell.execute("fault-test"), Outcome::InvalidArguments);
}

#[test_case]
fn diag_command_shows_and_resends_records() {
    let mut shell = Shell::new();
    input::clear();
    type_text("y\n");
    assert_eq!(shell.execute("fault-test breakpoint"), Outcome::Executed);

    assert_eq!(shell.execute("diag"), Outcome::Executed);
    assert_eq!(shell.execute("diag list"), Outcome::Executed);
    assert_eq!(shell.execute("diag last"), Outcome::Executed);

    let frames = crate::protocol::frames_sent();
    assert_eq!(shell.execute("diag send last"), Outcome::Executed);
    assert_eq!(crate::protocol::frames_sent(), frames + 1);

    assert_eq!(shell.execute("diag 999999"), Outcome::Failed);
    assert_eq!(shell.execute("diag bogus"), Outcome::Failed);
    assert_eq!(shell.execute("diag send"), Outcome::Failed);
}

#[test_case]
fn destructive_command_needs_explicit_yes() {
    let mut shell = Shell::new();
    input::clear();
    // Just pressing Enter means "no".
    type_text("\n");
    assert_eq!(shell.execute("panic-test"), Outcome::Cancelled);
    type_text("n\n");
    assert_eq!(shell.execute("panic-test"), Outcome::Cancelled);
    type_text("maybe\n");
    assert_eq!(shell.execute("panic-test"), Outcome::Cancelled);
}

#[test_case]
fn line_editing_and_history_recall() {
    let mut shell = Shell::new();
    input::clear();

    // Typing with a correction: "helx" <backspace> "p".
    type_text("helx");
    input::push_key(Key::Backspace);
    type_text("p\n");
    let line = shell.read_line(true);
    assert_eq!(line, "help");
    shell.history.push(line.as_str());

    // Up recalls it, Down returns to an empty line.
    input::push_key(Key::Up);
    type_text("\n");
    assert_eq!(shell.read_line(true), "help");
    input::push_key(Key::Up);
    input::push_key(Key::Down);
    type_text("\n");
    assert_eq!(shell.read_line(true), "");
}

#[test_case]
fn tab_completes_command_names() {
    let mut shell = Shell::new();
    input::clear();

    type_text("mem\t\n");
    assert_eq!(shell.read_line(true), "meminfo ");

    type_text("help pan\t\n");
    assert_eq!(shell.read_line(true), "help panic-test ");

    // Ambiguous ("help", "history"): the line is left as typed.
    type_text("h\t\n");
    assert_eq!(shell.read_line(true), "h");
}

#[test_case]
fn ctrl_c_abandons_the_line() {
    let mut shell = Shell::new();
    input::clear();
    type_text("shutdown");
    input::push_key(Key::Interrupt);
    assert_eq!(shell.read_line(true), "");
}

#[test_case]
fn long_line_is_read_completely() {
    let mut shell = Shell::new();
    input::clear();
    // Fits both the input queue and the line buffer.
    for _ in 0..MAX_LINE_LENGTH - 8 {
        type_text("a");
    }
    type_text("\n");
    assert_eq!(shell.read_line(true).len(), MAX_LINE_LENGTH - 8);
}
