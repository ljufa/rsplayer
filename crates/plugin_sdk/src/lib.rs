//! Write `RSPlayer` plugins in Rust.
//!
//! Implement [`Plugin`] and call [`run`] from `main`. The SDK speaks the
//! protocol ([`rsplayer_plugin_api`]) on stdin and stdout, so a plugin must
//! not print to stdout itself: write logs to stderr (`eprintln!`), where
//! `RSPlayer` picks them up.
//!
//! ```no_run
//! use rsplayer_plugin_sdk::{Host, InitializeParams, Plugin, PlayerEvent};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn initialize(&mut self, _init: &InitializeParams, host: &Host) -> Result<(), String> {
//!         host.info("Hello plugin ready");
//!         Ok(())
//!     }
//!
//!     fn on_event(&mut self, event: PlayerEvent, _host: &Host) {
//!         eprintln!("{event:?}");
//!     }
//! }
//!
//! fn main() -> std::io::Result<()> {
//!     rsplayer_plugin_sdk::run(Hello)
//! }
//! ```

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};

pub use rsplayer_plugin_api as api;
pub use rsplayer_plugin_api::{InitializeParams, NotifyLevel, PlaybackState, PlayerEvent, Track};

use rsplayer_plugin_api::rpc::code;
use rsplayer_plugin_api::{API_VERSION, InitializeResult, Message, NotifyParams, method};

/// A plugin. Every method has a default that does nothing.
pub trait Plugin {
    /// Called once, before any event. `Err` reaches the host as a failed
    /// start; the host then restarts the plugin with a growing delay.
    fn initialize(&mut self, init: &InitializeParams, host: &Host) -> Result<(), String> {
        let _ = (init, host);
        Ok(())
    }

    /// A player event (plugins with the `event_listener` capability).
    fn on_event(&mut self, event: PlayerEvent, host: &Host) {
        let _ = (event, host);
    }

    /// The host stops the plugin, or closed its stdin. Return quickly: the
    /// host kills the process two seconds later.
    fn shutdown(&mut self) {}
}

/// Talks to `RSPlayer`. Cheap to clone and usable from any thread.
#[derive(Clone)]
pub struct Host {
    out: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl Host {
    fn new(out: impl Write + Send + 'static) -> Self {
        Self {
            out: Arc::new(Mutex::new(Box::new(out))),
        }
    }

    fn send(&self, message: &Message) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        writeln!(out, "{}", message.to_line())?;
        out.flush()
    }

    /// Show a notification in the web UI.
    pub fn notify(&self, level: NotifyLevel, message: impl Into<String>) -> io::Result<()> {
        self.send(&Message::notification(
            method::NOTIFY,
            &NotifyParams {
                level,
                message: message.into(),
            },
        ))
    }

    /// Show an info notification. Errors (the host went away) are ignored.
    pub fn info(&self, message: impl Into<String>) {
        let _ = self.notify(NotifyLevel::Info, message);
    }

    /// Show an error notification. Errors (the host went away) are ignored.
    pub fn error(&self, message: impl Into<String>) {
        let _ = self.notify(NotifyLevel::Error, message);
    }
}

/// Run `plugin` on stdin and stdout until the host stops it.
pub fn run(plugin: impl Plugin) -> io::Result<()> {
    run_with(io::stdin().lock(), io::stdout(), plugin)
}

