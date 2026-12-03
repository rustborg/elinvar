// Rewrite relative links to repository files outside docs/ so links work
// both locally and when hosted under a subpath such as GitHub Pages.
(function () {
  var root = typeof path_to_root === "string" ? path_to_root : "";
  var gh = "https://github.com/rustborg/elinvar/blob/main/";
  var redirectRe = /^(?:\.\.\/)+((?:AGENTS|REQUIREMENTS|README|NOTICES|FOCUS)\.html(?:#.*)?|skills\/elinvar\/SKILL\.html(?:#.*)?)$/;
  var repoFileRe = /^(?:\.\.\/)+((?:corpus|crates|skills)\/.+)$/;
  document.querySelectorAll("a[href]").forEach(function (a) {
    var href = a.getAttribute("href");
    if (!href) return;
    var m = href.match(redirectRe);
    if (m) {
      a.setAttribute("href", root + m[1]);
      return;
    }
    var r = href.match(repoFileRe);
    if (r) {
      a.setAttribute("href", gh + r[1]);
    }
  });
})();
