//! A conversation with an AI service in the terminal.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{Value, json};

use crate::http::{self, Response};
use crate::provider::{Answer, Ending, Model, Provider, Usage, error_message};
use crate::sse::Events;
use crate::tls::{self, Connection, Transport};
use crate::wrap::Wrapper;

/// Most bytes of conversation that are sent along with a question. Everything is
/// sent again each time, so this also limits what a question can cost.
const MAX_CONVERSATION: usize = 256 * 1024;
/// Most bytes of an error page that are read.
const MAX_ERROR: usize = 64 * 1024;

/// What the chat needs from the system it runs on.
pub trait Host {
    type Transport: Transport;

    fn print(&mut self, text: &str);
    /// Waits for a line. `None` means that there will not be any more.
    fn read_line(&mut self, hidden: bool) -> Option<String>;
    /// The key that the operator gave to the system.
    fn key(&mut self) -> Option<String>;
    fn unix_time(&self) -> Option<u64>;
    fn columns(&self) -> usize;
    fn connect(&mut self, host: &str) -> Result<Self::Transport, String>;
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    /// The service does not accept the key.
    BadKey(String),
    Other(String),
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}

struct Chat<'h, H> {
    host: &'h mut H,
    provider: Provider,
    model: &'static Model,
    key: String,
    messages: Vec<Value>,
    usage: Usage,
    extra_root: Option<&'static [u8]>,
}

/// Runs a chat until the operator leaves it. Returns the exit code.
/// `extra_root` is an additional certificate authority, for tests.
pub fn run<H: Host>(host: &mut H, provider: Provider, extra_root: Option<&'static [u8]>) -> u8 {
    let mut chat = Chat {
        host,
        provider,
        model: &provider.models()[0],
        key: String::new(),
        messages: Vec::new(),
        usage: Usage::default(),
        extra_root,
    };
    chat.say(&format!(
        "{} on CLOS. Type a question, /help for the commands, or /exit for the CLOS shell.",
        provider.name()
    ));
    match chat.host.key() {
        Some(key) => chat.key = key,
        None => {
            if !chat.ask_for_key() {
                return 0;
            }
        }
    }
    while chat.prompt() {}
    0
}