/// Run `plugin` on the given streams (for tests).
pub fn run_with(input: impl BufRead, output: impl Write + Send + 'static, mut plugin: impl Plugin) -> io::Result<()> {
    let host = Host::new(output);
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message = match Message::parse(&line) {
            Ok(message) => message,
            Err(e) => {
                eprintln!("rsplayer plugin: unreadable message from the host: {e}");
                continue;
            }
        };
        match (message.method.as_deref(), message.id.clone()) {
            (Some(method::INITIALIZE), Some(id)) => {
                let answer = match message.params_as::<InitializeParams>() {
                    Err(e) => Message::error(id, code::INVALID_PARAMS, e.to_string()),
                    Ok(init) if init.api_version != API_VERSION => Message::error(
                        id,
                        code::INITIALIZE_FAILED,
                        format!("plugin speaks API version {API_VERSION}, host {}", init.api_version),
                    ),
                    Ok(init) => match plugin.initialize(&init, &host) {
                        Ok(()) => Message::result(id, &InitializeResult { api_version: API_VERSION }),
                        Err(e) => Message::error(id, code::INITIALIZE_FAILED, e),
                    },
                };
                host.send(&answer)?;
            }
            (Some(method::EVENT), None) => {
                // An event type newer than this SDK does not parse: skipped.
                if let Ok(event) = message.params_as::<PlayerEvent>() {
                    plugin.on_event(event, &host);
                }
            }
            (Some(method::SHUTDOWN), None) => break,
            (Some(other), Some(id)) => {
                host.send(&Message::error(id, code::METHOD_NOT_FOUND, format!("unknown method {other}")))?;
            }
            // Unknown notifications and answers: nothing to do.
            _ => {}
        }
    }
    plugin.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Collects what the plugin writes.
    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn messages(&self) -> Vec<Message> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|l| Message::parse(l).unwrap())
                .collect()
        }
    }

    #[derive(Default)]
    struct Recorder {
        events: Arc<Mutex<Vec<PlayerEvent>>>,
        shut_down: Arc<Mutex<bool>>,
        fail_with: Option<String>,
    }

    impl Plugin for Recorder {
        fn initialize(&mut self, init: &InitializeParams, host: &Host) -> Result<(), String> {
            if let Some(e) = &self.fail_with {
                return Err(e.clone());
            }
            host.info(format!("ready as {}", init.plugin_id));
            Ok(())
        }
        fn on_event(&mut self, event: PlayerEvent, _host: &Host) {
            self.events.lock().unwrap().push(event);
        }
        fn shutdown(&mut self) {
            *self.shut_down.lock().unwrap() = true;
        }
    }

    fn init_line(api_version: u32) -> String {
        Message::request(
            1,
            method::INITIALIZE,
            &InitializeParams {
                api_version,
                plugin_id: "rec".into(),
                host_version: "0".into(),
                data_dir: ".".into(),
                settings: serde_json::Map::new(),
            },
        )
        .to_line()
    }

    #[test]
    fn initializes_receives_events_and_shuts_down() {
        let input = [
            init_line(API_VERSION),
            Message::notification(method::EVENT, &json!({"type": "volume", "volume": 5, "min": 0, "max": 10})).to_line(),
            // Newer than this SDK: skipped.
            Message::notification(method::EVENT, &json!({"type": "lyrics", "text": "la"})).to_line(),
            Message::request(2, "browse", &json!({})).to_line(),
            Message::notification(method::SHUTDOWN, &json!(null)).to_line(),
            // Never read.
            Message::notification(method::EVENT, &json!({"type": "volume", "volume": 6, "min": 0, "max": 10})).to_line(),
        ]
        .join("\n");
        let recorder = Recorder::default();
        let (events, shut_down) = (recorder.events.clone(), recorder.shut_down.clone());
        let out = Out::default();
        run_with(input.as_bytes(), out.clone(), recorder).unwrap();

        assert_eq!(*events.lock().unwrap(), vec![PlayerEvent::Volume { volume: 5, min: 0, max: 10 }]);
        assert!(*shut_down.lock().unwrap());
        let messages = out.messages();
        assert_eq!(messages[0].method.as_deref(), Some(method::NOTIFY), "notify sent during initialize");
        assert_eq!(messages[1].result_as::<InitializeResult>().unwrap().api_version, API_VERSION);
        assert_eq!(messages[2].error.as_ref().unwrap().code, code::METHOD_NOT_FOUND);
        assert_eq!(messages.len(), 3);
    }

    #[test]
    fn failed_initialize_and_version_mismatch_are_errors() {
        let out = Out::default();
        let recorder = Recorder {
            fail_with: Some("no token".into()),
            ..Recorder::default()
        };
        run_with(init_line(API_VERSION).as_bytes(), out.clone(), recorder).unwrap();
        assert_eq!(out.messages()[0].result_as::<InitializeResult>().unwrap_err().message, "no token");

        let out = Out::default();
        run_with(init_line(API_VERSION + 1).as_bytes(), out.clone(), Recorder::default()).unwrap();
        assert_eq!(out.messages()[0].error.as_ref().unwrap().code, code::INITIALIZE_FAILED);
    }
}
