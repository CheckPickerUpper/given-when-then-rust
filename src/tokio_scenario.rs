#[cfg(feature = "tokio")]
use std::future::Future;

#[cfg(feature = "tokio")]
use thiserror::Error;

#[cfg(feature = "tokio")]
#[derive(Debug, Error)]
#[error("Cannot start the Tokio scenario runtime: {source}")]
pub(crate) struct TokioRuntimeRefusal {
    #[source]
    source: std::io::Error,
}

/// Drives the scenario future on the native test thread that tracks its steps.
#[cfg(feature = "tokio")]
pub fn run_tokio_scenario(body: impl Future<Output = ()>) {
    match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime.block_on(body),
        Err(source) => {
            let refusal = TokioRuntimeRefusal { source };
            eprintln!("{refusal}");
            std::panic::resume_unwind(Box::new(refusal));
        }
    }
}

#[cfg(feature = "tokio")]
#[doc(hidden)]
#[macro_export]
macro_rules! __run_tokio_scenario {
    ($body:expr) => {
        $crate::run_tokio_scenario($body)
    };
}

#[cfg(not(feature = "tokio"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __run_tokio_scenario {
    ($body:expr) => {
        ::core::compile_error!("Async scenarios require the `tokio` feature of `given-when-then`")
    };
}
