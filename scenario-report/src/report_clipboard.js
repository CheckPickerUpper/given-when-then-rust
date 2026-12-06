function bindReportClipboard() {
  const copyFeedback = document.querySelector(".copy-feedback");
  let copyState = { kind: "idle" };
  const restoreCopyButton = control => {
    control.button.textContent = control.text;
    control.button.setAttribute("aria-label", control.label);
  };
  const resetCopy = () => {
    switch (copyState.kind) {
      case "copied":
        clearTimeout(copyState.timer);
        restoreCopyButton(copyState.attempt.control);
        break;
      case "pending":
        restoreCopyButton(copyState.attempt.control);
        break;
      case "manual":
        copyState.attempt.control.valueBlock.hidden = copyState.attempt.control.initiallyHidden;
        copyState.guide?.remove();
        restoreCopyButton(copyState.attempt.control);
        break;
      case "idle":
        break;
    }
    copyState = { kind: "idle" };
    copyFeedback.textContent = "";
  };
  const finishCopy = (attempt, result) => {
    if (copyState.kind !== "pending" || copyState.attempt !== attempt) return;
    const { button, valueBlock, name } = attempt.control;
    switch (result.kind) {
      case "copied": {
        button.textContent = "Copied";
        button.setAttribute("aria-label", "Copied");
        copyFeedback.textContent = `Copied ${name}.`;
        const timer = setTimeout(resetCopy, 2000);
        copyState = { kind: "copied", attempt, timer };
        break;
      }
      case "manual": {
        const touch = matchMedia("(pointer: coarse)").matches;
        const instruction = touch ? "Touch and hold to copy" : "Press Ctrl+C to copy";
        valueBlock.hidden = false;
        let guide;
        if (touch) {
          guide = document.createElement("p");
          guide.className = "reason";
          guide.textContent = instruction;
          valueBlock.before(guide);
          restoreCopyButton(attempt.control);
        } else {
          button.textContent = instruction;
          button.setAttribute("aria-label", instruction);
        }
        (guide ?? valueBlock).scrollIntoView({ block: "nearest" });
        const range = document.createRange();
        range.selectNodeContents(valueBlock);
        const selection = document.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        copyFeedback.textContent = `${instruction} the ${name}.`;
        copyState = { kind: "manual", attempt, cause: result.cause, guide };
        break;
      }
    }
  };
  document.addEventListener("click", async event => {
    const button = event.target.closest("button.copy-command, button.copy-case-link");
    if (!button) return;
    resetCopy();

    const sharingCase = button.matches(".copy-case-link");
    const name = sharingCase ? "case link" : "rerun command";
    const valueBlock = sharingCase
      ? button.closest(".case-share").querySelector(".case-link-text")
      : button.closest(".rerun").querySelector(".rerun-text");
    const value = sharingCase ? caseLink(button.dataset.caseLink) : button.dataset.command;
    if (sharingCase) valueBlock.textContent = value;

    const attempt = {
      control: {
        button,
        name,
        text: button.textContent,
        label: button.getAttribute("aria-label"),
        valueBlock,
        initiallyHidden: valueBlock.hidden,
      },
    };
    copyState = { kind: "pending", attempt };
    button.textContent = "Copying…";
    button.setAttribute("aria-label", `Copying ${name}`);
    copyFeedback.textContent = `Copying ${name}…`;
    try {
      await navigator.clipboard.writeText(value);
    } catch (cause) {
      finishCopy(attempt, { kind: "manual", cause });
      return;
    }
    finishCopy(attempt, { kind: "copied" });
  });
}
