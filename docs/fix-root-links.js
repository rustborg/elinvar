// Rewrite relative links to root-level repository docs (../AGENTS.html, etc.)
// onto mdbook's path_to_root so redirects work under subpaths like GitHub Pages.
(function () {
  var root = typeof path_to_root === "string" ? path_to_root : "";
  var re = /^(?:\.\.\/)+((?:AGENTS|REQUIREMENTS|README|NOTICES|FOCUS)\.html(?:#.*)?)$/;
  document.querySelectorAll("a[href]").forEach(function (a) {
    var href = a.getAttribute("href");
    var m = href && href.match(re);
    if (m) {
      a.setAttribute("href", root + m[1]);
    }
  });
})();
