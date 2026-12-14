//! Example plugin: writes what the player does to a file in its data
//! directory, one JSON line per event. Its manifest is
//! `event_logger.plugin.toml` next to this file.
//!
//! Build: `cargo build -p rsplayer_plugin_sdk --example event_logger`

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use rsplayer_plugin_sdk::{Host, InitializeParams, Plugin, PlayerEvent};

#[derive(Default)]
struct EventLogger {
    file: Option<File>,
}

impl Plugin for EventLogger {
    fn initialize(&mut self, init: &InitializeParams, host: &Host) -> Result<(), String> {
        let name = init.settings.get("file_name").and_then(|v| v.as_str()).unwrap_or("events.log");
        let path = Path::new(&init.data_dir).join(name);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        eprintln!("logging events to {}", path.display());
        self.file = Some(file);
        host.info(format!("Event logger writes to {}", path.display()));
        Ok(())
    }

    fn on_event(&mut self, event: PlayerEvent, host: &Host) {
        let Some(file) = &mut self.file else { return };
        let line = serde_json::to_string(&event).unwrap_or_default();
        if let Err(e) = writeln!(file, "{line}") {
            host.error(format!("Event logger: {e}"));
        }
    }
}

fn main() -> std::io::Result<()> {
    rsplayer_plugin_sdk::run(EventLogger::default())
}
