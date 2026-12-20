# HTML report

Every run writes a `run-input.json` file and hands it to `gwt-report`, which produces a standalone `report.html` page and a matching `report.json` file. Open the [live HTML report demo](https://checkpickerupper.github.io/given-when-then-rust/) to try the search, filters, and step diffs in your browser.

![Standalone HTML report showing a failing step diff, syntax-highlighted source frame, expected failure row, and expanded retry attempt](../assets/report-overview.png)

## Case statuses

Cases appear in the report in the order below:

| Status | Meaning |
| --- | --- |
| **Failed** | The final attempt panicked, failed an assertion, or nextest rejected an eventual pass. |
| **Unexpected pass** | The final attempt matched a `.failing()` comparison in `Then`. Remove `.failing()` once the fix is in place. |
| **Incomplete** | The case was selected to run, yet the run directory has no readable saved result for it. |
| **Not yet proven** | The final attempt mismatched a `.failing()` comparison in `Then` as expected. |
| **Passed** | The final attempt passed, with or without earlier failed retry attempts. |
| **Not run** | Scenario filters, native runner selection, or `#[ignore = "<reason>"]` excluded the case. |
| **To do** | The scenario was declared with `todo` and has only its sentence. |

## Interactive controls

The report header holds search, status chips, a counted tag filter, a toggle to include captured test output in search, and a shortcuts toggle:

- Press `/` to focus the search box (`#case-search`).
- Press `Escape` while inside the search box to clear the search query.
- Press `j` to jump to the next visible problem and `k` to jump to the previous visible problem. Shortcuts apply when the shortcuts toggle is enabled and focus is not inside an input, textarea, select, or contenteditable element.

Expanding a case reveals:

- Step-placed diffs that show Expected and Received values directly under the step that failed or matched unexpectedly.
- Collapsible syntax-highlighted source frames for failure locations (with helper call-site lines).
- Retry attempt history when a runner recorded more than one attempt.
- A **Copy rerun command** button on runnable cases that copies the single-case `cargo given-when-then rerun` command.

## Run directory layout

Each run creates a unique directory named `run-<YYYYMMDDTHHMMSSZ>-<random>/` under the report directory (`target/given-when-then` by default for Rust):

- `report.html`: Standalone HTML page rendered by `gwt-report` to open in a browser.
- `report.json`: Machine-readable report rendered by `gwt-report` with `schema_version: 1`.
- `run-input.json`: Runner input written by `cargo given-when-then` (`schema_version: 1`) and read by `gwt-report render`.
- `attempts/`: One JSON file per test attempt, written by tests when `GIVEN_WHEN_THEN_RECORD_DIR` is set by the runner.
- `catalogs/`: One catalog JSON file per compiled test binary.
- `junit.xml` and `nextest-tool-config.toml`: Created for `nextest` runs so nextest writes JUnit XML with captured stdout and stderr into the run directory.

## Provenance checks

Before running tests and again right after they finish, `cargo given-when-then` reads:

- The Git `HEAD` commit.
- The Git worktree status.
- The SHA-256 digest of every compiled test binary.

If any reading changes during execution, the report flags the change in the page header and in **Run details** alongside test discovery timings.

## Settings

Configure report behavior with either `.config/given-when-then.toml` or `given-when-then.toml` at the workspace root. Placing files at both paths exits with code `2`.

Every key is optional. Unknown keys or invalid values exit with code `2` before any tests are listed or run. Validate a settings file on its own with `cargo given-when-then check-settings <PROJECT>`.

| Key | Accepted values | Default | Notes |
| --- | --- | --- | --- |
| `title` | Any string | `"Scenario report"` | Page title shown in `report.html`. |
| `open` | `"always"`, `"on-failure"`, `"never"` | `"never"` | Controls browser launch after writing `report.html`. `"on-failure"` opens for **Failed**, **Unexpected pass**, or **Incomplete** runs. |
| `slow` | Positive duration string such as `"2s"` or `"500ms"` | `"5s"` | Marks a case slow when its latest attempt takes at least this long. Zero and negative values are refused. |
| `retries` | Non-negative integer (`u32`) | `0` | Rust suites configure retries in a nextest profile rather than this key. |

Example `.config/given-when-then.toml`:

```toml
title = "Checkout acceptance"
open = "on-failure"
slow = "2s"
retries = 0
```
