// Runs in every page, to tell the interface what only the page knows: how the pointer should look
// where it is, and what is selected when the user copies. The interface draws the page, so it has
// no window of the page to ask.
(() => {
  if (window.__vireoHelper) return;
  window.__vireoHelper = true;
  const post = (kind, value) => {
    try {
      window.webkit.messageHandlers.vireoview.postMessage(JSON.stringify({ kind, value }));
    } catch (_) {}
  };

  // Whether the pointer is over text that can be selected, which the default cursor of a page says
  // by being "auto" without telling what it picks.
  const overText = (x, y) => {
    const caret = document.caretRangeFromPoint && document.caretRangeFromPoint(x, y);
    const node = caret && caret.startContainer;
    if (!node || node.nodeType !== Node.TEXT_NODE) return false;
    const range = document.createRange();
    const length = node.textContent.length;
    range.setStart(node, Math.min(caret.startOffset, Math.max(length - 1, 0)));
    range.setEnd(node, Math.min(caret.startOffset + 1, length));
    for (const box of range.getClientRects()) {
      if (x >= box.left - 1 && x <= box.right + 1 && y >= box.top - 1 && y <= box.bottom + 1) {
        return true;
      }
    }
    return false;
  };

  const cursorAt = (target, x, y) => {
    if (!target || target.nodeType !== Node.ELEMENT_NODE) return "default";
    const style = getComputedStyle(target).cursor;
    if (style !== "auto") return style;
    if (target.closest("a[href], area[href]")) return "pointer";
    if (target.closest("input:not([type=button]):not([type=submit]):not([type=reset]):not([type=checkbox]):not([type=radio]):not([type=range]):not([type=color]):not([type=file]), textarea, [contenteditable=''], [contenteditable='true']")) {
      return "text";
    }
    if (getComputedStyle(target).userSelect === "none") return "default";
    return overText(x, y) ? "text" : "default";
  };

  let last = "";
  let pending = null;
  const report = () => {
    const event = pending;
    pending = null;
    if (!event) return;
    const cursor = cursorAt(event.target, event.clientX, event.clientY);
    if (cursor !== last) {
      last = cursor;
      post("cursor", cursor);
    }
  };
  // One report for the frame, however many times the pointer moved.
  addEventListener(
    "mousemove",
    (event) => {
      if (!pending) requestAnimationFrame(report);
      pending = event;
    },
    { capture: true, passive: true },
  );
  document.addEventListener("mouseleave", () => {
    last = "";
  });

  // The text that is selected, in a field or in the document.
  const selected = () => {
    const field = document.activeElement;
    if (field && typeof field.selectionStart === "number" && field.selectionStart !== field.selectionEnd) {
      return field.value.substring(field.selectionStart, field.selectionEnd);
    }
    return String(getSelection());
  };
  window.__vireoCopy = (cut) => {
    const text = selected();
    if (!text) return;
    post("copied", text);
    if (cut) document.execCommand("delete");
  };
  window.__vireoPaste = (text) => {
    document.execCommand("insertText", false, text);
  };
})();
