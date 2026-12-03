/* Pikna 文档网站的脚本：明暗主题、窄屏目录、搜索、本页目录高亮、代码复制。
   没有它页面照样能读；搜索的索引按需才加载（用脚本标签加载，所以直接双击打开 html 也能搜）。 */
(function () {
  "use strict";
  var doc = document;
  var root = doc.documentElement;
  var lang = root.lang === "en" ? "en" : "zh";
  var assets = (doc.querySelector('link[rel="stylesheet"]').getAttribute("href") || "").replace(/site\.css.*$/, "");
  var L = lang === "en"
    ? { copy: "Copy", copied: "Copied", none: "Nothing found. Try other words." }
    : { copy: "复制", copied: "已复制", none: "没有找到相关内容，换个说法试试。" };

  /* 主题：auto（跟随系统）→ light → dark → auto */
  var themeBtn = doc.getElementById("theme");
  function themeNow() { return root.dataset.theme || "auto"; }
  function themeLabel() {
    var t = themeNow();
    var names = lang === "en" ? { auto: "Auto", light: "Light", dark: "Dark" } : { auto: "自动", light: "浅色", dark: "深色" };
    if (themeBtn) themeBtn.textContent = names[t];
  }
  if (themeBtn) {
    themeLabel();
    themeBtn.addEventListener("click", function () {
      var next = { auto: "light", light: "dark", dark: "auto" }[themeNow()];
      root.dataset.theme = next;
      try { localStorage.setItem("pikna-theme", next); } catch (e) { /* 隐私模式里存不了，不碍事 */ }
      themeLabel();
    });
  }

  /* 窄屏：打开、关闭左边的目录 */
  var side = doc.getElementById("side");
  var menuBtn = doc.getElementById("menu");
  if (side && menuBtn) {
    menuBtn.addEventListener("click", function () {
      var open = side.classList.toggle("open");
      menuBtn.setAttribute("aria-expanded", open ? "true" : "false");
    });
    side.addEventListener("click", function (e) {
      if (e.target.tagName === "A") side.classList.remove("open");
    });
  }

  /* 记住读者选的语言：根目录的入口页按它跳转 */
  Array.prototype.forEach.call(doc.querySelectorAll("a[data-lang]"), function (a) {
    a.addEventListener("click", function () {
      try { localStorage.setItem("pikna-lang", a.getAttribute("data-lang")); } catch (e) { /* 同上 */ }
    });
  });

  /* 代码块的“复制”按钮 */
  Array.prototype.forEach.call(doc.querySelectorAll(".doc pre"), function (pre) {
    if (!navigator.clipboard) return;
    var b = doc.createElement("button");
    b.type = "button";
    b.className = "copy";
    b.textContent = L.copy;
    b.addEventListener("click", function () {
      var code = pre.querySelector("code");
      navigator.clipboard.writeText(code ? code.innerText : pre.innerText).then(function () {
        b.textContent = L.copied;
        setTimeout(function () { b.textContent = L.copy; }, 1400);
      });
    });
    pre.appendChild(b);
  });

  /* 本页目录：跟着滚动高亮当前这一节 */
  var tocLinks = Array.prototype.slice.call(doc.querySelectorAll(".toc a"));
  if (tocLinks.length && "IntersectionObserver" in window) {
    var byId = {};
    tocLinks.forEach(function (a) { byId[decodeURIComponent(a.getAttribute("href").slice(1))] = a; });
    var heads = Object.keys(byId).map(function (id) { return doc.getElementById(id); }).filter(Boolean);
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (en) {
        if (en.isIntersecting) {
          tocLinks.forEach(function (a) { a.classList.remove("on"); });
          var a = byId[en.target.id];
          if (a) a.classList.add("on");
        }
      });
    }, { rootMargin: "-70px 0px -70% 0px" });
    heads.forEach(function (h) { io.observe(h); });
  }

  /* 搜索 */
  var input = doc.getElementById("q");
  var box = doc.getElementById("results");
  if (!input || !box) return;
  var index = null;
  var loading = false;
  var cur = -1;

  function load(then) {
    if (index) return then();
    if (loading) return;
    loading = true;
    var s = doc.createElement("script");
    s.src = assets + "search-" + lang + ".js";
    s.onload = function () { index = window.PIKNA_SEARCH || []; then(); };
    s.onerror = function () { loading = false; };
    doc.head.appendChild(s);
  }
  function esc(t) { return t.replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
  function mark(text, words) {
    var out = esc(text);
    words.forEach(function (w) {
      if (!w) return;
      var re = new RegExp(esc(w).replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi");
      out = out.replace(re, function (m) { return "<mark>" + m + "</mark>"; });
    });
    return out;
  }
  function snippet(text, words) {
    var low = text.toLowerCase();
    var at = -1;
    for (var i = 0; i < words.length; i++) {
      var p = low.indexOf(words[i]);
      if (p >= 0 && (at < 0 || p < at)) at = p;
    }
    var start = Math.max(0, (at < 0 ? 0 : at) - 24);
    var piece = text.slice(start, start + 96);
    return (start > 0 ? "…" : "") + piece + (start + 96 < text.length ? "…" : "");
  }
  function run() {
    var q = input.value.trim().toLowerCase();
    if (!q) { box.classList.remove("open"); box.innerHTML = ""; return; }
    var words = q.split(/\s+/);
    var hits = [];
    index.forEach(function (e) {
      var title = e[0].toLowerCase();
      var text = e[2].toLowerCase();
      var score = 0;
      for (var i = 0; i < words.length; i++) {
        var inTitle = title.indexOf(words[i]) >= 0;
        var inText = text.indexOf(words[i]) >= 0;
        if (!inTitle && !inText) return;
        score += (inTitle ? 6 : 0) + (inText ? 1 : 0);
      }
      hits.push([score, e]);
    });
    hits.sort(function (a, b) { return b[0] - a[0]; });
    hits = hits.slice(0, 9);
    cur = -1;
    box.innerHTML = hits.length
      ? hits.map(function (h) {
          return '<a href="' + esc(h[1][1]) + '"><b>' + mark(h[1][0], words) + "</b><small>" + mark(snippet(h[1][2], words), words) + "</small></a>";
        }).join("")
      : '<div class="none">' + L.none + "</div>";
    box.classList.add("open");
  }
  input.addEventListener("focus", function () { load(function () { if (input.value) run(); }); });
  input.addEventListener("input", function () { load(run); });
  input.addEventListener("keydown", function (e) {
    var items = box.querySelectorAll("a");
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!items.length) return;
      e.preventDefault();
      cur = (cur + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
      Array.prototype.forEach.call(items, function (a, i) { a.classList.toggle("cur", i === cur); });
    } else if (e.key === "Enter" && items.length) {
      items[cur < 0 ? 0 : cur].click();
    } else if (e.key === "Escape") {
      box.classList.remove("open");
      input.blur();
    }
  });
  doc.addEventListener("click", function (e) {
    if (!e.target.closest || !e.target.closest(".search")) box.classList.remove("open");
  });
  doc.addEventListener("keydown", function (e) {
    var t = e.target && e.target.tagName;
    if (e.key === "/" && t !== "INPUT" && t !== "TEXTAREA" && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      input.focus();
    }
  });
})();
