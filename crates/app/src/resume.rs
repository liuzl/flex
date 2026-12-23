//! Rex owns the tabs and splits. Persist only the local cursor into that tree.
use flex_engine::{AppState, Connectivity};
use serde_json::{json, Value};

pub const KEY: &str = "flex.last_workspace";

#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    pub server: String,
    pub session: String,
    pub window: String,
    pub pane: Option<String>,
}

pub enum Restore {
    Wait,
    Fallback,
    Ready(Option<String>, bool),
}

impl Position {
    pub fn read(v: Value) -> Option<Self> {
        let id = |key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        Some(Self {
            server: id("server")?,
            session: id("session")?,
            window: id("window")?,
            pane: id("pane"),
        })
    }

    pub fn value(&self) -> Value {
        json!({"server":self.server,"session":self.session,"window":self.window,"pane":self.pane})
    }

    pub fn resolve(&self, state: &AppState) -> Restore {
        let Some(server) = state.server(&self.server) else {
            return Restore::Fallback;
        };
        if server.connectivity != Connectivity::Online {
            return Restore::Wait;
        }
        let Some(session) = server.sessions.iter().find(|s| s.id == self.session) else {
            return Restore::Fallback;
        };
        // The bootstrap lists sessions before their asynchronous view replies.
        if session.windows.is_empty() {
            return Restore::Wait;
        }
        let Some(window) = session.windows.iter().find(|w| w.id == self.window) else {
            return Restore::Fallback;
        };
        let pane = self.pane.clone().filter(|id| {
            window
                .blocks
                .iter()
                .any(|b| b.id == *id && b.layer_state != "minimized" && b.exited.is_none())
        });
        Restore::Ready(
            pane,
            session
                .active_window_id
                .as_ref()
                .is_some_and(|id| id != &self.window),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flex_engine::{BlockState, ServerState, SessionState, WindowState};
    #[test]
    fn delayed_view_then_restore_second_tab_and_split() {
        let p = Position::read(json!({"server":"b","session":"s","window":"two","pane":"right"}))
            .unwrap();
        assert_eq!(Position::read(p.value()).unwrap(), p);
        let mut state = AppState {
            servers: vec![
                ServerState::default(),
                ServerState {
                    id: "b".into(),
                    ..Default::default()
                },
            ],
        };
        assert!(matches!(p.resolve(&state), Restore::Wait));
        state.servers[1].connectivity = Connectivity::Online;
        state.servers[1].sessions.push(SessionState {
            id: "s".into(),
            active_window_id: Some("one".into()),
            ..Default::default()
        });
        assert!(matches!(p.resolve(&state), Restore::Wait));
        state.servers[1].sessions[0].windows = vec![
            WindowState {
                id: "one".into(),
                ..Default::default()
            },
            WindowState {
                id: "two".into(),
                blocks: vec![
                    BlockState {
                        id: "left".into(),
                        ..Default::default()
                    },
                    BlockState {
                        id: "right".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ];
        assert!(matches!(p.resolve(&state), Restore::Ready(Some(id),true) if id=="right"));
        state.servers[1].sessions[0].windows[1].blocks[1].layer_state = "minimized".into();
        assert!(matches!(p.resolve(&state), Restore::Ready(None, true)));
        state.servers[1].sessions[0].windows.pop();
        assert!(matches!(p.resolve(&state), Restore::Fallback));
        state.servers[1].sessions.clear();
        assert!(matches!(p.resolve(&state), Restore::Fallback));
    }
    #[test]
    fn stale_or_malformed_profile() {
        assert!(Position::read(json!({"server":"a"})).is_none());
        let p = Position::read(json!({"server":"gone","session":"s","window":"w"})).unwrap();
        assert!(matches!(p.resolve(&AppState::default()), Restore::Fallback));
    }
}
