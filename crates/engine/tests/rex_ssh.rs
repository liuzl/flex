//! Opt-in transport check. Never type into an existing user terminal.
use flex_engine::{Connectivity, Engine, TerminalListener};
use shrew_core::TerminalStatus;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Observer {
    probe: Mutex<Weak<flex_engine::TerminalSession>>,
    rejected: AtomicBool,
}
impl TerminalListener for Observer {
    fn frame_ready(&self) {}
    fn status_changed(&self, s: TerminalStatus) {
        eprintln!("terminal: {s:?}");
        if s == TerminalStatus::Reconnecting {
            if let Some(terminal) = self.probe.lock().unwrap().upgrade() {
                terminal.send_text("must-not-replay\r");
            }
        }
    }
    fn clipboard(&self, _: String) {}
    fn size_changed(&self, _: u16, _: u16) {}
    fn input_failed(&self, msg: String) {
        eprintln!("input failed: {msg}");
        if msg.contains("Input not sent") {
            self.rejected.store(true, Ordering::Release);
        }
    }
}
fn wait(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(22);
    while !ready() {
        assert!(Instant::now() < until, "Rex operation timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
}
#[test]
#[ignore = "set FLEX_IPC_ENDPOINT to ssh://alias or rex-local://"]
fn existing_rex() {
    let ep = std::env::var("FLEX_IPC_ENDPOINT").unwrap();
    assert!(ep.starts_with("ssh://") || ep == "rex-local://");
    let engine = Engine::new(
        None,
        "flex-transport-test",
        Arc::new(|| {}),
        Arc::new(|_| {}),
    );
    let server = engine.add_server("test", &ep).unwrap();
    wait(
        || match &engine.state().server(&server).unwrap().connectivity {
            Connectivity::Online => true,
            Connectivity::Offline { error, .. } => panic!("{ep}: {error}"),
            _ => false,
        },
    );
    let state = engine.state();
    let sessions = &state.server(&server).unwrap().sessions;
    println!("{ep}: online, {} sessions", sessions.len());
    let Ok(id) = std::env::var("FLEX_IPC_SESSION") else {
        return;
    };
    wait(|| {
        engine
            .state()
            .server(&server)
            .unwrap()
            .sessions
            .iter()
            .any(|s| s.id == id && s.block_count() > 0)
    });
    let state = engine.state();
    let sessions = &state.server(&server).unwrap().sessions;
    let session = sessions
        .iter()
        .find(|s| s.id == id)
        .expect("session not found");
    let block = session
        .windows
        .iter()
        .flat_map(|w| &w.blocks)
        .find(|b| b.creator_name == "com.superlogical.terminal")
        .expect("no terminal");
    let observer = Arc::new(Observer::default());
    let open = || {
        engine
            .open_terminal(&server, &id, &block.id, observer.clone())
            .unwrap()
    };
    let terminal = open();
    wait(|| terminal.status() == TerminalStatus::Live && !terminal.all_text().trim().is_empty());
    println!("decoded visible terminal content");
    if let Ok(label) = std::env::var("FLEX_IPC_ECHO") {
        assert!(label.starts_with("flex-echo-") && session.label == label);
        assert!(terminal.all_text().contains(&format!("ready-{label}")));
        if ep.starts_with("ssh://") && cfg!(windows) {
            // Kill only this test process's two transport children. Leave the
            // user's Flex instance and Rex service untouched.
            *observer.probe.lock().unwrap() = Arc::downgrade(&terminal);
            let original = engine.shrew().persistent_connection(&server).unwrap();
            let script = format!(
                r#"$ssh = @(Get-CimInstance Win32_Process -Filter "ParentProcessId={} AND Name='ssh.exe'")
if ($ssh.Count -ne 2) {{ throw 'Expected control and data transports' }}
$ssh | ForEach-Object {{ Stop-Process -Id $_.ProcessId -ErrorAction Stop }}"#,
                std::process::id()
            );
            assert!(std::process::Command::new("pwsh.exe")
                .args(["-NoProfile", "-Command", &script])
                .status()
                .unwrap()
                .success());
            wait(|| original.is_closed() && observer.rejected.load(Ordering::Acquire));
            wait(|| {
                engine
                    .shrew()
                    .persistent_connection(&server)
                    .is_ok_and(|c| !c.is_closed())
                    && terminal.status() == TerminalStatus::Live
            });
            println!("recovered control and terminal after SSH loss");
        }
        terminal.take_control();
        terminal.send_text("flex123\r");
        wait(|| terminal.all_text().contains("received-flex123"));
        assert!(!terminal.all_text().contains("must-not-replay"));
        println!("echo received without replay");
        terminal.close();
        drop(terminal);
        let again = open();
        wait(|| {
            again.status() == TerminalStatus::Live && again.all_text().contains("received-flex123")
        });
        println!("echo and reattach verified");
        again.close();
    } else {
        terminal.close();
    }
}
