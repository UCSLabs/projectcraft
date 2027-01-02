//! Every connection ProjectCraft makes, and nothing else may make one (`cargo xtask layers`): a
//! problem report, sent by its owner's own click ([`report`]), and, where the owner agreed to it, whether a
//! new version is out ([`update`]) and its download ([`download`]). HTTPS only, checked by the system's own
//! certificate verifier; what a server answers is hostile. Empty in a browser.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg(not(target_arch = "wasm32"))]

pub mod download;
#[cfg(test)]
mod fake;
mod http;
pub mod report;
pub mod update;

/// Why a request came to nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetError {
    #[error("that isn't a secure web address")]
    Address,
    /// No connection was made, or it wasn't secure: nothing was sent.
    #[error("the server couldn't be reached")]
    Unreachable,
    #[error("the server took too long to answer")]
    TooSlow,
    #[error("the server's answer is too long")]
    TooLong,
    /// The connection was lost, or what came isn't an answer.
    #[error("the server's answer couldn't be read")]
    Garbled,
    #[error("the download couldn't be written")]
    Disk,
}
