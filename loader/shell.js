// 55GMS shell UI around the Flint canvas: loading screen, focus/key guard,
// audio gesture pill, right-click context menu, error screen and About modal.

const ERROR_TEXT = {
  webgl2: "Your browser can't run Flint: WebGL2 is off or unsupported.",
  network: "Couldn't load this game. Check your connection and try again.",
  "unsupported-swf": "This Flash file couldn't be loaded.",
  "script-timeout": "This game's script stopped responding.",
};

// The errors that leave nothing to play. A script error the game did not
// catch (`as3`, `script-recursion`) is only logged: Flash Player plays on.
const SCREEN_KINDS = new Set(["webgl2", "network", "unsupported-swf", "script-timeout", "error"]);

const SWALLOW_KEYS = new Set([
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Space",
  " ",
  "Tab",
  "PageUp",
  "PageDown",
  "Home",
  "End",
]);

// The Flint mark (a flint shard striking a spark), traced from media/logo-mark.png.
const MARK_SVG =
  '<svg class="flint-splash-mark" viewBox="30 10 990 1000" aria-hidden="true">' +
  '<path fill="#8a8894" d="M113 752 235 620 300 527 530 372 630 350 570 415 355 640Z"/>' +
  '<path fill="#433f4d" d="M570 415 690 350 648 485 596 588 634 655 618 690 355 640Z"/>' +
  '<path fill="#2e2933" d="M45 910 113 800 113 752 355 640 255 945 135 955Z"/>' +
  '<path fill="#625d70" d="M355 640 618 690 605 728 505 830 445 905 325 1000 255 945Z"/>' +
  '<path fill="#ff6a00" d="M565 420 735 268 765 300Z"/>' +
  '<g class="flint-splash-spark">' +
  '<path fill="#ff6a00" d="M826 20Q840 195 1005 212Q840 235 818 432Q795 235 593 215Q795 195 826 20Z"/>' +
  '<path fill="#ffc400" d="M825 90Q836 202 935 212Q836 224 820 350Q805 224 680 215Q805 202 825 90Z"/>' +
  '<path fill="#ffe08a" d="M824 160Q830 208 870 213Q830 218 821 270Q813 218 760 214Q813 208 824 160Z"/>' +
  "</g></svg>";

const MB = 1024 * 1024;

function fmtMB(bytes) {
  const mb = bytes / MB;
  return `${mb < 100 ? mb.toFixed(1) : Math.round(mb)} MB`;
}

function fmtRate(bytesPerSec) {
  return bytesPerSec < MB ? `${Math.round(bytesPerSec / 1024)} KB/s` : `${fmtMB(bytesPerSec)}/s`;
}

