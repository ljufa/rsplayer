//! Runs one plugin: start the process, `initialize`, forward events, answer
//! its messages, restart it when it dies, stop it on request.
//!
//! Restarts wait 1 s, doubling up to a minute. A plugin that ran for a
//! minute counts as healthy again. After five failures in a row without
//! such a healthy run it is marked failed and left alone until `RSPlayer`
//! restarts.
//!
//! A receiver gets a new audio token per run. When the run ends (exit,
//! crash, stop) the token is forgotten and the plugin released, so the
//! player shows local playback again.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use api_models::plugin::PluginState;
use api_models::state::StateChangeEvent;
use log::{debug, info, warn};
use rsplayer_plugin_api::rpc::code;
use rsplayer_plugin_api::receiver::{self, AudioEndpoint, ControlAction, ControlParams, NowPlaying, PositionParams, StateParams, VolumeParams};
use rsplayer_plugin_api::{API_VERSION, InitializeParams, InitializeResult, Message, NotifyLevel, NotifyParams, method};
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{Instant, sleep, timeout};

use crate::events::translate;
use crate::receiver::{Controller, Entry, Receivers, Registry, new_token};
use crate::status::Statuses;

/// What to run.
#[derive(Debug, Clone)]
pub struct Spec {
    pub id: String,
    pub name: String,
    pub executable: PathBuf,
    /// Arguments. Plugins get none; tests run scripts through a shell.
    pub args: Vec<String>,
    /// The plugin's own directory for its files, and its working directory.
    pub data_dir: PathBuf,
    pub settings: Map<String, Value>,
    /// Gets player events (`event_listener`).
    pub listens: bool,
    /// Set for receivers.
    pub receiver: Option<ReceiverLink>,
    pub host_version: String,
}

/// What a receiver plugin needs from the host.
#[derive(Clone)]
pub struct ReceiverLink {
    pub receivers: Arc<dyn Receivers>,
    pub registry: Registry,
    /// The audio server's address.
    pub address: String,
}

impl std::fmt::Debug for ReceiverLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReceiverLink").field("address", &self.address).finish_non_exhaustive()
    }
}

/// One run's registration as a receiver: forgets the token and releases the
/// output when the run ends, however it ends.
struct ReceiverRun {
    link: ReceiverLink,
    id: String,
    token: String,
    controller: Controller,
    controls: mpsc::UnboundedReceiver<ControlParams>,
}

impl ReceiverRun {
    fn new(link: &ReceiverLink, id: &str, name: &str) -> Self {
        let token = new_token();
        let (tx, controls) = mpsc::unbounded_channel();
        let controller: Controller = Arc::new(move |control| {
            let _ = tx.send(control);
        });
        link.registry.insert(
            token.clone(),
            Entry {
                id: id.to_string(),
                name: name.to_string(),
                controller: controller.clone(),
            },
        );
        Self {
            link: link.clone(),
            id: id.to_string(),
            token,
            controller,
            controls,
        }
    }
}

impl Drop for ReceiverRun {
    fn drop(&mut self) {
        self.link.registry.remove(&self.token);
        self.link.receivers.release(&self.id);
    }
}

/// Delays and limits. Tests shorten them.
#[derive(Debug, Clone)]
pub struct Timing {
    /// How long a plugin may take to answer `initialize`.
    pub initialize_timeout: Duration,
    /// How long a plugin may take to exit after `shutdown`.
    pub stop_grace: Duration,
    pub first_retry: Duration,
    pub max_retry: Duration,
    /// A run this long resets the failure count.
    pub healthy_after: Duration,
    /// Failures in a row before giving up.
    pub max_failures: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            initialize_timeout: Duration::from_secs(10),
            stop_grace: Duration::from_secs(2),
            first_retry: Duration::from_secs(1),
            max_retry: Duration::from_secs(60),
            healthy_after: Duration::from_secs(60),
            max_failures: 5,
        }
    }
}

/// How a run ended.
#[derive(Debug, PartialEq, Eq)]
enum Exit {
    /// Asked to stop.
    Stopped,
    Failed(String),
}