impl<H: Host> Chat<'_, H> {
    /// Prints a message of the program itself.
    fn say(&mut self, text: &str) {
        let mut wrapper = Wrapper::new(self.host.columns());
        let mut text = wrapper.push(text);
        text.push_str(&wrapper.finish());
        text.push('\n');
        self.host.print(&text);
    }

    /// Returns whether there is a key now.
    fn ask_for_key(&mut self) -> bool {
        self.say(&format!(
            "\nThis needs an API key of yours, which you create at {}. Use of the service is \
             billed to your account there. The CLOS guide explains how to pass the key from a \
             file, so that you do not have to type it.",
            self.provider.console()
        ));
        loop {
            self.host.print("API key (hidden, empty to leave): ");
            let Some(line) = self.host.read_line(true) else {
                return false;
            };
            let key = line.trim();
            if key.is_empty() {
                return false;
            }
            if key.bytes().all(|byte| byte.is_ascii_graphic()) {
                self.key = key.to_string();
                return true;
            }
            self.say("A key has no spaces or special characters. Try again.");
        }
    }

    /// Handles one line. Returns whether the chat goes on.
    fn prompt(&mut self) -> bool {
        self.host.print("\n> ");
        let Some(line) = self.host.read_line(false) else {
            return false;
        };
        let line = line.trim();
        let Some(command) = line.strip_prefix('/') else {
            if !line.is_empty() {
                self.answer(line);
            }
            return true;
        };
        let (command, argument) = command.split_once(' ').unwrap_or((command, ""));
        match command {
            "exit" | "quit" => return false,
            "help" => self.help(),
            "new" => {
                self.messages.clear();
                self.say("The conversation starts over.");
            }
            "model" => self.choose_model(argument.trim()),
            "usage" => {
                let Usage { input, output } = self.usage;
                self.say(&format!(
                    "Since the chat started: {input} tokens sent and {output} received."
                ));
            }
            _ => self.say(&format!("There is no command /{command}. Try /help.")),
        }
        true
    }

    fn help(&mut self) {
        for (command, meaning) in [
            ("/new", "forget the conversation and start over"),
            ("/model", "show or choose the model"),
            ("/usage", "show how many tokens were used"),
            ("/exit", "go to the CLOS shell"),
            ("Ctrl+C", "stop the chat at any time"),
        ] {
            self.host.print(&format!("  {command:<10}{meaning}\n"));
        }
        self.say(&format!(
            "What you type is sent to {}. It cannot see your files or run commands.",
            self.provider.name()
        ));
    }

    fn choose_model(&mut self, name: &str) {
        let models = self.provider.models();
        if let Some(model) = models.iter().find(|model| model.name == name) {
            self.model = model;
            self.say(&format!("Now using {}.", model.id));
            return;
        }
        if !name.is_empty() {
            self.say(&format!("There is no model {name}."));
        }
        for model in models {
            let mark = if model == self.model { "*" } else { " " };
            let Model {
                name, description, ..
            } = model;
            self.host
                .print(&format!("{mark} {name:<10}{description}\n"));
        }
    }

    fn answer(&mut self, question: &str) {
        self.messages
            .push(json!({"role": "user", "content": question}));
        let result = self.exchange();
        if let Ok(Some(message)) = result {
            self.messages.push(message);
            return;
        }
        // Without an answer, the question must not stay in the conversation.
        self.messages.pop();
        match result {
            Err(Problem::BadKey(message)) => {
                self.say(&format!("The key was not accepted: {message}"));
                self.key.clear();
                if self.ask_for_key() {
                    self.say("Ask again, please.");
                }
            }
            Err(Problem::Other(message)) => self.say(&format!("It did not work: {message}.")),
            Ok(_) => {}
        }
    }

    /// Sends the conversation and shows the answer while it arrives. `None`
    /// means that there is nothing to add to the conversation.
    fn exchange(&mut self) -> Result<Option<Value>, Problem> {
        if self.key.is_empty() {
            return Err("there is no key. Leave with /exit and start again"
                .to_string()
                .into());
        }
        let body = self.provider.body(self.model, &self.messages).to_string();
        if body.len() > MAX_CONVERSATION {
            return Err("the conversation is too long. Start over with /new"
                .to_string()
                .into());
        }
        let time = self
            .host
            .unix_time()
            .ok_or("without a clock, the identity of the server cannot be verified")
            .map_err(String::from)?;
        let config = tls::configuration(time, self.extra_root).map_err(|e| e.to_string())?;
        let headers = self.provider.headers(&self.key);
        let mut lines: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        lines.push(("Connection", "close"));
        let host = self.provider.host();
        let request = http::request("POST", host, self.provider.path(), &lines, body.as_bytes())
            .ok_or("the key contains characters that are not allowed")
            .map_err(String::from)?;

        let transport = self.host.connect(host)?;
        let mut connection =
            Connection::open(transport, config, host).map_err(|error| error.to_string())?;
        connection
            .write_all(&request)
            .map_err(|error| error.to_string())?;
        self.read_answer(&mut connection)
    }

    fn read_answer(
        &mut self,
        connection: &mut Connection<H::Transport>,
    ) -> Result<Option<Value>, Problem> {
        let mut response = Response::new();
        let mut events = Events::default();
        let mut answer = Answer::new(self.provider);
        let mut wrapper = Wrapper::new(self.host.columns());
        let mut error_page = Vec::new();
        let mut result = Ok(());
        while !response.is_complete() && result.is_ok() {
            let data = connection.read().map_err(|error| error.to_string())?;
            let body = if data.is_empty() {
                response.finish().map(|()| Vec::new())
            } else {
                response.push(&data)
            };
            let body = body.map_err(|error| error.name().to_string())?;
            if response.has_head() && response.status != 200 {
                error_page.extend(body);
                if error_page.len() > MAX_ERROR {
                    break;
                }
                continue;
            }
            let received = events
                .push(&body)
                .map_err(|_| "the service sent too much".to_string())?;
            for data in received {
                match answer.add(&data) {
                    Ok(text) => self.host.print(&wrapper.push(&text)),
                    Err(message) => {
                        result = Err(Problem::Other(message));
                        break;
                    }
                }
            }
        }
        if response.status != 200 {
            return Err(explain(response.status, &error_page));
        }
        self.host.print(&wrapper.finish());
        self.host.print("\n");
        self.usage.input += answer.usage.input;
        self.usage.output += answer.usage.output;
        result?;
        match answer.ending {
            Some(Ending::Complete) => {}
            Some(Ending::TooLong) => self.say("(The answer reached its maximum length.)"),
            Some(Ending::Refused) => {
                self.say("(The service declined to answer this. The question was forgotten.)");
            }
            None => return Err("the answer was cut short".to_string().into()),
        }
        Ok(answer.into_message())
    }
}

