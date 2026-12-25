//! Talks to the router in one thread, so the window never waits and requests never overlap.

use std::fmt;
use std::net::SocketAddrV4;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use anyhow::Result;

use crate::allow::{self, Outcome, Plan, Step};
use crate::guard::{self, Verdict};
use crate::mac::Mac;
use crate::router::{Change, Mode, Router, RouterError, State};

#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Connect {
        address: SocketAddrV4,
        user: String,
        password: String,
    },
    /// Forgets the password.
    Disconnect,
    Refresh,
    Change {
        change: Change,
        /// The mode that the user saw. The same change means something else in another mode.
        seen: Mode,
        /// The devices of which the user knows that they lose the Wi-Fi, after a question.
        approved: Option<Vec<Mac>>,
    },
    /// Adds devices and then turns on "Allow listed".
    Allow(Plan),
}

/// By hand, so that the password cannot be printed.
impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Connect { address, .. } => write!(f, "Connect({address})"),
            Self::Disconnect => f.write_str("Disconnect"),
            Self::Refresh => f.write_str("Refresh"),
            Self::Change { change, .. } => write!(f, "{change:?}"),
            Self::Allow(plan) => write!(f, "{plan:?}"),
        }
    }
}

/// The answer to every request except `Disconnect`. Before it, `Allow` also gives `Progress`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Done(State),
    /// Nothing was sent. The user must agree first, or it is not possible.
    Ask(State, Verdict),
    /// Nothing was sent, because the router has another mode than the user saw.
    ModeChanged(State),
    Failed(RouterError),
    Progress(Step),
    Allow(Outcome),
}

pub struct Worker {
    requests: Sender<Request>,
    pub replies: Receiver<Reply>,
}

impl Worker {
    /// Starts the thread. It calls `wake` after each reply, and ends when the `Worker` is dropped.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        Self::start_with(wake, guard::wifi_macs)
    }

    /// Like `start()`. `own` gives the addresses with which this computer is on the Wi-Fi.
    pub fn start_with(
        wake: impl Fn() + Send + 'static,
        own: impl Fn() -> Result<Vec<Mac>> + Send + 'static,
    ) -> Self {
        let (requests, received) = channel();
        let (sender, replies) = channel();
        thread::spawn(move || {
            let mut router = None;
            for request in received {
                if request == Request::Disconnect {
                    router = None;
                    continue;
                }
                let reply = answer(&mut router, request, &own, |step| {
                    let _ = sender.send(Reply::Progress(step));
                    wake();
                })
                .unwrap_or_else(Reply::Failed);
                if matches!(
                    reply,
                    Reply::Failed(RouterError::WrongPassword | RouterError::LoggedOut)
                        | Reply::Allow(Outcome::Stopped {
                            error: RouterError::WrongPassword | RouterError::LoggedOut,
                            ..
                        })
                ) {
                    router = None;
                }
                if sender.send(reply).is_err() {
                    break;
                }
                wake();
            }
        });
        Self { requests, replies }
    }

    pub fn send(&self, request: Request) {
        // The thread ends only together with the window.
        let _ = self.requests.send(request);
    }
}

fn answer(
    router: &mut Option<Router>,
    request: Request,
    own: impl Fn() -> Result<Vec<Mac>>,
    report: impl FnMut(Step),
) -> std::result::Result<Reply, RouterError> {
    if let Request::Connect {
        address,
        user,
        password,
    } = &request
    {
        let new = Router::new(*address, user, password)?;
        let state = new.read()?.state;
        *router = Some(new);
        return Ok(Reply::Done(state));
    }
    let router = router.as_ref().ok_or(RouterError::WrongPassword)?;
    if let Request::Allow(plan) = &request {
        let own = own().map_err(|error| RouterError::Refused(format!("{error:#}")))?;
        return allow::run(router, plan, &own, report).map(Reply::Allow);
    }
    let snapshot = router.read()?;
    let Request::Change {
        change,
        seen,
        approved,
    } = request
    else {
        return Ok(Reply::Done(snapshot.state));
    };
    let state = &snapshot.state;
    if state.mode != seen {
        return Ok(Reply::ModeChanged(snapshot.state));
    }
    // Checked with what the router says now, not with what the window shows.
    let verdict = if change == Change::SetMode(Mode::Off) {
        Verdict::Allowed
    } else {
        let own = own().map_err(|error| RouterError::Refused(format!("{error:#}")))?;
        match change {
            Change::Add(mac) => guard::check_add(state, mac, &own),
            Change::Remove(mac) => guard::check_remove(state, mac, &own),
            Change::SetMode(mode) => guard::check_mode(state, mode, &own),
        }
    };
    let is_approved = match &verdict {
        Verdict::Allowed => true,
        Verdict::Confirm(lost) => approved
            .is_some_and(|approved| lost.iter().all(|device| approved.contains(&device.mac))),
        Verdict::Blocked(_) => false,
    };
    if !is_approved {
        return Ok(Reply::Ask(snapshot.state, verdict));
    }
    router.apply(snapshot, change).map(Reply::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_is_not_printed() {
        let request = Request::Connect {
            address: "192.168.1.1:80".parse().unwrap(),
            user: "admin".to_owned(),
            password: "secret".to_owned(),
        };
        assert_eq!(format!("{request:?}"), "Connect(192.168.1.1:80)");
    }

    #[test]
    fn requests_need_a_connection() {
        let worker = Worker::start(|| {});
        worker.send(Request::Disconnect);
        worker.send(Request::Refresh);
        assert_eq!(
            worker.replies.recv().unwrap(),
            Reply::Failed(RouterError::WrongPassword)
        );
    }
}