/// Runs the plugin until `stop` turns true (or its sender is gone), or it
/// failed too often.
pub async fn supervise(
    spec: Spec,
    timing: Timing,
    changes_tx: broadcast::Sender<StateChangeEvent>,
    statuses: Statuses,
    mut stop: watch::Receiver<bool>,
) {
    let mut failures = 0;
    let mut retry = timing.first_retry;
    loop {
        if *stop.borrow() {
            break;
        }
        statuses.set(&spec.id, PluginState::Starting);
        let started = Instant::now();
        let reason = match run_once(&spec, &timing, &changes_tx, &statuses, &mut stop).await {
            Exit::Stopped => break,
            Exit::Failed(reason) => reason,
        };
        if started.elapsed() >= timing.healthy_after {
            failures = 0;
            retry = timing.first_retry;
        }
        failures += 1;
        if failures >= timing.max_failures {
            warn!("Plugin {}: giving up after {failures} failures: {reason}", spec.id);
            let _ = changes_tx.send(StateChangeEvent::NotificationError(format!(
                "Plugin {} stopped after repeated failures: {reason}",
                spec.name
            )));
            statuses.set(&spec.id, PluginState::Failed(reason));
            return;
        }
        warn!("Plugin {}: {reason}; restarting in {} ms", spec.id, retry.as_millis());
        statuses.set(&spec.id, PluginState::Restarting(reason));
        tokio::select! {
            () = sleep(retry) => {}
            _ = stop.changed() => break,
        }
        retry = (retry * 2).min(timing.max_retry);
    }
    statuses.set(&spec.id, PluginState::Stopped);
}

