use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::Metadata;
use nextest_metadata::RustBinaryId;

use crate::cargo_test_arguments::{CargoBuildScope, cargo_arguments_without_test_name};
use crate::cargo_test_listing::{
    CargoListingPurpose, CargoListingRequest, list_cargo_test_binaries,
};
use crate::catalog_tests::CatalogedBinary;
use crate::libtest_arguments::{append_libtest_exact_names, libtest_arguments_without_test_names};
use crate::rerun_invocation::cargo_target_arguments;
use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{
    CargoTool, ListedBinary, RunnerCommands, RunnerExecution, ScopedCargoCommand, cargo_arguments,
    test_binary_arguments,
};
use crate::scenario_filters::ScenarioFilters;
use crate::test_selection::NativeTest;

pub(crate) fn cargo_target_executions(
    commands: &RunnerCommands<'_>,
    cargo_tool: &CargoTool,
    metadata: &Metadata,
    run: &RunDirectory,
    filters: &ScenarioFilters,
    selected: BTreeSet<NativeTest>,
    binaries: &[CatalogedBinary],
) -> Result<RunnerExecution, RunRefusal> {
    let mut targets = BTreeMap::<RustBinaryId, BTreeSet<NativeTest>>::new();
    for test in selected {
        targets.entry(test.binary.clone()).or_default().insert(test);
    }
    let original_binaries: BTreeMap<_, _> = binaries
        .iter()
        .map(|binary| (binary.evidence.id.as_str(), &binary.path))
        .collect();
    let mut scoped_commands = Vec::new();
    let original_arguments = commands.raw_arguments();
    for (binary, tests) in targets {
        let arguments = cargo_arguments_for_scenarios(
            original_arguments,
            CargoBuildScope::Target {
                package: binary.components().package_name,
                arguments: cargo_target_arguments(&binary)?,
            },
            tests.iter().map(|test| test.name.as_str()),
        )?;
        let listed = list_cargo_selection(cargo_tool, metadata, &arguments).map_err(|source| {
            RunRefusal::ScenarioCargoScope {
                binary: binary.clone(),
                arguments: original_arguments.to_vec(),
                source: Box::new(source),
            }
        })?;
        verify_scenario_tests(filters, &arguments, tests, &listed)?;
        for scoped in &listed {
            if let Some(original) = original_binaries.get(scoped.id.as_str())
                && **original != scoped.path
            {
                return Err(RunRefusal::ScenarioCargoBinaryChanged {
                    binary: scoped.id.clone(),
                    original: (*original).clone(),
                    scoped: scoped.path.clone(),
                });
            }
        }
        scoped_commands.push(ScopedCargoCommand {
            binary,
            command: commands.run_command_with_arguments(cargo_tool, run, &arguments),
        });
    }
    Ok(RunnerExecution::CargoTargets {
        commands: scoped_commands,
        original_arguments: original_arguments.to_vec(),
    })
}

pub(crate) fn list_cargo_selection(
    cargo_tool: &CargoTool,
    metadata: &Metadata,
    arguments: &[String],
) -> Result<Vec<ListedBinary>, RunRefusal> {
    Ok(list_cargo_test_binaries(&CargoListingRequest {
        cargo_tool,
        metadata,
        cargo_arguments: cargo_arguments(arguments),
        test_binary_arguments: test_binary_arguments(arguments),
        purpose: CargoListingPurpose::Selection,
    })?
    .binaries)
}

pub(crate) fn verify_scenario_tests(
    filters: &ScenarioFilters,
    arguments: &[String],
    mut missing: BTreeSet<NativeTest>,
    listed: &[ListedBinary],
) -> Result<(), RunRefusal> {
    let unexpected: Vec<_> = listed_native_tests(listed)
        .filter(|test| !missing.remove(test))
        .collect();
    if !missing.is_empty() || !unexpected.is_empty() {
        return Err(RunRefusal::ScenarioFilterMismatch {
            filters: Box::new(filters.clone()),
            missing: missing.into_iter().collect(),
            unexpected,
            arguments: arguments.to_vec(),
        });
    }
    Ok(())
}

pub(crate) fn listed_native_tests(binaries: &[ListedBinary]) -> impl Iterator<Item = NativeTest> {
    binaries.iter().flat_map(|binary| {
        binary
            .selection
            .selected_test_names()
            .map(|name| NativeTest {
                binary: binary.id.clone(),
                name: name.to_owned(),
            })
    })
}

pub(crate) fn cargo_arguments_for_scenarios<'name>(
    arguments: &[String],
    scope: CargoBuildScope<'_>,
    names: impl IntoIterator<Item = &'name str>,
) -> Result<Vec<String>, RunRefusal> {
    let mut retained = cargo_arguments_without_test_name(cargo_arguments(arguments), scope)?;
    retained.push("--".to_owned());
    retained.extend(libtest_arguments_without_test_names(
        test_binary_arguments(arguments),
    )?);
    append_libtest_exact_names(&mut retained, names);
    Ok(retained)
}