function el(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function injectStyles(cssText, cssUrl) {
  if (document.querySelector("style[data-flint-shell],link[data-flint-shell]")) return;
  if (cssText) {
    const s = document.createElement("style");
    s.setAttribute("data-flint-shell", "");
    s.textContent = cssText;
    document.head.appendChild(s);
  } else if (cssUrl) {
    const l = document.createElement("link");
    l.rel = "stylesheet";
    l.href = cssUrl;
    l.setAttribute("data-flint-shell", "");
    document.head.appendChild(l);
  }
}

export function createShell(container, opts) {
  const { gameId = "", version = "1.0.0", bench = false, onQuality, onMute, onRetry, onResumeAudio } = opts;

  const root = el("div", "flint-root");
  const canvas = el("canvas", "flint-canvas");
  if (!document.getElementById("canvas")) canvas.id = "canvas";
  canvas.tabIndex = 0;
  root.appendChild(canvas);

  // Loading screen: the mark, a progress bar and how much has come down.
  const splash = el("div", "flint-splash");
  splash.setAttribute("role", "progressbar");
  splash.setAttribute("aria-label", "Loading game");
  splash.setAttribute("aria-valuemin", "0");
  splash.setAttribute("aria-valuemax", "100");
  const splashInner = el("div", "flint-splash-inner");
  const brand = el("div", "flint-splash-brand");
  brand.innerHTML = MARK_SVG;
  brand.appendChild(el("span", "flint-splash-word", "flint"));
  const track = el("div", "flint-splash-track");
  const progressFill = el("div", "flint-splash-fill");
  track.appendChild(progressFill);
  const stats = el("div", "flint-splash-stats");
  const sizeText = el("span", "flint-splash-size", "Connecting");
  const pctText = el("span", "flint-splash-pct");
  stats.append(sizeText, pctText);
  const statusText = el("div", "flint-splash-status", "Downloading game");
  splashInner.append(brand, track, stats, statusText);
  splash.appendChild(splashInner);
  splash.dataset.state = "indeterminate";
  if (bench) splash.hidden = true;
  root.appendChild(splash);

  // Audio gesture overlay (shown only when AudioContext is suspended and game started sound)
  const audioBtn = el("button", "flint-audio-gate", "Click to play");
  audioBtn.type = "button";
  audioBtn.hidden = true;
  root.appendChild(audioBtn);

  // Context menu
  const menu = el("div", "flint-menu");
  menu.setAttribute("role", "menu");
  menu.hidden = true;

  let quality = 2;
  let muted = false;

  const qLabel = el("div", "flint-menu-label", "Quality");
  menu.appendChild(qLabel);
  const qBtns = [
    ["Low", 0],
    ["Medium", 1],
    ["High", 2],
  ].map(([label, q]) => {
    const b = el("button", "flint-menu-item", label);
    b.type = "button";
    b.setAttribute("role", "menuitemradio");
    b.setAttribute("aria-checked", String(q === quality));
    b.addEventListener("click", () => {
      setQualityState(q);
      onQuality?.(q);
      closeMenu();
    });
    menu.appendChild(b);
    return b;
  });

  menu.appendChild(el("div", "flint-menu-sep"));

  const muteBtn = el("button", "flint-menu-item", "Mute");
  muteBtn.type = "button";
  muteBtn.setAttribute("role", "menuitemcheckbox");
  muteBtn.setAttribute("aria-checked", "false");
  muteBtn.addEventListener("click", () => {
    setMutedState(!muted);
    onMute?.(muted);
    closeMenu();
  });
  menu.appendChild(muteBtn);

  // Fullscreen item only shown when document.fullscreenEnabled (Review Focus 4)
  let fsBtn = null;
  if (document.fullscreenEnabled) {
    fsBtn = el("button", "flint-menu-item", "Fullscreen");
    fsBtn.type = "button";
    fsBtn.setAttribute("role", "menuitem");
    fsBtn.addEventListener("click", () => {
      toggleFullscreen();
      closeMenu();
    });
    menu.appendChild(fsBtn);
  }

  menu.appendChild(el("div", "flint-menu-sep"));

  const aboutBtn = el("button", "flint-menu-item", "About Flint");
  aboutBtn.type = "button";
  aboutBtn.setAttribute("role", "menuitem");
  aboutBtn.addEventListener("click", () => {
    closeMenu();
    aboutOverlay.hidden = false;
  });
  menu.appendChild(aboutBtn);
  root.appendChild(menu);

  // About Flint modal (credits Ruffle as reference per NOTICE; zero third-party branding)
  const aboutOverlay = el("div", "flint-overlay");
  aboutOverlay.hidden = true;
  const aboutCard = el("div", "flint-card");
  aboutCard.appendChild(el("h2", null, `Flint ${version}`));
  aboutCard.appendChild(
    el("p", null, "Flint is a WebAssembly Flash player built in Rust for 55GMS.")
  );
  aboutCard.appendChild(
    el(
      "p",
      "flint-card-meta",
      "References Ruffle (MIT / Apache-2.0) and the SWF 19 / AVM2 specifications. Device fonts use Noto Sans, Noto Serif and Noto Sans Mono (SIL OFL 1.1). Licensed under AGPL-3.0."
    )
  );
  const aboutActions = el("div", "flint-actions");
  const aboutClose = el("button", "flint-btn flint-btn-primary", "Close");
  aboutClose.type = "button";
  aboutClose.addEventListener("click", () => {
    aboutOverlay.hidden = true;
    canvas.focus();
  });
  aboutActions.appendChild(aboutClose);
  aboutCard.appendChild(aboutActions);
  aboutOverlay.appendChild(aboutCard);
  aboutOverlay.addEventListener("click", (e) => {
    if (e.target === aboutOverlay) {
      aboutOverlay.hidden = true;
      canvas.focus();
    }
  });
  root.appendChild(aboutOverlay);

  // Error screen overlay
  const errOverlay = el("div", "flint-overlay");
  errOverlay.hidden = true;
  const errCard = el("div", "flint-card");
  const errTitle = el("h2", null, "Unable to play");
  const errMsg = el("p");
  const errMeta = el("p", "flint-card-meta");
  const errActions = el("div", "flint-actions");
  const retryBtn = el("button", "flint-btn flint-btn-primary", "Try again");
  retryBtn.type = "button";
  retryBtn.hidden = true;
  retryBtn.addEventListener("click", () => {
    errOverlay.hidden = true;
    onRetry?.();
  });
  const reportLink = el("a", "flint-btn", "Report");
  reportLink.href = `/?report=flint&game=${encodeURIComponent(gameId)}`;
  reportLink.target = "_top";
  errActions.appendChild(retryBtn);
  errActions.appendChild(reportLink);
  errCard.append(errTitle, errMsg, errMeta, errActions);
  errOverlay.appendChild(errCard);
  root.appendChild(errOverlay);

  container.textContent = "";
  container.appendChild(root);

  function setQualityState(q) {
    quality = Math.max(0, Math.min(2, q | 0));
    qBtns.forEach((b, i) => b.setAttribute("aria-checked", String(i === quality)));
  }

  function setMutedState(m) {
    muted = Boolean(m);
    muteBtn.setAttribute("aria-checked", String(muted));
  }

  function closeMenu() {
    menu.hidden = true;
  }

  function toggleFullscreen() {
    if (!document.fullscreenEnabled) return Promise.resolve();
    if (document.fullscreenElement === root) {
      return document.exitFullscreen().catch(() => {});
    }
    return root.requestFullscreen().catch(() => {});
  }

  // Event listeners
  const cleanups = [];
  const on = (target, name, fn, opts) => {
    target.addEventListener(name, fn, opts);
    cleanups.push(() => target.removeEventListener(name, fn, opts));
  };

  on(audioBtn, "click", () => {
    audioBtn.hidden = true;
    onResumeAudio?.();
    canvas.focus();
  });

  on(root, "pointerdown", (e) => {
    if (!menu.hidden && !menu.contains(e.target)) closeMenu();
    if (e.target === canvas) canvas.focus();
  });

  // Focus & page scroll guard while canvas has focus
  on(canvas, "keydown", (e) => {
    if (SWALLOW_KEYS.has(e.code) || SWALLOW_KEYS.has(e.key)) {
      e.preventDefault();
    }
  });

  // Context menu: Shift+right-click keeps browser menu; game-handled right-click
  // (defaultPrevented) is respected; disabled in bench mode.
  on(canvas, "contextmenu", (e) => {
    if (bench || e.shiftKey || e.defaultPrevented) return;
    e.preventDefault();
    if (fsBtn) {
      fsBtn.textContent = document.fullscreenElement === root ? "Exit fullscreen" : "Fullscreen";
    }
    menu.hidden = false;
    const rect = root.getBoundingClientRect();
    const mw = menu.offsetWidth || 180;
    const mh = menu.offsetHeight || 200;
    const x = Math.max(4, Math.min(e.clientX - rect.left, rect.width - mw - 4));
    const y = Math.max(4, Math.min(e.clientY - rect.top, rect.height - mh - 4));
    menu.style.left = `${x}px`;
    menu.style.top = `${y}px`;
  });

  on(window, "keydown", (e) => {
    if (e.key === "Escape") {
      if (!menu.hidden) closeMenu();
      if (!aboutOverlay.hidden) {
        aboutOverlay.hidden = true;
        canvas.focus();
      }
    }
  });

  on(window, "blur", closeMenu);

  let started = false;
  on(root, "flint:firstframe", () => {
    started = true;
    if (splash.hidden) return;
    splash.dataset.state = "done";
    progressFill.style.width = "100%";
    splash.classList.add("flint-splash-out");
    setTimeout(() => {
      if (started) splash.hidden = true;
    }, 400);
  });

  on(root, "flint:audioblocked", () => {
    if (!bench) audioBtn.hidden = false;
  });

  on(root, "flint:audioresumed", () => {
    audioBtn.hidden = true;
  });

  on(root, "flint:error", (e) => {
    const d = e.detail || {};
    const kind = d.kind || "error";
    if (SCREEN_KINDS.has(kind)) showError(kind, d.message || "");
    else console.warn(`flint: ${kind}: ${d.message || ""}`);
  });

  function showError(kind, detailMessage) {
    if (bench) return;
    errMsg.textContent = ERROR_TEXT[kind] || detailMessage || "An error occurred.";
    errMeta.textContent = gameId ? `Game: ${gameId}` : "";
    errMeta.hidden = !gameId;
    retryBtn.hidden = kind !== "network" || !onRetry;
    errOverlay.hidden = false;
    splash.hidden = true;
  }

  // Download speed, smoothed so the number does not jitter between chunks.
  let speedAt = 0;
  let speedBytes = 0;
  let speed = 0;

  // `estimated`: the total is a guess (the SWF header's uncompressed length),
  // so the bar uses it but the text does not promise it.
  function setProgress(loaded, total, estimated = false) {
    if (bench || splash.hidden) return;
    const now = performance.now();
    if (!speedAt) {
      speedAt = now;
      speedBytes = loaded;
    } else if (now - speedAt >= 250) {
      const inst = ((loaded - speedBytes) * 1000) / (now - speedAt);
      speed = speed ? speed * 0.6 + inst * 0.4 : inst;
      speedAt = now;
      speedBytes = loaded;
    }

    // Without a total (or past a wrong one) the bar sweeps and only the count moves.
    const known = total > 0 && loaded <= total;
    const pct = known ? Math.max(0, Math.min(100, (loaded / total) * 100)) : 0;
    progressFill.style.width = `${pct.toFixed(1)}%`;
    if (known) splash.setAttribute("aria-valuenow", String(Math.round(pct)));
    else splash.removeAttribute("aria-valuenow");
    if (splash.dataset.state !== "starting") {
      splash.dataset.state = known ? "loading" : "indeterminate";
    }
    pctText.textContent = known && !estimated ? `${Math.floor(pct)}%` : "";
    sizeText.textContent =
      known && !estimated ? `${fmtMB(loaded)} of ${fmtMB(total)}` : fmtMB(loaded);
    if (splash.dataset.state !== "starting") {
      statusText.textContent =
        speed > 1024 ? `Downloading game · ${fmtRate(speed)}` : "Downloading game";
    }
  }

  // The file is all here; the engine is compiling or the movie is starting.
  function setStarting() {
    if (bench || started) return;
    splash.dataset.state = "starting";
    progressFill.style.width = "100%";
    pctText.textContent = "100%";
    statusText.textContent = "Starting game";
  }

  function hideError() {
    errOverlay.hidden = true;
    // Try again: the download goes on, so show its progress again.
    if (!bench && !started) splash.hidden = false;
  }

  function destroy() {
    for (const fn of cleanups) fn();
    root.remove();
  }

  return {
    root,
    canvas,
    setProgress,
    setStarting,
    setQualityState,
    setMutedState,
    showError,
    hideError,
    toggleFullscreen,
    destroy,
  };
}
