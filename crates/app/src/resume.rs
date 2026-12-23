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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    Waiting,
    Background,
    Choose,
    Done,
}

impl Startup {
    pub fn timeout(&mut self) -> bool {
        if *self != Self::Waiting {
            return false;
        }
        *self = Self::Background;
        true
    }

    pub fn pending(&self) -> bool {
        matches!(self, Self::Waiting | Self::Background)
    }
}

pub enum Restore {
    Wait,
    Missing,
    Empty,
    Ready {
        window: String,
        pane: Option<String>,
    },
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

    pub fn is_live(&self, state: &AppState) -> bool {
        state
            .server(&self.server)
            .filter(|server| server.connectivity == Connectivity::Online)
            .and_then(|server| server.sessions.iter().find(|s| s.id == self.session))
            .and_then(|session| session.windows.iter().find(|w| w.id == self.window))
            .is_some_and(|window| {
                self.pane.as_ref().is_none_or(|id| {
                    window
                        .blocks
                        .iter()
                        .any(|b| &b.id == id && b.layer_state != "minimized" && b.exited.is_none())
                })
            })
    }

    pub fn resolve(&self, state: &AppState) -> Restore {
        let Some(server) = state.server(&self.server) else {
            return Restore::Missing;
        };
        if server.connectivity != Connectivity::Online {
            return Restore::Wait;
        }
        let Some(session) = server.sessions.iter().find(|s| s.id == self.session) else {
            return Restore::Missing;
        };
        // The bootstrap lists sessions before their asynchronous view replies.
        if session.windows.is_empty() {
            return if session.view_loaded {
                Restore::Empty
            } else {
                Restore::Wait
            };
        }
        // A second client may have moved since this client last ran. Never
        // send a focus RPC from restoration, even if our saved tab still exists.
        let find = |id: &str| session.windows.iter().find(|w| w.id == id);
        let window = session
            .active_window_id
            .as_deref()
            .and_then(find)
            .or_else(|| find(&self.window))
            .unwrap_or(&session.windows[0]);
        let saved = self.pane.as_ref().filter(|_| window.id == self.window);
        let pane = [
            window.zoomed_block_id.as_ref(),
            window.focused_block_id.as_ref(),
            saved,
        ]
        .into_iter()
        .flatten()
        .find(|id| {
            window
                .blocks
                .iter()
                .any(|b| &b.id == *id && b.layer_state != "minimized" && b.exited.is_none())
        })
        .cloned();
        Restore::Ready {
            window: window.id.clone(),
            pane,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flex_engine::{BlockState, ServerState, SessionState, WindowState};
    #[test]
    fn timeout_keeps_retrying_but_never_rearms_after_user_navigation() {
        let mut startup = Startup::Waiting;
        assert!(startup.timeout());
        assert!(startup.pending());
        assert!(!startup.timeout());
        startup = Startup::Done;
        assert!(!startup.timeout());
        assert!(!startup.pending());
    }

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
        state.servers[1].sessions[0].view_loaded = true;
        assert!(matches!(p.resolve(&state), Restore::Empty));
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
        assert!(matches!(p.resolve(&state), Restore::Ready {window, pane: None} if window=="one"));
        state.servers[1].sessions[0].active_window_id = Some("two".into());
        assert!(matches!(p.resolve(&state), Restore::Ready {pane:Some(id),..} if id=="right"));
        state.servers[1].sessions[0].windows[1].focused_block_id = Some("left".into());
        assert!(matches!(p.resolve(&state), Restore::Ready {pane:Some(id),..} if id=="left"));
        state.servers[1].sessions[0].windows[1].zoomed_block_id = Some("right".into());
        assert!(matches!(p.resolve(&state), Restore::Ready {pane:Some(id),..} if id=="right"));
        state.servers[1].sessions[0].windows[1].blocks[1].layer_state = "minimized".into();
        assert!(matches!(p.resolve(&state), Restore::Ready {pane:Some(id),..} if id=="left"));
        state.servers[1].sessions[0].windows.pop();
        assert!(matches!(p.resolve(&state), Restore::Ready {window,..} if window=="one"));
        state.servers[1].sessions.clear();
        assert!(matches!(p.resolve(&state), Restore::Missing));
    }
    #[test]
    fn missing_targets_never_restore_an_unrelated_session() {
        let p = Position::read(json!({"server":"wanted","session":"gone","window":"w"})).unwrap();
        let mut state = AppState {
            servers: vec![ServerState {
                id: "other".into(),
                connectivity: Connectivity::Online,
                sessions: vec![SessionState {
                    id: "other-session".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        assert!(matches!(p.resolve(&state), Restore::Missing));
        state.servers[0].id = "wanted".into();
        assert!(matches!(p.resolve(&state), Restore::Missing));
        assert!(!Startup::Choose.pending());
    }

    #[test]
    fn stale_or_malformed_profile() {
        assert!(Position::read(json!({"server":"a"})).is_none());
        let p = Position::read(json!({"server":"gone","session":"s","window":"w"})).unwrap();
        assert!(matches!(p.resolve(&AppState::default()), Restore::Missing));
    }
}
