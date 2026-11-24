//! The handshake that begins a debugging session.
//!
//! The order matters and adapters differ in how much of it they forgive: the program is
//! launched, the adapter says when it is ready for breakpoints, the editor sends them all,
//! and only then tells it the program may run. Some adapters answer `launch` right away and
//! some only once the program runs, so its answer is not waited for until the end.

use std::path::{Path, PathBuf};

use futures::future::{Either, select};
use serde_json::Value;

use crate::protocol::{
    Attach, Breakpoint, Capabilities, ConfigurationDone, Initialize, InitializeArguments, Launch,
    SetBreakpoints, SetBreakpointsArguments, Source,
};
use crate::{Breakpoints, Client, DapError};

/// What a session starts with.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Names the adapter to it.
    pub adapter_id: String,
    /// The arguments of `launch` or `attach`.
    pub arguments: Value,
    /// Whether to attach instead of launching.
    pub attach: bool,
    /// The breakpoints to start with.
    pub breakpoints: Breakpoints,
}

/// What the adapter made of the start.
#[derive(Debug, Clone)]
pub struct Started {
    /// What the adapter can do.
    pub capabilities: Capabilities,
    /// How it placed the breakpoints of each file, in the order they were sent.
    pub placed: Vec<(PathBuf, Vec<Breakpoint>)>,
}

/// Starts the session on `client`: returns once the program runs, or the adapter refused.
pub async fn start(client: &Client, plan: Plan) -> Result<Started, DapError> {
    let capabilities = client
        .request::<Initialize>(&InitializeArguments::new(&plan.adapter_id))
        .await?;
    client.set_capabilities(capabilities.clone());
    let mut begin = if plan.attach {
        client.request::<Attach>(&plan.arguments)
    } else {
        client.request::<Launch>(&plan.arguments)
    };
    let ready = Box::pin(client.initialized());
    // The program may refuse to start before the adapter is ready for anything else.
    let mut answered = false;
    match select(ready, &mut begin).await {
        Either::Left((true, _)) => {}
        Either::Left((false, _)) => return Err(DapError::AdapterExited),
        Either::Right((outcome, ready)) => {
            outcome?;
            answered = true;
            if !ready.await {
                return Err(DapError::AdapterExited);
            }
        }
    }
    let mut placed = Vec::new();
    for path in plan.breakpoints.files() {
        match set_breakpoints(client, path, &plan.breakpoints).await {
            Ok(answers) => placed.push((path.to_path_buf(), answers)),
            // Breakpoints that cannot be set are no reason not to debug.
            Err(error) => tracing::warn!(%error, path = %path.display(), "breakpoints not set"),
        }
    }
    if capabilities.supports_configuration_done_request {
        client.request::<ConfigurationDone>(&None).await?;
    }
    if !answered {
        begin.await?;
    }
    Ok(Started {
        capabilities,
        placed,
    })
}

/// Sends the breakpoints of `path` that are in effect, replacing what the adapter had.
pub fn set_breakpoints(
    client: &Client,
    path: &Path,
    breakpoints: &Breakpoints,
) -> impl Future<Output = Result<Vec<Breakpoint>, DapError>> + Send + use<> {
    let call = client.request::<SetBreakpoints>(&SetBreakpointsArguments {
        source: Source::file(path.to_path_buf()),
        breakpoints: breakpoints.requests(path),
    });
    async move { Ok(call.await?.breakpoints) }
}
