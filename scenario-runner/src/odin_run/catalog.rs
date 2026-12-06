//! Discover and save the scenario catalogs of one Odin test binary.

use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{CatalogFragment, FeatureSection, ScenarioCatalog};
use given_when_then_report::{BinaryEvidence, Exclusion, TestSelection, scenario_native_tests};
use serde::Deserialize;

use super::{NativeSelection, OdinRunRefusal, PackageCoverage};
use crate::run_refusal::{RunRefusal, captured_output};

pub(super) enum CatalogPresence {
    DeclaredScenarios,
    Empty,
}

pub(super) struct CollectedCatalogs {
    pub(super) presence: CatalogPresence,
    pub(super) evidence: Vec<BinaryEvidence>,
}

#[derive(Deserialize)]
struct DependencyCatalog {
    directory: Utf8PathBuf,
    // The file also carries source locations that ScenarioCatalog does not consume.
    catalog: serde_json::Value,
}

struct CatalogFile {
    directory: Utf8PathBuf,
    path: Utf8PathBuf,
    bytes: Vec<u8>,
}

pub(super) fn collect(
    coverage: PackageCoverage,
    directory: &Utf8Path,
    manifest: &Utf8Path,
    catalogs: &Utf8Path,
    output_name: &str,
    selection: &NativeSelection,
    cataloged: &mut BTreeSet<Utf8PathBuf>,
) -> Result<CollectedCatalogs, RunRefusal> {
    let mut command = Command::new("gwt");
    command.args(["catalog", "--json"]);
    let files = match coverage {
        PackageCoverage::Root => {
            let output = captured_output(command.arg(directory))?;
            vec![CatalogFile {
                directory: directory.to_owned(),
                path: catalogs.join(format!("{output_name}.json")),
                bytes: output.into_bytes(),
            }]
        }
        PackageCoverage::Dependencies => {
            let output = captured_output(command.arg("--dependencies").arg(manifest))?;
            dependency_catalogs(&output, manifest, catalogs, output_name)?
        }
    };
    collect_catalog_files(files, selection, cataloged)
}

fn dependency_catalogs(
    output: &str,
    manifest: &Utf8Path,
    catalogs: &Utf8Path,
    output_name: &str,
) -> Result<Vec<CatalogFile>, OdinRunRefusal> {
    let bundle: Vec<DependencyCatalog> =
        serde_json::from_str(output).map_err(|source| OdinRunRefusal::DependencyCatalog {
            manifest: manifest.to_owned(),
            source,
        })?;
    bundle
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let path = catalogs.join(format!("{output_name}-{index}.json"));
            let bytes = serde_json::to_vec(&entry.catalog).map_err(|source| {
                OdinRunRefusal::EncodeCatalog {
                    path: path.clone(),
                    source,
                }
            })?;
            Ok(CatalogFile {
                directory: entry.directory,
                path,
                bytes,
            })
        })
        .collect()
}

fn collect_catalog_files(
    files: Vec<CatalogFile>,
    selection: &NativeSelection,
    cataloged: &mut BTreeSet<Utf8PathBuf>,
) -> Result<CollectedCatalogs, RunRefusal> {
    let mut presence = CatalogPresence::Empty;
    let mut evidence = Vec::new();
    for file in files {
        let catalog: ScenarioCatalog =
            serde_json::from_slice(&file.bytes).map_err(|source| OdinRunRefusal::Catalog {
                package: file.directory.clone(),
                path: file.path.clone(),
                source,
            })?;
        if catalog.features.is_empty() && catalog.matchers.is_empty() {
            continue;
        }
        presence = CatalogPresence::DeclaredScenarios;
        if !cataloged.insert(file.directory.clone()) {
            continue;
        }
        fs::write(&file.path, &file.bytes).map_err(|source| OdinRunRefusal::Artifact {
            path: file.path,
            source,
        })?;
        let tests = test_selection(&catalog, selection);
        let id = file.directory.into_string();
        evidence.push(BinaryEvidence::from_catalog(
            id.clone(),
            CatalogFragment {
                module: id,
                catalog,
            },
            tests,
        ));
    }
    Ok(CollectedCatalogs { presence, evidence })
}

fn test_selection(catalog: &ScenarioCatalog, selection: &NativeSelection) -> TestSelection {
    let names = catalog
        .features
        .iter()
        .flat_map(|feature| &feature.sections)
        .flat_map(|section| match section {
            FeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
            FeatureSection::Rule { scenarios, .. } => scenarios.as_slice(),
        })
        .flat_map(|scenario| scenario_native_tests(&scenario.body))
        .collect::<BTreeSet<_>>();
    let (selected, excluded): (Vec<_>, Vec<_>) =
        names.into_iter().partition(|name| selection.includes(name));
    TestSelection::from_native_cases(
        selected.into_iter().map(str::to_owned),
        excluded
            .into_iter()
            .map(|name| (name.to_owned(), Exclusion::NameFilter)),
    )
}
