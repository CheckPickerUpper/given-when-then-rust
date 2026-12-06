const reportSelectionParameters = {
  query: "q",
  status: "status",
  tag: "tag",
  output: "output",
  shortcuts: "shortcuts",
};

function caseLink(id) {
  const url = new URL(location.href);
  const { query, status, tag } = reportSelectionParameters;
  for (const parameter of [query, status, tag]) url.searchParams.delete(parameter);
  url.hash = encodeURIComponent(id);
  return url.href;
}

function caseAtFragment(cases) {
  try {
    return cases.get(decodeURIComponent(location.hash.slice(1)));
  } catch {
    return undefined;
  }
}

function bindCaseFiltering({ header, cases, refreshCaseBodies, openOutputMatch, selectionChanged }) {
  const search = header.querySelector("#case-search");
  const filtersToggle = header.querySelector(".filters-toggle");
  const filtersPanel = header.querySelector("#report-filters");
  const filterControls = header.querySelector(".filter-controls");
  const statusButtons = [...header.querySelectorAll("button.count")];
  const tagSelect = header.querySelector("#tag-filter");
  const searchOutput = header.querySelector("#search-output");
  const shortcuts = header.querySelector("#report-shortcuts");
  const clearFilters = header.querySelector(".clear-filters");
  const count = header.querySelector(".case-selection-count");
  const noMatch = document.querySelector(".no-match");
  const emptyMessage = noMatch.querySelector(".no-match-message");
  const clearSearch = noMatch.querySelector(".clear-search");
  const clearStatus = noMatch.querySelector(".clear-status-filter");

  const index = new Map();
  for (const entry of cases.values()) {
    const { row, body } = entry;
    const stepLabels = Array.from(body.querySelectorAll(".step-label"), label => label.textContent);
    const summary = row.querySelector(".problem-snippet")?.textContent ?? "";
    index.set(entry, {
      text: [row.dataset.search, ...stepLabels, summary].join(" ").toLowerCase(),
      tags: row.dataset.tags.split(" "),
    });
  }

  const groups = [...document.querySelectorAll("details.group")].map(disclosure => ({
    disclosure,
    wrapper: disclosure.parentElement,
    rows: [...disclosure.querySelectorAll(".case")],
  }));
  const problemGroups = [...document.querySelectorAll(".problem-group")].map(wrapper => ({
    disclosure: wrapper.querySelector(".problem-scenario"),
    wrapper,
    rows: [...wrapper.querySelectorAll(".problem")],
    matchingCount: wrapper.querySelector(".matching-group-count"),
  }));
  const problemCount = document.querySelector(".problem-count");
  const matchingProblemCount = document.querySelector(".matching-problem-count");
  const fullProblemCount = problemGroups.reduce((total, group) => total + group.rows.length, 0);

  const groupPreferences = new Map();
  for (const { disclosure } of [...groups, ...problemGroups]) {
    if (disclosure) groupPreferences.set(disclosure, { open: disclosure.open, whileFiltered: null });
  }

  let status = null;
  let filtering = false;
  let matchingLogs = [];
  let appliedSearch = location.search;
  const outputReveals = new Set();
  const termsFor = query => query.toLowerCase().split(/\s+/).filter(Boolean);
  const outputMatches = (entry, terms) => {
    const indexed = index.get(entry);
    const remaining = terms.filter(term => !indexed.text.includes(term));
    if (!searchOutput.checked || terms.length === 0) return remaining.length ? null : [];
    indexed.logs ??= Array.from(entry.body.querySelectorAll(".output-stream"), stream => ({
      stream,
      text: stream.querySelector(".test-output").textContent.toLowerCase(),
    }));
    if (!remaining.every(term => indexed.logs.some(log => log.text.includes(term)))) return null;
    return indexed.logs
      .filter(log => remaining.length
        ? remaining.some(term => log.text.includes(term))
        : terms.every(term => log.text.includes(term)))
      .map(log => log.stream);
  };

  const saveSelection = (hash = location.hash) => {
    const url = new URL(location.href);
    url.hash = hash;
    const values = [
      [reportSelectionParameters.query, search.value.trim()],
      [reportSelectionParameters.status, status],
      [reportSelectionParameters.tag, tagSelect?.value],
      [reportSelectionParameters.output, searchOutput.checked ? "1" : null],
      [reportSelectionParameters.shortcuts, shortcuts.checked ? null : "0"],
    ];
    for (const [parameter, value] of values) {
      if (value) url.searchParams.set(parameter, value);
      else url.searchParams.delete(parameter);
    }
    if (url.href !== location.href) history.replaceState(history.state, "", url);
    appliedSearch = location.search;
  };

  const reflectGroup = (disclosure, hasMatches, wasFiltering) => {
    const preference = groupPreferences.get(disclosure);
    if (filtering) {
      disclosure.open = hasMatches && (preference.whileFiltered ?? true);
    } else if (wasFiltering) {
      disclosure.open = preference.open;
      preference.whileFiltered = null;
    }
  };

  const reflectFilters = (tag, matchingCases, query) => {
    const active = [status, tag && `Tag ${tag}`].filter(Boolean);
    const summary = [`${matchingCases} of ${cases.size} cases shown`, ...active].join(" · ");
    if (count.textContent !== summary) count.textContent = summary;
    const label = active.length ? `Filters (${active.length})` : "Filters";
    if (filtersToggle.textContent !== label) filtersToggle.textContent = label;
    filtersToggle.toggleAttribute("data-active", active.length > 0);
    clearFilters.hidden = active.length === 0;
    filterControls.hidden = !tagSelect && active.length === 0;
    for (const button of statusButtons) {
      button.setAttribute("aria-pressed", String(button.dataset.status === status));
    }

    noMatch.hidden = matchingCases !== 0;
    clearSearch.hidden = !query;
    clearStatus.hidden = status === null;
    if (matchingCases === 0) {
      const restriction = [status && `with status ${status}`, tag && `tagged “${tag}”`]
        .filter(Boolean).join(" ");
      const subject = restriction ? `No cases ${restriction}` : "No cases";
      emptyMessage.textContent = query ? `${subject} match “${query}”.` : `${subject}.`;
    }
  };

  const revealMatchingLogs = () => {
    const unwatched = new Set(outputReveals);
    const revealForOutput = disclosure => {
      if (!disclosure.open) {
        disclosure.open = true;
        outputReveals.add(disclosure);
      }
      unwatched.delete(disclosure);
    };
    for (const { entry, logs } of matchingLogs) openOutputMatch(entry, logs, revealForOutput);
    for (const disclosure of unwatched) {
      outputReveals.delete(disclosure);
      disclosure.open = false;
    }
  };

  const applySelection = () => {
    const query = search.value.trim();
    const tag = tagSelect?.value || null;
    const terms = termsFor(query);
    const wasFiltering = filtering;
    filtering = status !== null || tag !== null || terms.length !== 0;
    let matchingCases = 0;
    matchingLogs = [];
    for (const entry of cases.values()) {
      const { row, problem } = entry;
      const allowed = (status === null || row.dataset.status === status) &&
        (tag === null || index.get(entry).tags.includes(tag));
      const logs = allowed ? outputMatches(entry, terms) : null;
      const matching = logs !== null;
      row.hidden = !matching;
      if (problem) problem.hidden = !matching;
      if (!matching) continue;
      matchingCases += 1;
      if (logs.length) matchingLogs.push({ entry, logs });
    }
    for (const { disclosure, wrapper, rows } of groups) {
      const hasMatches = rows.some(row => !row.hidden);
      wrapper.hidden = filtering && !hasMatches;
      reflectGroup(disclosure, hasMatches, wasFiltering);
    }
    let matchingProblems = 0;
    for (const { disclosure, wrapper, rows, matchingCount } of problemGroups) {
      const matching = rows.filter(row => !row.hidden).length;
      matchingProblems += matching;
      wrapper.hidden = matching === 0;
      if (disclosure) {
        reflectGroup(disclosure, matching !== 0, wasFiltering);
        matchingCount.hidden = matching === rows.length;
        matchingCount.textContent = `${matching} of `;
      }
    }
    if (problemCount) {
      problemCount.hidden = matchingProblems !== fullProblemCount;
      matchingProblemCount.hidden = !problemCount.hidden;
      matchingProblemCount.textContent = matchingProblems === 0
        ? "No matching problems"
        : `${matchingProblems} matching ${matchingProblems === 1 ? "problem" : "problems"}`;
    }

    revealMatchingLogs();
    refreshCaseBodies();
    reflectFilters(tag, matchingCases, query);
    selectionChanged();
  };

  const applyUserSelection = () => {
    applySelection();
    const linked = caseAtFragment(cases);
    saveSelection(linked?.row.hidden ? "" : location.hash);
  };

  const readSelection = () => {
    const parameters = new URLSearchParams(location.search);
    search.value = parameters.get(reportSelectionParameters.query) ?? "";
    const selectedStatus = parameters.get(reportSelectionParameters.status);
    status = statusButtons.some(button => button.dataset.status === selectedStatus) ? selectedStatus : null;
    if (tagSelect) {
      const selectedTag = parameters.get(reportSelectionParameters.tag);
      tagSelect.value = [...tagSelect.options].some(option => option.value === selectedTag) ? selectedTag : "";
    }
    searchOutput.checked = parameters.get(reportSelectionParameters.output) === "1";
    shortcuts.checked = parameters.get(reportSelectionParameters.shortcuts) !== "0";
  };

  const clearCaseConflicts = entry => {
    if (status !== null && status !== entry.row.dataset.status) status = null;
    if (tagSelect?.value && !index.get(entry).tags.includes(tagSelect.value)) tagSelect.value = "";
    if (outputMatches(entry, termsFor(search.value.trim())) === null) search.value = "";
    outputReveals.delete(entry.row);
  };

  filtersToggle.addEventListener("click", () => {
    const opening = filtersPanel.hidden;
    filtersPanel.hidden = !opening;
    filtersToggle.setAttribute("aria-expanded", String(opening));
  });
  document.addEventListener("click", event => {
    const disclosure = event.target.closest("summary")?.parentElement;
    if (!disclosure || event.defaultPrevented) return;
    outputReveals.delete(disclosure);
    const preference = groupPreferences.get(disclosure);
    if (!preference) return;
    preference.open = !disclosure.open;
    if (filtering) preference.whileFiltered = preference.open;
    if (preference.open && matchingLogs.length) requestAnimationFrame(revealMatchingLogs);
  });
  for (const button of statusButtons) {
    button.addEventListener("click", () => {
      status = status === button.dataset.status ? null : button.dataset.status;
      applyUserSelection();
    });
  }
  tagSelect?.addEventListener("change", applyUserSelection);
  searchOutput.addEventListener("change", applyUserSelection);
  shortcuts.addEventListener("change", () => saveSelection());
  clearFilters.addEventListener("click", () => {
    status = null;
    if (tagSelect) tagSelect.value = "";
    applyUserSelection();
    filtersToggle.focus();
  });
  clearStatus.addEventListener("click", () => {
    status = null;
    applyUserSelection();
    search.focus();
  });
  search.addEventListener("input", applyUserSelection);
  const clearQuery = () => {
    search.value = "";
    applyUserSelection();
    search.focus();
  };
  clearSearch.addEventListener("click", clearQuery);
  search.addEventListener("keydown", event => {
    if (event.key === "Escape") {
      event.preventDefault();
      clearQuery();
    }
  });

  return {
    search,
    shortcutsEnabled: () => shortcuts.checked,
    restore: entry => {
      const addressSearchChanged = location.search !== appliedSearch;
      readSelection();
      if (entry) clearCaseConflicts(entry);
      applySelection();
      saveSelection();
      return addressSearchChanged;
    },
    allowLinkedCase: entry => {
      clearCaseConflicts(entry);
      applySelection();
      saveSelection();
    },
  };
}
