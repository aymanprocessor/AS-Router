//! Talks to the router in one thread, so the window never waits and requests never overlap.

use std::fmt;
use std::net::SocketAddrV4;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use crate::mac::Mac;
use crate::router::{Mode, Router, RouterError, State};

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
    Add(Mac),
    Remove(Mac),
    SetMode(Mode),
}

/// By hand, so that the password cannot be printed.
impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Connect { address, .. } => write!(f, "Connect({address})"),
            Self::Disconnect => f.write_str("Disconnect"),
            Self::Refresh => f.write_str("Refresh"),
            Self::Add(mac) => write!(f, "Add({mac})"),
            Self::Remove(mac) => write!(f, "Remove({mac})"),
            Self::SetMode(mode) => write!(f, "SetMode({mode:?})"),
        }
    }
}

/// The answer to every request except `Disconnect`.
pub type Reply = Result<State, RouterError>;

pub struct Worker {
    requests: Sender<Request>,
    pub replies: Receiver<Reply>,
}

impl Worker {
    /// Starts the thread. It calls `wake` after each reply, and ends when the `Worker` is dropped.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (requests, received) = channel();
        let (sender, replies) = channel();
        thread::spawn(move || {
            let mut router = None;
            for request in received {
                if request == Request::Disconnect {
                    router = None;
                    continue;
                }
                let reply = answer(&mut router, request);
                if reply == Err(RouterError::WrongPassword) {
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

fn answer(router: &mut Option<Router>, request: Request) -> Reply {
    if let Request::Connect {
        address,
        user,
        password,
    } = &request
    {
        let new = Router::new(*address, user, password)?;
        let state = new.state()?;
        *router = Some(new);
        return Ok(state);
    }
    let Some(router) = router else {
        return Err(RouterError::WrongPassword);
    };
    match request {
        Request::Add(mac) => router.add(mac),
        Request::Remove(mac) => router.remove(mac),
        Request::SetMode(mode) => router.set_mode(mode),
        Request::Refresh | Request::Connect { .. } | Request::Disconnect => router.state(),
    }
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
            Err(RouterError::WrongPassword)
        );
    }
}
