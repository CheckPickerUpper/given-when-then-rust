//! Collects decoded catalogs from the ignored tests of each listed binary.

use std::process::Command;
use std::thread::{self, ScopedJoinHandle};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::CATALOG_DIRECTORY_VARIABLE;
use given_when_then_report::{BinaryEvidence, read_binary_catalogs};

use crate::run_refusal::{RunRefusal, captured_output};
use crate::runner_invocation::ListedBinary;

const MAX_CATALOG_WORKERS: usize = 4;

/// A listed executable and its decoded catalog evidence.
pub(crate) struct CatalogedBinary {
    pub(crate) path: Utf8PathBuf,
    pub(crate) evidence: BinaryEvidence,
}

/// Saves and reads each binary's catalogs in its own directory under `catalogs`.
pub(crate) fn record_catalogs(
    binaries: Vec<ListedBinary>,
    catalogs: &Utf8Path,
) -> Result<Vec<CatalogedBinary>, RunRefusal> {
    let binary_count = binaries.len();
    let group_size = binary_count.div_ceil(MAX_CATALOG_WORKERS);
    let mut binaries = binaries.into_iter().enumerate();
    thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..MAX_CATALOG_WORKERS {
            let group: Vec<_> = binaries.by_ref().take(group_size).collect();
            let Some((_, first)) = group.first() else {
                break;
            };
            let first_binary = first.id.clone();
            let worker = thread::Builder::new()
                .spawn_scoped(scope, move || {
                    group
                        .into_iter()
                        .map(|(index, binary)| {
                            record_binary_catalogs(binary, &catalogs.join(index.to_string()))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .map_err(|source| RunRefusal::StartCatalogWorker {
                    binary: first_binary,
                    source,
                });
            workers.push(worker);
        }

        // Every group covers consecutive binary positions, so joining in group order
        // keeps both the catalog order and the first refusal independent of scheduling.
        let joined: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.map(ScopedJoinHandle::join))
            .collect();
        let mut recorded = Vec::with_capacity(binary_count);
        for result in joined {
            let catalogs = match result? {
                Ok(catalogs) => catalogs?,
                Err(payload) => std::panic::resume_unwind(payload),
            };
            recorded.extend(catalogs);
        }
        Ok(recorded)
    })
}

fn record_binary_catalogs(
    binary: ListedBinary,
    directory: &Utf8Path,
) -> Result<CatalogedBinary, RunRefusal> {
    std::fs::create_dir(directory).map_err(|source| RunRefusal::CreateDirectory {
        directory: directory.to_owned(),
        source,
    })?;
    if !binary.catalog_tests.is_empty() {
        let mut run = Command::new(&binary.path);
        run.current_dir(&binary.cwd)
            .args(["--ignored", "--exact"])
            .args(&binary.catalog_tests)
            .env(CATALOG_DIRECTORY_VARIABLE, directory);
        captured_output(&mut run)?;
    }
    let evidence = read_binary_catalogs(binary.id.to_string(), binary.selection, directory)?;
    Ok(CatalogedBinary {
        path: binary.path,
        evidence,
    })
}
