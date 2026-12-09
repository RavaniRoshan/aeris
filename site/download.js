// Point the download links at the newest release's files and mark the visitor's platform.
// Without JavaScript, or if the GitHub API is unreachable, the links open the releases page.
(function () {
  "use strict";
  var repo = "RavaniRoshan/aeris";
  var ua = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent || "";
  var os = /win/i.test(ua) ? "windows" : /mac|iphone|ipad/i.test(ua) ? "mac" : /linux|x11|cros/i.test(ua) ? "linux" : "";
  if (os) {
    var mine = document.querySelector('[data-os="' + os + '"]');
    if (mine) mine.classList.add("mine");
  }
  var info = document.getElementById("release-info");
  fetch("https://api.github.com/repos/" + repo + "/releases?per_page=10", {
    headers: { Accept: "application/vnd.github+json" }
  })
    .then(function (r) {
      if (!r.ok) throw new Error("HTTP " + r.status);
      return r.json();
    })
    .then(function (releases) {
      var rel = releases.filter(function (r) { return !r.draft; })[0];
      if (!rel) {
        info.textContent = "No release has been published yet. Build from source in the meantime.";
        return;
      }
      var find = function (name) {
        return (rel.assets || []).filter(function (a) { return a.name === name; })[0];
      };
      var tgz = find("aeris-linux-x86_64.tar.gz");
      var sums = find("SHA256SUMS");
      var sbom = find("sbom.cdx.json");
      if (tgz) document.getElementById("linux-download").href = tgz.browser_download_url;
      if (sums) document.getElementById("linux-sums").href = sums.browser_download_url;
      if (sbom) document.getElementById("linux-sbom").href = sbom.browser_download_url;
      var date = (rel.published_at || "").slice(0, 10);
      var size = tgz ? " (" + (tgz.size / 1048576).toFixed(1) + " MB)" : "";
      info.textContent = rel.name + (date ? ", published " + date : "") + size + ".";
    })
    .catch(function () {
      info.textContent = "Could not reach GitHub to find the newest release. The links open the releases page instead.";
    });
})();