/// One process, from start to exit.
async fn run_once(
    spec: &Spec,
    timing: &Timing,
    changes_tx: &broadcast::Sender<StateChangeEvent>,
    statuses: &Statuses,
    stop: &mut watch::Receiver<bool>,
) -> Exit {
    let mut child = match spawn(spec) {
        Ok(child) => child,
        Err(e) => return Exit::Failed(format!("cannot start {}: {e}", spec.executable.display())),
    };
    let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Exit::Failed("no stdio pipes".to_string());
    };
    tokio::spawn(log_stderr(spec.id.clone(), stderr));
    let mut receiver_run = spec.receiver.as_ref().map(|link| ReceiverRun::new(link, &spec.id, &spec.name));
    let mut conn = Connection {
        id: &spec.id,
        name: &spec.name,
        stdin: Some(stdin),
        lines: BufReader::new(stdout).lines(),
        changes_tx,
        receiver: receiver_run
            .as_ref()
            .map(|run| (run.link.receivers.clone(), run.controller.clone())),
    };

    // Initialize. A stop request in the meantime is handled once it answered.
    let init = InitializeParams {
        api_version: API_VERSION,
        plugin_id: spec.id.clone(),
        host_version: spec.host_version.clone(),
        data_dir: spec.data_dir.to_string_lossy().into_owned(),
        settings: spec.settings.clone(),
        audio: receiver_run.as_ref().map(|run| AudioEndpoint {
            address: run.link.address.clone(),
            token: run.token.clone(),
        }),
    };
    if let Err(e) = conn.send(&Message::request(1, method::INITIALIZE, &init)).await {
        return Exit::Failed(format!("initialize: {e}"));
    }
    match timeout(timing.initialize_timeout, conn.answer_to(1)).await {
        Err(_) => return Exit::Failed("no answer to initialize".to_string()),
        Ok(None) => return Exit::Failed(exited(&mut child, "during initialize").await),
        Ok(Some(answer)) => match answer.result_as::<InitializeResult>() {
            Ok(result) if result.api_version == API_VERSION => {}
            Ok(result) => return Exit::Failed(format!("speaks API version {}", result.api_version)),
            Err(e) => return Exit::Failed(format!("initialize failed: {}", e.message)),
        },
    }
    info!("Plugin {} running", spec.id);
    statuses.set(&spec.id, PluginState::Running);

    let mut events = spec.listens.then(|| changes_tx.subscribe());
    loop {
        if *stop.borrow() {
            break;
        }
        tokio::select! {
            _ = stop.changed() => break,
            message = conn.next() => match message {
                Some(message) => conn.handle_call(message).await,
                None => return Exit::Failed(exited(&mut child, "").await),
            },
            Some(control) = next_control(&mut receiver_run) => {
                if let Err(e) = conn.send(&Message::notification(receiver::method::CONTROL, &control)).await {
                    return Exit::Failed(format!("cannot send a control: {e}"));
                }
            }
            event = next_event(&mut events) => match event {
                Ok(event) => {
                    if let Some(event) = translate(&event)
                        && let Err(e) = conn.send(&Message::notification(method::EVENT, &event)).await
                    {
                        return Exit::Failed(format!("cannot send an event: {e}"));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => warn!("Plugin {}: {n} events dropped (too slow)", spec.id),
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }

    // Stop: ask, close stdin, and kill if it takes too long.
    let _ = conn.send(&Message::notification(method::SHUTDOWN, &Value::Null)).await;
    conn.close_stdin().await;
    if timeout(timing.stop_grace, child.wait()).await.is_err() {
        warn!("Plugin {}: did not exit in time, killing it", spec.id);
        let _ = child.kill().await;
    }
    info!("Plugin {} stopped", spec.id);
    Exit::Stopped
}

fn spawn(spec: &Spec) -> std::io::Result<Child> {
    std::fs::create_dir_all(&spec.data_dir)?;
    let mut command = Command::new(&spec.executable);
    command
        .args(&spec.args)
        .current_dir(&spec.data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Its own process group: Ctrl-C in a terminal (or a signal sent to the
    // server's group) must not kill plugins behind the host's back. The host
    // stops them with `shutdown`. (systemd still signals the whole cgroup on
    // stop, which is fine: the host is going down too.)
    #[cfg(unix)]
    command.process_group(0);
    // No console window per plugin next to the desktop app.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command.spawn()
}

/// Why the process ended, after its stdout closed.
async fn exited(child: &mut Child, when: &str) -> String {
    let status = match timeout(Duration::from_secs(2), child.wait()).await {
        Ok(Ok(status)) => status.to_string(),
        _ => "closed its output".to_string(),
    };
    if when.is_empty() {
        format!("exited ({status})")
    } else {
        format!("exited {when} ({status})")
    }
}

async fn next_control(run: &mut Option<ReceiverRun>) -> Option<ControlParams> {
    match run {
        Some(run) => run.controls.recv().await,
        None => std::future::pending().await,
    }
}

async fn next_event(events: &mut Option<broadcast::Receiver<StateChangeEvent>>) -> Result<StateChangeEvent, broadcast::error::RecvError> {
    match events {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// The plugin's stderr goes to the log.
async fn log_stderr(id: String, stderr: tokio::process::ChildStderr) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        info!("[plugin:{id}] {line}");
    }
}

/// The protocol over the process's stdin and stdout.
struct Connection<'a> {
    id: &'a str,
    name: &'a str,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    changes_tx: &'a broadcast::Sender<StateChangeEvent>,
    /// Set for receivers: the player, and how it reaches this plugin.
    receiver: Option<(Arc<dyn Receivers>, Controller)>,
}

impl Connection<'_> {
    async fn send(&mut self, message: &Message) -> std::io::Result<()> {
        let Some(stdin) = &mut self.stdin else {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        let mut line = message.to_line();
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await
    }

    async fn close_stdin(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.shutdown().await;
        }
    }

    /// The next message. `None` once stdout closed. Lines that are not
    /// protocol messages are logged and skipped.
    async fn next(&mut self) -> Option<Message> {
        loop {
            let line = self.lines.next_line().await.ok()??;
            if line.trim().is_empty() {
                continue;
            }
            match Message::parse(&line) {
                Ok(message) => return Some(message),
                Err(_) => warn!(
                    "Plugin {}: not a protocol message on stdout (log to stderr instead): {}",
                    self.id,
                    line.chars().take(200).collect::<String>()
                ),
            }
        }
    }

    /// Wait for the answer to request `id`, handling the plugin's calls in
    /// the meantime. `None` if the plugin went away.
    async fn answer_to(&mut self, id: u64) -> Option<Message> {
        loop {
            let message = self.next().await?;
            if message.is_call() {
                self.handle_call(message).await;
            } else if message.id == Some(id.into()) {
                return Some(message);
            }
        }
    }

    /// A request or notification from the plugin (answers to requests the
    /// host did not make are ignored).
    async fn handle_call(&mut self, message: Message) {
        let Some(method) = message.method.clone() else {
            return;
        };
        match (method.as_str(), message.id.clone()) {
            (method::NOTIFY, None) => match message.params_as::<NotifyParams>() {
                Ok(notify) => {
                    let text = format!("{}: {}", self.name, notify.message);
                    let _ = self.changes_tx.send(match notify.level {
                        NotifyLevel::Info => StateChangeEvent::NotificationSuccess(text),
                        NotifyLevel::Error => StateChangeEvent::NotificationError(text),
                    });
                }
                Err(e) => debug!("Plugin {}: bad notify: {e}", self.id),
            },
            (m, None) if m.starts_with("receiver.") => self.handle_receiver(m, &message),
            (_, Some(id)) => {
                let answer = Message::error(id, code::METHOD_NOT_FOUND, format!("unknown method {method}"));
                if let Err(e) = self.send(&answer).await {
                    debug!("Plugin {}: cannot answer: {e}", self.id);
                }
            }
            (_, None) => debug!("Plugin {}: unknown notification {method}", self.id),
        }
    }

    /// A `receiver.*` notification. Ignored from plugins that are not
    /// receivers.
    fn handle_receiver(&self, method: &str, message: &Message) {
        let Some((receivers, controller)) = &self.receiver else {
            debug!("Plugin {}: {method} but not a receiver", self.id);
            return;
        };
        let id = self.id;
        match method {
            receiver::method::ACTIVATE => {
                if let Err(e) = receivers.activate(id, self.name, controller.clone()) {
                    info!("Plugin {id}: cannot take the output: {e}");
                    let _ = self
                        .changes_tx
                        .send(StateChangeEvent::NotificationError(format!("{}: cannot play here: {e}", self.name)));
                    controller(ControlParams::new(ControlAction::Yield));
                }
            }
            receiver::method::RELEASE => receivers.release(id),
            receiver::method::NOW_PLAYING => match message.params_as::<NowPlaying>() {
                Ok(now) => receivers.now_playing(id, now),
                Err(e) => debug!("Plugin {id}: bad {method}: {e}"),
            },
            receiver::method::STATE => match message.params_as::<StateParams>() {
                Ok(params) => receivers.set_state(id, params.state),
                Err(e) => debug!("Plugin {id}: bad {method}: {e}"),
            },
            receiver::method::POSITION => match message.params_as::<PositionParams>() {
                Ok(position) => receivers.set_position(id, position),
                Err(e) => debug!("Plugin {id}: bad {method}: {e}"),
            },
            receiver::method::VOLUME => match message.params_as::<VolumeParams>() {
                Ok(params) => receivers.set_volume(id, params.percent.min(100)),
                Err(e) => debug!("Plugin {id}: bad {method}: {e}"),
            },
            _ => debug!("Plugin {id}: unknown notification {method}"),
        }
    }
}

// The plugins are shell scripts run by /bin/sh, so the tests need a Unix.
#[cfg(all(test, unix))]
mod tests {
    use api_models::common::Volume;

    use super::*;

    const fn quick() -> Timing {
        Timing {
            initialize_timeout: Duration::from_secs(5),
            stop_grace: Duration::from_millis(500),
            first_retry: Duration::from_millis(10),
            max_retry: Duration::from_millis(40),
            healthy_after: Duration::from_secs(60),
            max_failures: 3,
        }
    }

    /// A plugin that runs `script` with /bin/sh, in its own data directory.
    fn script_plugin(dir: &std::path::Path, script: &str, listens: bool) -> Spec {
        let path = dir.join("plugin.sh");
        std::fs::write(&path, script).unwrap();
        Spec {
            id: "test".into(),
            name: "Test".into(),
            executable: "/bin/sh".into(),
            args: vec![path.to_string_lossy().into_owned()],
            data_dir: dir.join("data"),
            settings: Map::new(),
            listens,
            receiver: None,
            host_version: "0".into(),
        }
    }

    const ANSWER_INIT: &str = r#"read line
echo "$line" > init.json
echo '{"jsonrpc":"2.0","method":"notify","params":{"level":"info","message":"hello"}}'
echo '{"jsonrpc":"2.0","id":1,"result":{"api_version":1}}'
"#;

    async fn wait_for(statuses: &Statuses, want: impl Fn(&PluginState) -> bool) -> PluginState {
        for _ in 0..500 {
            if let Some(state) = statuses.state("test")
                && want(&state)
            {
                return state;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("state not reached, last: {:?}", statuses.state("test"));
    }

    #[tokio::test]
    async fn initializes_forwards_player_events_and_stops() {
        let dir = tempfile::tempdir().unwrap();
        let script = format!("{ANSWER_INIT}while read line; do echo \"$line\" >> events.log; done\n");
        let spec = script_plugin(dir.path(), &script, true);
        let data = spec.data_dir.clone();
        let (changes_tx, mut changes_rx) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(supervise(spec, quick(), changes_tx.clone(), statuses.clone(), stop_rx));

        wait_for(&statuses, |s| *s == PluginState::Running).await;
        let init = std::fs::read_to_string(data.join("init.json")).unwrap();
        assert!(init.contains(r#""method":"initialize""#) && init.contains(r#""plugin_id":"test""#), "{init}");
        let notification = changes_rx.recv().await.unwrap();
        assert!(matches!(notification, StateChangeEvent::NotificationSuccess(ref m) if m == "Test: hello"), "{notification:?}");

        changes_tx.send(StateChangeEvent::VUEvent(1, 1)).unwrap();
        changes_tx
            .send(StateChangeEvent::VolumeChangeEvent(Volume {
                step: 1,
                min: 0,
                max: 10,
                current: 7,
            }))
            .unwrap();
        let log = data.join("events.log");
        for _ in 0..500 {
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains("volume")) {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }

        stop_tx.send(true).unwrap();
        task.await.unwrap();
        assert_eq!(statuses.state("test"), Some(PluginState::Stopped));
        let lines: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(String::from).collect();
        assert_eq!(lines.len(), 2, "VU levels stay inside: {lines:?}");
        assert!(lines[0].contains(r#""type":"volume""#) && lines[0].contains(r#""volume":7"#), "{lines:?}");
        assert!(lines[1].contains(r#""method":"shutdown""#), "{lines:?}");
    }

    #[tokio::test]
    async fn a_crashing_plugin_is_restarted_then_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let spec = script_plugin(dir.path(), "echo started >> runs.log\nexit 3\n", false);
        let data = spec.data_dir.clone();
        let (changes_tx, mut changes_rx) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (_stop_tx, stop_rx) = watch::channel(false);
        supervise(spec, quick(), changes_tx, statuses.clone(), stop_rx).await;

        let state = statuses.state("test").unwrap();
        assert!(matches!(&state, PluginState::Failed(reason) if reason.contains("exited during initialize")), "{state:?}");
        assert_eq!(std::fs::read_to_string(data.join("runs.log")).unwrap().lines().count(), 3);
        let notification = changes_rx.recv().await.unwrap();
        assert!(matches!(notification, StateChangeEvent::NotificationError(ref m) if m.contains("repeated failures")));
    }

    #[tokio::test]
    async fn an_initialize_error_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"read line
echo '{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"no token"}}'
read line
"#;
        let spec = script_plugin(dir.path(), script, false);
        let (changes_tx, _) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (_stop_tx, stop_rx) = watch::channel(false);
        supervise(spec, quick(), changes_tx, statuses.clone(), stop_rx).await;
        let state = statuses.state("test").unwrap();
        assert!(matches!(&state, PluginState::Failed(reason) if reason == "initialize failed: no token"), "{state:?}");
    }

    #[tokio::test]
    async fn a_plugin_that_ignores_shutdown_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        // Answers, then ignores stdin and never exits on its own.
        let script = format!("{ANSWER_INIT}exec sleep 30\n");
        let spec = script_plugin(dir.path(), &script, false);
        let (changes_tx, _) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(supervise(spec, quick(), changes_tx, statuses.clone(), stop_rx));
        wait_for(&statuses, |s| *s == PluginState::Running).await;

        let asked = Instant::now();
        stop_tx.send(true).unwrap();
        timeout(Duration::from_secs(5), task).await.expect("stops").unwrap();
        assert!(asked.elapsed() < Duration::from_secs(3));
        assert_eq!(statuses.state("test"), Some(PluginState::Stopped));
    }

    #[tokio::test]
    async fn the_plugins_requests_get_method_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "{ANSWER_INIT}echo '{{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"play\"}}'\nread line\necho \"$line\" > answer.json\nread line\n"
        );
        let spec = script_plugin(dir.path(), &script, false);
        let data = spec.data_dir.clone();
        let (changes_tx, _) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(supervise(spec, quick(), changes_tx, statuses.clone(), stop_rx));
        let answer = data.join("answer.json");
        for _ in 0..500 {
            if answer.exists() {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        stop_tx.send(true).unwrap();
        task.await.unwrap();
        let answer = Message::parse(&std::fs::read_to_string(answer).unwrap()).unwrap();
        assert_eq!(answer.id, Some(9.into()));
        assert_eq!(answer.error.unwrap().code, code::METHOD_NOT_FOUND);
    }

    #[tokio::test]
    async fn receiver_reports_reach_the_player_and_controls_reach_the_plugin() {
        use crate::receiver::tests::FakeReceivers;

        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "{ANSWER_INIT}\
echo '{{\"jsonrpc\":\"2.0\",\"method\":\"receiver.activate\"}}'
echo '{{\"jsonrpc\":\"2.0\",\"method\":\"receiver.now_playing\",\"params\":{{\"track\":{{\"uri\":\"tone:a\"}}}}}}'
echo '{{\"jsonrpc\":\"2.0\",\"method\":\"receiver.state\",\"params\":{{\"state\":\"playing\"}}}}'
echo '{{\"jsonrpc\":\"2.0\",\"method\":\"receiver.position\",\"params\":{{\"position_ms\":1500}}}}'
echo '{{\"jsonrpc\":\"2.0\",\"method\":\"receiver.volume\",\"params\":{{\"percent\":140}}}}'
while read line; do echo \"$line\" >> got.log; done
"
        );
        let mut spec = script_plugin(dir.path(), &script, false);
        let fake = Arc::new(FakeReceivers::default());
        spec.receiver = Some(ReceiverLink {
            receivers: fake.clone(),
            registry: Registry::default(),
            address: "127.0.0.1:9".into(),
        });
        let data = spec.data_dir.clone();
        let (changes_tx, _) = broadcast::channel(64);
        let statuses = Statuses::default();
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(supervise(spec, quick(), changes_tx, statuses.clone(), stop_rx));

        wait_for(&statuses, |s| *s == PluginState::Running).await;
        for _ in 0..300 {
            if fake.calls().len() >= 5 {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            fake.calls(),
            vec![
                "activate test Test",
                "now_playing test tone:a",
                "state test Playing",
                "position test 1500",
                "volume test 100"
            ]
        );
        let init = std::fs::read_to_string(data.join("init.json")).unwrap();
        assert!(init.contains(r#""audio":{"address":"127.0.0.1:9","token":""#), "{init}");

        let controller = fake.controller.lock().unwrap().clone().unwrap();
        controller(ControlParams {
            action: ControlAction::Seek,
            position_ms: Some(42),
            volume_percent: None,
        });
        let log = data.join("got.log");
        for _ in 0..300 {
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains("receiver.control")) {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        let got = std::fs::read_to_string(&log).unwrap();
        assert!(got.contains(r#""method":"receiver.control","params":{"action":"seek","position_ms":42}"#), "{got}");

        stop_tx.send(true).unwrap();
        task.await.unwrap();
        assert_eq!(fake.calls().last().map(String::as_str), Some("release test"));
    }
}