/// Turns an error page into something that helps.
fn explain(status: u16, page: &[u8]) -> Problem {
    let message = serde_json::from_slice::<Value>(page)
        .map(|error| error_message(&error))
        .unwrap_or_else(|_| "it gave no reason".to_string());
    match status {
        401 => Problem::BadKey(message),
        429 => Problem::Other(format!(
            "the service asks to wait, or the account has no credit left ({message})"
        )),
        500.. => Problem::Other(format!(
            "the service has a problem of its own, try later ({status}: {message})"
        )),
        _ => Problem::Other(format!("the service answered {status}: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal with prepared input and no network.
    #[derive(Default)]
    struct Fake {
        input: Vec<&'static str>,
        output: String,
        key: Option<&'static str>,
        hosts: Vec<String>,
    }

    struct Nothing;

    impl Transport for Nothing {
        fn receive(&mut self, _: &mut [u8]) -> Result<usize, String> {
            Ok(0)
        }

        fn send(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }

    impl Host for Fake {
        type Transport = Nothing;

        fn print(&mut self, text: &str) {
            self.output.push_str(text);
        }

        fn read_line(&mut self, _: bool) -> Option<String> {
            (!self.input.is_empty()).then(|| self.input.remove(0).to_string())
        }

        fn key(&mut self) -> Option<String> {
            self.key.map(String::from)
        }

        fn unix_time(&self) -> Option<u64> {
            Some(1_797_984_000)
        }

        fn columns(&self) -> usize {
            80
        }

        fn connect(&mut self, host: &str) -> Result<Nothing, String> {
            self.hosts.push(host.to_string());
            Ok(Nothing)
        }
    }

    fn talk(key: Option<&'static str>, input: &[&'static str]) -> Fake {
        let mut host = Fake {
            input: input.to_vec(),
            key,
            ..Fake::default()
        };
        assert_eq!(run(&mut host, Provider::Claude, None), 0);
        host
    }

    #[test]
    fn commands_need_no_network() {
        let host = talk(
            Some("key"),
            &[
                "/help",
                "/model",
                "/model haiku",
                "/model x",
                "/usage",
                "/new",
                "/what",
                "",
                "/exit",
                "never read",
            ],
        );
        for text in [
            "/usage",
            "* opus",
            "claude-haiku-5-5",
            "no model x",
            "0 tokens",
            "starts over",
            "no command /what",
        ] {
            assert!(host.output.contains(text), "{text}");
        }
        assert!(host.hosts.is_empty());
        assert_eq!(host.input, ["never read"]);
    }

    #[test]
    fn a_key_is_asked_for_but_never_shown() {
        let host = talk(None, &["with space", "sk-very-secret", "/exit"]);
        assert!(host.output.contains("no spaces"));
        assert!(!host.output.contains("sk-very-secret"));
        let host = talk(None, &["", "question"]);
        assert_eq!(host.input, ["question"], "an empty key leaves the chat");
    }

    #[test]
    fn a_broken_connection_is_explained_and_the_question_is_forgotten() {
        let host = talk(Some("key"), &["hello", "/exit"]);
        assert_eq!(host.hosts, ["api.anthropic.com"]);
        assert!(host.output.contains("It did not work"), "{}", host.output);
        assert!(!host.output.contains("key:"));
    }

    #[test]
    fn errors_of_the_service_are_explained() {
        let page = br#"{"type":"error","error":{"type":"x","message":"invalid x-api-key"}}"#;
        assert_eq!(
            explain(401, page),
            Problem::BadKey("invalid x-api-key".into())
        );
        for (status, text) in [(429, "wait"), (529, "later"), (400, "400")] {
            let Problem::Other(message) = explain(status, b"<html>") else {
                panic!("{status}");
            };
            assert!(message.contains(text) && message.contains("no reason"));
        }
    }
}
