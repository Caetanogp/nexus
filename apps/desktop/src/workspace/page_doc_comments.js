(function () {
  // A doc's comments (`page_comment_anchors.rs`), ported from the phone's `doc-comment-anchor.ts`, with Claude's
  // comment mode. It reports the selected passage with the text just before and after it, and draws the threads.
  // Only the top document of a doc: a design or a deck pins with its own canvas. On a design, comment mode picks the
  // canvas's Comment tool (`canvasTool`).
  //
  // Comment mode (`__nexusCommentMode`) is off by default: then the page works as a page, with no pins and no targets.
  // On, the page gets no clicks: the word under the pointer is boxed, a control is outlined, a container is outlined
  // and tinted; a click is a point comment (`pin` on board "page", named by the element's role and text), a drag over
  // text is a passage comment (`quote-pick`). Each thread shows a pin, an avatar stack, at the end of its passage or
  // at its point, in comment mode only: hovering it asks for its preview (`pin-hover`, `pin-leave`), a click opens it
  // (`pin-open`). Only the thread shown gets the yellow wash, in the mode or not.
  if (window.top !== window) return;
  var binding = "__nexusPageMessage";
  var BOARD = "page";
  function root() {
    var main = document.querySelector("main.page-doc");
    if (main) return main;
    if (!document.body || document.querySelector("[data-artboard],[data-slide]")) return null;
    return document.body;
  }
  function send(data) {
    data.nexusDesign = 1;
    var call = window[binding];
    if (typeof call === "function") {
      try { call(JSON.stringify(data)); } catch (error) {}
    }
  }
  function ours(node) {
    for (; node; node = node.parentNode) if (node.id === "nexus-comment-layer") return true;
    return false;
  }

  // The selection as a passage with its context, and the point under its end; null when there is none.
  function passage() {
    var doc = root();
    var selection = window.getSelection();
    if (!doc || !selection || !selection.rangeCount || selection.isCollapsed) return null;
    var range = selection.getRangeAt(0);
    var quote = range.toString();
    if (!doc.contains(range.commonAncestorContainer) || !quote.trim() || quote.length > 2000) return null;
    var before = document.createRange();
    before.selectNodeContents(doc);
    before.setEnd(range.startContainer, range.startOffset);
    var after = document.createRange();
    after.selectNodeContents(doc);
    after.setStart(range.endContainer, range.endOffset);
    var box = range.getBoundingClientRect();
    return {
      quote: quote, prefix: before.toString().slice(-200), suffix: after.toString().slice(0, 200),
      at: [Math.round(box.right), Math.round(box.bottom)]
    };
  }

  var previous = "", timer = 0;
  function report() {
    timer = 0;
    if (mode || !root()) return;
    var data = passage() || {};
    data.type = "quote";
    var text = JSON.stringify(data);
    if (text === previous) return;
    previous = text;
    send(data);
  }
  function later() {
    if (timer) clearTimeout(timer);
    timer = setTimeout(report, 150);
  }
  document.addEventListener("selectionchange", later);
  window.addEventListener("scroll", function () { later(); place(); }, true);
  window.addEventListener("resize", function () { later(); place(); });

  // The passage `anchor` names in `doc`: where its prefix and suffix match, else its first place; null when gone.
  function find(doc, anchor) {
    var walk = document.createTreeWalker(doc, NodeFilter.SHOW_TEXT);
    var nodes = [], text = "";
    while (walk.nextNode()) {
      var node = walk.currentNode, value = node.textContent || "";
      if (!value || ours(node)) continue;
      nodes.push({ node: node, index: text.length });
      text += value;
    }
    var first = -1, chosen = -1;
    for (var at = text.indexOf(anchor.quote); at !== -1; at = text.indexOf(anchor.quote, at + anchor.quote.length)) {
      if (first === -1) first = at;
      if ((!anchor.prefix || text.slice(0, at).endsWith(anchor.prefix)) &&
          (!anchor.suffix || text.startsWith(anchor.suffix, at + anchor.quote.length))) { chosen = at; break; }
    }
    var from = chosen === -1 ? first : chosen;
    if (from === -1) return null;
    var until = from + anchor.quote.length, start = null, end = null;
    for (var i = 0; i < nodes.length; i++) {
      if (nodes[i].index <= from) start = nodes[i];
      if (nodes[i].index < until) end = nodes[i];
    }
    if (!start || !end) return null;
    var range = document.createRange();
    range.setStart(start.node, from - start.index);
    range.setEnd(end.node, until - end.index);
    return range;
  }

  // The element at child path `path` ("2.0.5") under the doc, or null.
  function at(path) {
    var node = root();
    var steps = path ? path.split(".") : [];
    for (var i = 0; node && i < steps.length; i++) node = node.children[+steps[i]];
    return node || null;
  }
  // The child path of `element` under the doc.
  function pathOf(element) {
    var doc = root(), steps = [];
    for (var node = element; node && node !== doc; node = node.parentElement) {
      if (!node.parentElement) return null;
      steps.unshift(Array.prototype.indexOf.call(node.parentElement.children, node));
    }
    return node === doc ? steps.join(".") : null;
  }

  var CONTROL = "a,button,input,select,textarea,summary,label,[role=button],[role=link],[role=tab],[role=checkbox]," +
    "[role=menuitem],[contenteditable=true]";
  function control(element) { return element.closest ? element.closest(CONTROL) : null; }
  function words(text, most) {
    text = (text || "").replace(/\s+/g, " ").trim();
    return text.length > most ? text.slice(0, most - 1).trimEnd() + "…" : text;
  }
  // `button "Add one"`, `text "Sample counter Add one"`: what a point comment is on, as Claude names it.
  function label(element) {
    var hit = control(element);
    if (hit) {
      var role = hit.getAttribute("role") || ({ a: "link", summary: "button", label: "label" })[hit.localName] ||
        (/^(input|select|textarea)$/.test(hit.localName) ? "field" : hit.localName);
      var name = hit.getAttribute("aria-label") || hit.innerText || hit.value || hit.placeholder || "";
      return words(role + ' "' + words(name, 60) + '"', 200);
    }
    if (element.localName === "img") return words('image "' + words(element.alt, 60) + '"', 200);
    return words('text "' + words(element.innerText, 60) + '"', 200);
  }

  // The layer the targets and the pins draw in, over the page and under nothing it does.
  var layer = null, box = null;
  function ensure() {
    if (layer || !document.body) return layer;
    layer = document.createElement("div");
    layer.id = "nexus-comment-layer";
    layer.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483646";
    box = document.createElement("div");
    box.style.cssText = "position:fixed;display:none;pointer-events:none;border-radius:4px;box-sizing:border-box";
    layer.append(box);
    document.body.append(layer);
    return layer;
  }
  function target(x, y) {
    if (!ensure()) return;
    var element = document.elementFromPoint(x, y);
    if (!element || ours(element) || !root() || !root().contains(element)) return hide();
    var hit = control(element), rect, kind;
    if (!hit && document.caretRangeFromPoint) {
      var caret = document.caretRangeFromPoint(x, y);
      var node = caret && caret.startContainer;
      if (node && node.nodeType === 3) {
        var text = node.textContent, from = caret.startOffset, to = caret.startOffset;
        while (from > 0 && /\S/.test(text[from - 1])) from--;
        while (to < text.length && /\S/.test(text[to])) to++;
        if (to > from) {
          var word = document.createRange();
          word.setStart(node, from);
          word.setEnd(node, to);
          rect = word.getBoundingClientRect();
          if (x >= rect.left - 2 && x <= rect.right + 2 && y >= rect.top - 2 && y <= rect.bottom + 2) kind = "word";
        }
      }
    }
    if (!kind) {
      kind = hit ? "control" : "container";
      rect = (hit || element).getBoundingClientRect();
    }
    document.documentElement.style.cursor = kind === "word" ? "text" : "default";
    box.style.display = "block";
    box.style.left = rect.left - 2 + "px";
    box.style.top = rect.top - 1 + "px";
    box.style.width = rect.width + 4 + "px";
    box.style.height = rect.height + 2 + "px";
    box.style.border = kind === "word" ? "0" : "1.5px solid #2F6FEB";
    box.style.background = kind === "control" ? "transparent" : "rgba(47,111,235,.14)";
  }
  function hide() {
    if (box) box.style.display = "none";
    document.documentElement.style.cursor = "";
  }

  var mode = false, down = null;
  function swallow(event) {
    if (!mode || ours(event.target)) return;
    event.preventDefault();
    event.stopPropagation();
  }
  ["click", "dblclick", "auxclick", "submit", "contextmenu"].forEach(function (name) {
    document.addEventListener(name, swallow, true);
  });
  document.addEventListener("pointerdown", function (event) {
    if (!mode || ours(event.target)) return;
    // Keep the page's own handlers out; a press still starts a text selection.
    event.stopPropagation();
    down = { x: event.clientX, y: event.clientY };
    var hit = control(event.target);
    if (hit) event.preventDefault();
  }, true);
  document.addEventListener("pointermove", function (event) {
    if (mode && !event.buttons) target(event.clientX, event.clientY);
  }, true);
  document.addEventListener("pointerup", function (event) {
    if (!mode || ours(event.target) || !down) return;
    event.stopPropagation();
    var start = down;
    down = null;
    var picked = passage();
    if (picked && Math.abs(event.clientX - start.x) + Math.abs(event.clientY - start.y) > 3) {
      picked.type = "quote-pick";
      return send(picked);
    }
    var element = document.elementFromPoint(event.clientX, event.clientY);
    if (!element || ours(element) || !root() || !root().contains(element)) return;
    var hit = control(element) || element;
    var path = pathOf(hit);
    var rect = hit.getBoundingClientRect();
    var pin = {
      board: BOARD,
      x: Math.round(event.clientX + window.scrollX), y: Math.round(event.clientY + window.scrollY),
      tag: hit.localName.toLowerCase(), layer: label(element)
    };
    // Gateway takes a path of up to 64 steps; deeper, the pin keeps only its page point.
    if (path && path.split(".").length <= 64) pin.path = path;
    if (rect.width > 0 && rect.height > 0) {
      pin.px = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
      pin.py = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
    }
    send({ type: "pin", pin: pin, name: pin.layer, point: [Math.round(event.clientX), Math.round(event.clientY)] });
  }, true);
  document.addEventListener("keydown", function (event) {
    // Esc in comment mode is the app's: it closes a card before it leaves the mode.
    if (mode && event.key === "Escape") send({ type: "escape" });
  }, true);

  // The threads as the app sent them: marks (passages), pins (points), the one shown, and the pin being placed.
  var marks = [], points = [], active = null, styled = false;
  function paint() {
    if (!window.Highlight || !window.CSS || !CSS.highlights) return;
    if (!styled && document.head) {
      var css = document.createElement("style");
      css.textContent = "::highlight(nexus-comment-active){background-color:rgba(229,180,0,.24)}" +
        "#nexus-comment-layer .nexus-pin{position:fixed;display:flex;padding:2px;border-radius:13px 13px 13px 3px;" +
        "background:#fff;box-shadow:0 1px 4px rgba(0,0,0,.25);pointer-events:auto;cursor:pointer;" +
        "transform:translate(0,-100%)}" +
        "#nexus-comment-layer .nexus-pin.pending{box-shadow:0 0 0 2px #2F6FEB,0 1px 4px rgba(0,0,0,.25)}" +
        "#nexus-comment-layer .nexus-pin span{width:18px;height:18px;border-radius:9px;display:flex;" +
        "align-items:center;justify-content:center;font:600 9px system-ui,sans-serif;color:#1f1f1f;" +
        "background:#e7e5e0;border:1.5px solid #fff;margin-left:-4px}" +
        "#nexus-comment-layer .nexus-pin span:first-child{margin-left:0}" +
        "#nexus-comment-layer .nexus-pin span.nx{background:#1f1f1f;color:#fff}";
      document.head.append(css);
      styled = true;
    }
    var shown = new Highlight();
    marks.forEach(function (mark) { if (mark.id === active) shown.add(mark.range); });
    CSS.highlights.set("nexus-comment-active", shown);
    place();
  }
  // The pins, where their passages end and their points are now: only in comment mode. Out of it the thread shown
  // keeps only its yellow wash.
  function place() {
    if (!ensure()) return;
    Array.prototype.slice.call(layer.querySelectorAll(".nexus-pin")).forEach(function (pin) { pin.remove(); });
    if (!mode) return;
    var all = [];
    marks.forEach(function (mark) {
      var rects = mark.range.getClientRects();
      var last = rects[rects.length - 1];
      if (last) all.push({ id: mark.id, x: last.right, y: last.top, avatars: mark.avatars });
    });
    points.forEach(function (point) {
      var element = point.path !== undefined ? at(point.path) : null, x, y;
      if (element && point.px !== undefined) {
        var rect = element.getBoundingClientRect();
        x = rect.left + point.px * rect.width;
        y = rect.top + point.py * rect.height;
      } else {
        x = point.x - window.scrollX;
        y = point.y - window.scrollY;
      }
      all.push({ id: point.id, x: x, y: y, avatars: point.avatars, pending: point.id === "new" });
    });
    all.forEach(function (spot) {
      var pin = document.createElement("div");
      pin.className = "nexus-pin" + (spot.pending ? " pending" : "");
      pin.style.left = Math.round(spot.x) + "px";
      pin.style.top = Math.round(spot.y) + "px";
      (spot.avatars && spot.avatars.length ? spot.avatars : ["+"]).slice(0, 3).forEach(function (initials) {
        var face = document.createElement("span");
        if (initials === "N*") { face.className = "nx"; initials = "N"; }
        face.textContent = initials;
        pin.append(face);
      });
      if (!spot.pending) {
        pin.addEventListener("pointerenter", function () {
          var rect = pin.getBoundingClientRect();
          send({ type: "pin-hover", id: spot.id, point: [Math.round(rect.right), Math.round(rect.top)] });
        });
        pin.addEventListener("pointerleave", function () { send({ type: "pin-leave", id: spot.id }); });
        pin.addEventListener("click", function (event) {
          event.stopPropagation();
          var rect = pin.getBoundingClientRect();
          send({ type: "pin-open", id: spot.id, point: [Math.round(rect.right), Math.round(rect.bottom)] });
        });
      }
      layer.append(pin);
    });
  }

  // A design has its own Comment tool. The canvas names its tool on the root (`data-nx-tool`) and picks Comment with C
  // and Select with V, so the mode presses those keys: turning it on picks Comment, turning it off puts Select back
  // while Comment is still the tool. Only on a change, so a tool the person picked in between stays. Before the
  // canvas has started there is no tool yet; the app sends the mode again when the canvas says it is ready.
  var canvasMode = false;
  function canvasTool(on) {
    var tool = document.documentElement.getAttribute("data-nx-tool");
    if (!tool || on === canvasMode) return;
    canvasMode = on;
    if ((tool === "comment") === on) return;
    var key = on ? "c" : "v";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: key, code: on ? "KeyC" : "KeyV", bubbles: true }));
  }

  // The app turns comment mode on or off.
  window.__nexusCommentMode = function (on) {
    on = on === true || on === "true";
    canvasTool(on);
    // A deck has its own Comment tool too; the rest of the mode is a doc's.
    mode = on && !!root();
    down = null;
    if (!mode) hide();
    if (mode) { previous = ""; send({ type: "quote" }); }
    paint();
    return mode;
  };
  // The app sends the open threads' passages (JSON text), with their avatars: marks for those found, and the ids it
  // could not find.
  window.__nexusMarkQuotes = function (text) {
    var doc = root();
    if (!doc) return [];
    var missing = [];
    marks = [];
    JSON.parse(text).forEach(function (anchor) {
      var range = find(doc, anchor);
      if (range) marks.push({ id: anchor.id, range: range, avatars: anchor.avatars });
      else missing.push(anchor.id);
    });
    paint();
    return missing;
  };
  // The app's `pins` (as a canvas hears them): a doc keeps the ones on its board, "page".
  window.addEventListener("message", function (event) {
    var data = event.data;
    if (!data || data.nexusDesign !== 1 || !root()) return;
    if (data.type === "pins") {
      points = (data.pins || []).filter(function (pin) { return pin.board === BOARD; });
      active = data.active || null;
      paint();
    }
  });
  // The app shows thread `id`: bring its passage or point into view and mark it.
  window.__nexusFocusQuote = function (id) {
    active = id;
    paint();
    for (var i = 0; i < marks.length; i++) {
      if (marks[i].id !== id) continue;
      var top = marks[i].range.getBoundingClientRect().top;
      window.scrollBy({ top: top - window.innerHeight / 3, behavior: "instant" });
      place();
      return true;
    }
    return false;
  };
})();
