    const timeFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });
    const localizeTimes = root => {
      for (const time of root.querySelectorAll("time[datetime]:not([title], .run-start)")) {
        time.title = time.textContent;
        time.textContent = timeFormat.format(new Date(time.dateTime));
      }
    };
    const header = document.querySelector(".report-header");
    const sourceFrameSelector = ".frame-scroll > pre";
    const updateSourceCue = frame => {
      const canScrollRight = frame.scrollLeft < frame.scrollWidth - frame.clientWidth - 1;
      frame.parentElement.toggleAttribute("data-more-code", canScrollRight);
    };
    const revealSourceFrames = root => {
      for (const frame of root.querySelectorAll(sourceFrameSelector)) {
        if (frame.clientWidth === 0) continue;
        const caret = frame.querySelector(".giallo-caret-target");
        if (caret) {
          const gutter = frame.querySelector(".giallo-ln");
          const gutterWidth = gutter.getBoundingClientRect().width;
          const codeLeft = frame.getBoundingClientRect().left + frame.clientLeft + gutterWidth;
          const codeWidth = frame.clientWidth - gutterWidth;
          frame.scrollLeft += caret.getBoundingClientRect().left - codeLeft - codeWidth / 4;
        }
        updateSourceCue(frame);
      }
    };
    document.addEventListener("scroll", event => {
      if (event.target.matches?.(sourceFrameSelector)) updateSourceCue(event.target);
    }, { capture: true, passive: true });
    const stickyHeight = () => {
      if (getComputedStyle(header).position === "sticky") return header.getBoundingClientRect().height;
      return 0;
    };
    const measureHeader = () => document.documentElement.style.setProperty("--sticky-height", `${stickyHeight()}px`);
    measureHeader();
    new ResizeObserver(measureHeader).observe(header);
    window.addEventListener("resize", () => {
      measureHeader();
      for (const frame of document.querySelectorAll(sourceFrameSelector)) updateSourceCue(frame);
    });
    // Capture the rendered order before evidence moves between a case and its problem row.
    const matcherEvidence = Array.from(document.querySelectorAll("a.matcher-link"), (link, index) => {
      link.dataset.matcherSource = String(index);
      return { link, caseRow: link.closest("details.case") };
    });
    const cases = new Map();
    for (const row of document.querySelectorAll(".case")) {
      const body = row.querySelector(":scope > .case-body");
      const detached = document.createDocumentFragment();
      if (!row.open) detached.append(body);
      cases.set(row.dataset.case, { row, body, detached });
    }
    localizeTimes(document);
    const problems = [...document.querySelectorAll(".problem")];
    for (const problem of problems) cases.get(problem.dataset.case).problem = problem;
    const problemNavigation = header.querySelector(".problem-navigation");
    const problemPosition = header.querySelector(".problem-position");
    const visibleProblems = () => problems.filter(problem => !problem.hidden);
    let activeProblem = null;
    const updateProblemPosition = () => {
      if (!problemNavigation) return;
      const visible = visibleProblems();
      for (const button of problemNavigation.querySelectorAll("button")) button.disabled = visible.length === 0;
      const index = visible.indexOf(activeProblem);
      let text;
      if (visible.length === 0) text = "No problems match these filters";
      else if (index >= 0) text = `Problem ${index + 1} of ${visible.length} · ${activeProblem.dataset.status}`;
      else text = visible.length === 1 ? "1 problem" : `${visible.length} problems`;
      if (problemPosition.textContent !== text) problemPosition.textContent = text;
    };
    const selectProblem = problem => {
      if (activeProblem === problem) return;
      activeProblem?.removeAttribute("aria-current");
      activeProblem = problem;
      activeProblem?.setAttribute("aria-current", "true");
      updateProblemPosition();
    };
    const caseBodyIsVisible = disclosure =>
      !disclosure.closest("[hidden]") && !disclosure.parentElement.closest("details:not([open])");
    const reconcileCaseBody = (disclosure, open = disclosure.open) => {
      const { body, detached } = cases.get(disclosure.dataset.case);
      if (open && caseBodyIsVisible(disclosure)) {
        if (body.parentElement !== disclosure) {
          disclosure.append(body);
          localizeTimes(body);
          requestAnimationFrame(() => revealSourceFrames(body));
        }
      } else if (body.parentElement === disclosure) {
        detached.append(body);
      }
    };
    const openCaseBody = disclosure => {
      const { row, problem } = cases.get(disclosure.dataset.case);
      if (disclosure === row) {
        if (problem?.open) problem.open = false;
        if (activeProblem === problem) selectProblem(null);
      } else {
        if (row.open) row.open = false;
        selectProblem(disclosure);
      }
      reconcileCaseBody(disclosure, true);
    };
    const refreshCaseBodies = () => {
      for (const { row, problem } of cases.values()) {
        reconcileCaseBody(row);
        if (problem) reconcileCaseBody(problem);
      }
    };
    const openOutputMatch = ({ row, problem }, streams, reveal) => {
      const target = problem?.open && caseBodyIsVisible(problem) ? problem : row;
      if (!caseBodyIsVisible(target)) return;
      reveal(target);
      openCaseBody(target);
      for (const stream of streams) {
        for (let disclosure = stream; disclosure !== target;
            disclosure = disclosure.parentElement.closest("details")) {
          reveal(disclosure);
        }
      }
    };
    const caseFiltering = cases.size ? bindCaseFiltering({
      header, cases, refreshCaseBodies, openOutputMatch, selectionChanged: updateProblemPosition,
    }) : null;
    let pendingMatcherVisit = null;
    let matcherArrival = history.state?.matcherArrival;
    let matcherReturn;
    document.addEventListener("click", event => {
      const matcherLink = event.target.closest("a.matcher-link");
      if (matcherLink && matcherLink.hash !== location.hash &&
          !event.defaultPrevented && event.button === 0 &&
          !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
        const visit = crypto.getRandomValues(new Uint32Array(4)).join("-");
        const matcherDeparture = {
          visit,
          source: matcherLink.dataset.matcherSource,
          view: matcherLink.closest("details.problem") ? "problem" : "original",
        };
        history.replaceState({ ...history.state, matcherDeparture }, "");
        pendingMatcherVisit = { visit, hash: matcherLink.hash };
      }
      const summary = event.target.closest("details[data-case] > summary");
      if (summary && !summary.parentElement.open && !event.defaultPrevented) {
        openCaseBody(summary.parentElement);
      }
    });
    const trackMatcherEntry = () => {
      const visit = pendingMatcherVisit;
      pendingMatcherVisit = null;
      if (visit?.hash === location.hash) {
        history.replaceState({
          ...history.state, matcherArrival: visit.visit, matcherDeparture: undefined,
        }, "");
        matcherArrival = visit.visit;
        return;
      }
      const { matcherDeparture, matcherArrival: nextArrival } = history.state ?? {};
      const origin = matcherDeparture?.visit === matcherArrival ? matcherDeparture : undefined;
      matcherArrival = nextArrival;
      return origin;
    };
    const restoreMatcherOrigin = origin => {
      const evidence = matcherEvidence[origin.source];
      if (!evidence) return;
      const { link, caseRow } = evidence;
      if (caseRow) {
        const row = origin.view === "problem" ? cases.get(caseRow.dataset.case).problem : caseRow;
        openDisclosures(row);
        openCaseBody(row);
      }
      openDisclosures(link);
      if (!link.isConnected) return;
      link.focus({ preventScroll: true });
      const bounds = link.getBoundingClientRect();
      if (bounds.top < stickyHeight() || bounds.bottom > window.innerHeight) {
        link.scrollIntoView({ block: "center" });
      }
    };
    window.addEventListener("popstate", () => {
      const origin = trackMatcherEntry();
      // A query change can return without a fragment event. Otherwise the native
      // fragment navigation finishes before hashchange and may move focus.
      const focusEvent = caseFiltering?.restore() ? "popstate" : "hashchange";
      matcherReturn = origin && { origin, focusEvent };
      if (matcherReturn?.focusEvent === "popstate") restoreMatcherOrigin(origin);
    });
    window.addEventListener("hashchange", event => {
      if (new URL(event.newURL).hash !== location.hash) return;
      if (pendingMatcherVisit) trackMatcherEntry();
      const returning = matcherReturn;
      matcherReturn = undefined;
      if (returning && history.state?.matcherDeparture?.visit === returning.origin.visit) {
        if (returning.focusEvent === "hashchange") restoreMatcherOrigin(returning.origin);
        return;
      }
      const entry = caseAtFragment(cases);
      if (entry) {
        caseFiltering.allowLinkedCase(entry);
        revealCase(entry.row);
      }
    });
    const openDisclosures = target => {
      for (let disclosure = target.closest("details"); disclosure;
          disclosure = disclosure.parentElement.closest("details")) {
        disclosure.open = true;
      }
    };
    const revealCase = target => {
      openDisclosures(target);
      openCaseBody(target);
      measureHeader();
      const summary = target.querySelector(":scope > summary");
      summary.focus({ preventScroll: true });
      summary.scrollIntoView({ block: "start" });
    };
    document.addEventListener("toggle", event => {
      const disclosure = event.target;
      if (disclosure.matches("details.failure-source")) {
        if (disclosure.open) revealSourceFrames(disclosure);
        return;
      }
      if (disclosure.matches("details.group, details.problem-scenario")) {
        for (const row of disclosure.querySelectorAll("details[data-case][open]")) reconcileCaseBody(row);
        return;
      }
      if (!disclosure.matches("details[data-case]")) return;
      if (disclosure.open) {
        openCaseBody(disclosure);
      } else {
        reconcileCaseBody(disclosure);
        if (activeProblem === disclosure) selectProblem(null);
      }
    }, { capture: true });
    const jumpProblem = direction => {
      const visible = visibleProblems();
      if (visible.length === 0) return;
      let current = visible.indexOf(activeProblem);
      let index;
      switch (direction) {
        case "next":
          index = (current + 1) % visible.length;
          break;
        case "previous":
          if (current < 0) current = 0;
          index = (current + visible.length - 1) % visible.length;
          break;
      }
      revealCase(visible.at(index));
    };
    if (problemNavigation) {
      problemNavigation.querySelector(".problem-previous").addEventListener("click", () => jumpProblem("previous"));
      problemNavigation.querySelector(".problem-next").addEventListener("click", () => jumpProblem("next"));
    }
    document.addEventListener("keydown", event => {
      if (!caseFiltering?.shortcutsEnabled() || event.ctrlKey || event.metaKey || event.altKey ||
          event.target.closest("input, textarea, select, [contenteditable]:not([contenteditable='false'])")) return;
      switch (event.key) {
        case "/":
          event.preventDefault();
          caseFiltering.search.focus();
          break;
        case "j":
          if (event.shiftKey) return;
          event.preventDefault();
          jumpProblem("next");
          break;
        case "k":
          if (event.shiftKey) return;
          event.preventDefault();
          jumpProblem("previous");
          break;
      }
    });
    const initialCase = caseAtFragment(cases);
    caseFiltering?.restore(initialCase);
    if (initialCase) revealCase(initialCase.row);
    bindReportClipboard();
