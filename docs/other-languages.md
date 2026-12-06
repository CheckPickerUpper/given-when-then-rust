# Other languages

`cargo given-when-then` runs or renders scenario suites from Gleam, Odin, Go, and roblox-ts (Luau) into the same `report.json` and `report.html` format used for Rust.

## Gleam

Run one or more Erlang-target Gleam projects directly:

```sh
cargo given-when-then gleam <PROJECTS>... [--report-dir <PATH>] [--tag <TAG>] [--behavior <ID>] [--feature <NAME>]
```

By default, run directories are written to `<project>/build/given-when-then`. The runner reads `retries` from `.config/given-when-then.toml` or `given-when-then.toml`. Saved Gleam reports also work with `cargo given-when-then rerun --from <report.json> --case <case>`.

## Odin

Build and run Odin test packages directly:

```sh
cargo given-when-then odin [--report-dir <PATH>] [--tag <TAG>] [--behavior <ID>] [--feature <NAME>] <ARGUMENTS>...
```

Supply one or more Odin package directories followed by Odin build flags or `-tests:<names>`. By default, run directories are written to `<repository>/target/given-when-then`. The runner reads `retries` from `.config/given-when-then.toml` or `given-when-then.toml`.

## Go

A Go scenario runner writes a run directory holding the scenario catalog, the `go test -json` event stream, and optional retry captures.

Before executing tests, it validates project settings with:

```sh
cargo given-when-then check-settings <PROJECT>
```

After tests finish, it renders the run directory with:

```sh
cargo given-when-then render-go [--retry-history] <RUN_DIRECTORY>
```

Passing `--retry-history` requires the retry history files written by an opt-in Go retry run. `render-go` writes `report.json` and `report.html`, opens the page when the project's `open` setting asks for it, and exits `0` when the report is written (or `2` if refused).

## roblox-ts (Luau)

A Luau scenario runner executes roblox-ts tests with Lune (the standalone Luau runtime), saves `catalogs/catalog.json` and Lune output streams into a run directory, and calls:

```sh
cargo given-when-then render-luau <RUN_DIRECTORY>
```

`render-luau` writes per-attempt files in `attempts/`, `report.json`, and `report.html`, opens the page when the project's `open` setting asks for it, and exits as a run does (`0`, `3`, or Lune's exit code). The rendered report shows `--tag`, `--behavior`, and `--feature` filters in **Run details**, lists excluded cases as **Not run**, and fills example row values into step sentences. **Run details** also records the Git commit, Git worktree status, and the built place file's SHA-256 read before and after the run. When any reading changes during the run, the header flags the change as it does for Rust runs.

## Cross-language run comparison

`cargo given-when-then compare` accepts saved `report.json` files (schema versions 1, 2, and 3) produced by Rust, Go, roblox-ts (Luau), Gleam, or Odin runs:

```sh
cargo given-when-then compare --previous <OLD_REPORT_JSON> --current <NEW_REPORT_JSON> [--report-dir <PATH>]
```

See [Running scenarios](running-and-ci.md#comparing-two-runs) for comparison outputs.
