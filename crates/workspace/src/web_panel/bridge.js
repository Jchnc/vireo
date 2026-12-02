(() => {
  // Runs in every document of a panel, before its own scripts: the theme as CSS variables,
  // and the two ends of the messages between the page and its extension.
  const style = document.createElement("style");
  style.id = "vireo-theme";
  const attach = () => {
    const root = document.head || document.documentElement;
    if (root && !style.isConnected) root.appendChild(style);
  };
  const theme = (css) => {
    style.textContent = css;
    attach();
  };
  theme(__VIREO_THEME__);
  if (!document.documentElement) {
    new MutationObserver((_, observer) => {
      if (document.documentElement) {
        attach();
        observer.disconnect();
      }
    }).observe(document, { childList: true });
  }
  document.addEventListener("DOMContentLoaded", attach);

  // The two ends of the channel are the web view's own: WebView2 has one that takes and gives
  // values, WKWebView and WebKitGTK take a string from the page and run a script to give one.
  const native = window.chrome && window.chrome.webview;
  const send = native
    ? (message) => native.postMessage(message)
    : (message) => window.webkit.messageHandlers.vireo.postMessage(JSON.stringify(message));
  const receive = (listener) => {
    if (native) native.addEventListener("message", (event) => listener(event.data));
    else Object.defineProperty(window, "__vireoDeliver", { value: listener });
  };

  // What the extension posted before the page set `onmessage` waits until it does.
  const backlog = [];
  let handler = null;
  receive((data) => {
    if (handler) handler(data);
    else backlog.push(data);
  });
  const vireo = {
    postMessage(message) {
      send(message === undefined ? null : message);
    },
    get onmessage() {
      return handler;
    },
    set onmessage(next) {
      handler = typeof next === "function" ? next : null;
      while (handler && backlog.length) handler(backlog.shift());
    },
    __theme(css) {
      theme(css);
      window.dispatchEvent(new Event("vireotheme"));
    },
  };
  Object.defineProperty(window, "vireo", { value: Object.freeze(vireo) });
})();
