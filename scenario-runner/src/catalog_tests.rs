use std::fs::File;
use std::io::{self, BufReader};
use std::process::Command;
use std::thread::{self, ScopedJoinHandle};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{CATALOG_DIRECTORY_VARIABLE, CatalogFragment};
use given_when_then::{JsonDirectoryEntry, json_directory_entries};
use thiserror::Error;

use crate::run_refusal::{RunRefusal, captured_output};
use crate::runner_invocation::ListedBinary;
use crate::test_selection::TestSelection;

const MAX_CATALOG_WORKERS: usize = 4;

#[derive(Debug)]
pub(crate) struct BinaryEvidence {
    pub(crate) id: String,
    pub(crate) selection: TestSelection,
    pub(crate) catalogs: Vec<CatalogFragment>,
}

impl BinaryEvidence {
    #[must_use]
    pub(crate) fn catalog_count(&self) -> usize {
        self.catalogs.len()
    }
}

#[derive(Debug, Error)]
pub(crate) enum CatalogReadRefusal {
    #[error("Cannot read the catalog directory {directory} of {binary}: {source}")]
    ReadDirectory {
        binary: String,
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot read an entry of the catalog directory {directory} of {binary}: {source}")]
    ReadEntry {
        binary: String,
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(
        "The catalog directory {directory} of {binary} holds a file whose name is not UTF-8: {name:?}"
    )]
    FileName {
        binary: String,
        directory: Utf8PathBuf,
        name: String,
    },
    #[error("Cannot open the catalog file {file}: {source}")]
    Open {
        file: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode the catalog file {file}: {source}")]
    Decode {
        file: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

pub(crate) struct CatalogedBinary {
    pub(crate) path: Utf8PathBuf,
    pub(crate) evidence: BinaryEvidence,
}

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

fn read_binary_catalogs(
    id: String,
    selection: TestSelection,
    directory: &Utf8Path,
) -> Result<BinaryEvidence, CatalogReadRefusal> {
    let entries =
        json_directory_entries(directory).map_err(|source| CatalogReadRefusal::ReadDirectory {
            binary: id.clone(),
            directory: directory.to_owned(),
            source,
        })?;
    let mut fragments = Vec::new();
    for entry in entries {
        let name = match entry {
            JsonDirectoryEntry::File(name) => name,
            JsonDirectoryEntry::Unreadable(source) => {
                return Err(CatalogReadRefusal::ReadEntry {
                    binary: id.clone(),
                    directory: directory.to_owned(),
                    source,
                });
            }
            JsonDirectoryEntry::NonUtf8Name(name) => {
                return Err(CatalogReadRefusal::FileName {
                    binary: id.clone(),
                    directory: directory.to_owned(),
                    name: name.to_string_lossy().into_owned(),
                });
            }
        };
        let file = directory.join(&name);
        let input = File::open(&file).map_err(|source| CatalogReadRefusal::Open {
            file: file.clone(),
            source,
        })?;
        let fragment: CatalogFragment = serde_json::from_reader(BufReader::new(input))
            .map_err(|source| CatalogReadRefusal::Decode { file, source })?;
        fragments.push((fragment.module.clone(), name, fragment));
    }
    fragments.sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
    Ok(BinaryEvidence {
        id,
        selection,
        catalogs: fragments
            .into_iter()
            .map(|(_, _, fragment)| fragment)
            .collect(),
    })
}
