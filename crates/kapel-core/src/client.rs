//! CoreLink: the TUI's link to the core over its local socket (R-010, R-125).

use crate::protocol::{ErrorCode, Request, Response};
use crate::server;
use kapel_link::{Action, Done, Link, LinkError, Page, Query};
use std::path::PathBuf;
use std::time::Duration;

/// A link that opens one connection to the core for each call.
pub struct CoreLink {
    socket: PathBuf,
    timeout: Duration,
}

fn transport(reason: impl std::fmt::Display) -> LinkError {
    LinkError::Transport {
        reason: reason.to_string(),
    }
}

/// The error of a reply that does not answer the request.
fn failure(response: Response) -> LinkError {
    match response {
        Response::Error {
            code: ErrorCode::Refused,
            message,
        } => LinkError::Refused { reason: message },
        Response::Error {
            code: ErrorCode::Unavailable,
            message,
        } => LinkError::Unavailable { reason: message },
        Response::Error { message, .. } => transport(message),
        other => transport(format!("unexpected reply: {other:?}")),
    }
}

impl CoreLink {
    pub fn new(socket: PathBuf, timeout: Duration) -> Self {
        Self { socket, timeout }
    }

    /// Sends `request` and decodes the reply that follows the hello.
    fn call(&self, request: &Request) -> Result<Response, LinkError> {
        let line = serde_json::to_string(request).map_err(transport)?;
        let lines = server::request(&self.socket, &line, self.timeout).map_err(transport)?;
        let reply = lines.get(1).ok_or_else(|| transport("the core sent no reply"))?;
        serde_json::from_str(reply).map_err(transport)
    }
}

impl Link for CoreLink {
    fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
        match self.call(&Request::Page { query: q.clone() })? {
            Response::Page { page } => Ok(*page),
            other => Err(failure(other)),
        }
    }

    fn act(&mut self, a: &Action) -> Result<Done, LinkError> {
        match self.call(&Request::Act { action: a.clone() })? {
            Response::Done { seq } => Ok(Done { seq }),
            other => Err(failure(other)),
        }
    }
}
