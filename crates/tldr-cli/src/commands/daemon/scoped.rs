//! Per-request walk record for the daemon (TRDD-3RTDMPCX).
//!
//! The daemon serves many requests at once, on tokio worker threads, and a
//! request can change thread at every `.await`. A [`WalkScope`] is therefore
//! entered on each `poll` of the request future ([`ScopedFuture`]), not once
//! per request: the thread-local it sets is right for exactly the synchronous
//! stretch that runs inside that poll, which is where the walks happen.
//!
//! When a request could not open a folder, its answer is wrapped (see
//! [`attach_walk_issues`]) in `{"result": <answer>, "walk_issues": [...]}`;
//! the CLI client ([`take_walk_issues`]) reads the issues back out and names
//! them in its own report. A request with no issue is answered unchanged.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use tldr_core::walker::{WalkIssue, WalkScope};

use super::types::DaemonResponse;

/// Key of the answer in the envelope (the client already unwraps it).
pub const ENVELOPE_RESULT_KEY: &str = "result";
/// Key of the list of issues in the envelope.
pub const ENVELOPE_ISSUES_KEY: &str = "walk_issues";

/// A future that runs `inner` with `scope` current on the thread of each poll.
pub struct ScopedFuture<F> {
    scope: WalkScope,
    // Boxed so no `unsafe` pin projection is needed; one allocation per request.
    inner: Pin<Box<F>>,
}

impl<F: Future> ScopedFuture<F> {
    /// Wrap `inner`.
    pub fn new(scope: WalkScope, inner: F) -> Self {
        Self {
            scope,
            inner: Box::pin(inner),
        }
    }
}

// The boxed inner future is `Unpin`, and so is everything else in the struct.
impl<F> Unpin for ScopedFuture<F> {}

impl<F: Future> Future for ScopedFuture<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        // The guard lives for this poll only, and is `!Send`: it can never be
        // held across an `.await` inside the future it guards.
        let _guard = this.scope.enter();
        this.inner.as_mut().poll(cx)
    }
}

/// The issues as the JSON list of the envelope.
fn issues_json(issues: &[WalkIssue]) -> serde_json::Value {
    serde_json::Value::Array(
        issues
            .iter()
            .map(|issue| {
                serde_json::json!({
                    "path": issue.path.as_ref().map(|p| p.display().to_string()),
                    "detail": issue.detail,
                })
            })
            .collect(),
    )
}

/// Put the issues a request recorded into its answer. No issue: the response
/// is returned as it is. An analysis answer (`DaemonResponse::Result`, an
/// object or an array alike) is wrapped in the envelope without being touched,
/// so a typed client still deserialises the original answer. Any other
/// response variant has no room for a field: `false` is returned in the second
/// place (`true` otherwise) and the caller logs the issues instead.
pub fn attach_walk_issues(
    response: DaemonResponse,
    issues: &[WalkIssue],
) -> (DaemonResponse, bool) {
    if issues.is_empty() {
        return (response, true);
    }
    match response {
        DaemonResponse::Result(answer) => (
            DaemonResponse::Result(serde_json::json!({
                ENVELOPE_RESULT_KEY: answer,
                ENVELOPE_ISSUES_KEY: issues_json(issues),
            })),
            true,
        ),
        other => (other, false),
    }
}

/// Client side: remove the `walk_issues` of an envelope from `value` and
/// return them. Only an object that carries BOTH the envelope keys counts, so
/// an ordinary answer that happens to have a `walk_issues` field is left alone.
pub fn take_walk_issues(value: &mut serde_json::Value) -> Vec<WalkIssue> {
    let Some(object) = value.as_object_mut() else {
        return Vec::new();
    };
    if !object.contains_key(ENVELOPE_RESULT_KEY) || !object.contains_key(ENVELOPE_ISSUES_KEY) {
        return Vec::new();
    }
    let Some(list) = object.remove(ENVELOPE_ISSUES_KEY) else {
        return Vec::new();
    };
    list.as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let path = item
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .map(PathBuf::from);
                    let detail = item
                        .get("detail")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    WalkIssue::new(path, detail)
                })
                .collect()
        })
        .unwrap_or_default()
}
