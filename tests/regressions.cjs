const { chromium, webkit } = require("playwright");
const fs = require("fs");
(async () => {
  for (const engine of [chromium, webkit]) {
    const b = await engine.launch({
      headless: true,
      args: engine === chromium ? ["--no-sandbox"] : [],
    });
    const p = await b.newPage();
    let expired = false,
      prefs = {};
    const rows = ["movie", "show"].map((kind, i) => ({
      id: String(i + 1),
      kind,
      title: i ? "2012" : "1917",
      genres: ["Drama"],
      summary: "Test summary",
      year: 2019,
      imdbRating: 8.2,
      watched: false,
      posterVersion: "9",
    }));
    await p.route("**/*", (r) => {
      const u = new URL(r.request().url()),
        path = u.pathname;
      if (path === "/")
        return r.fulfill({
          contentType: "text/html",
          body: fs.readFileSync("/app-static/index.html"),
        });
      if (["/app.js", "/style.css"].includes(path))
        return r.fulfill({
          contentType: path.endsWith("js") ? "text/javascript" : "text/css",
          body:
            path === "/app.js"
              ? Buffer.concat([
                  Buffer.from(
                    "const UI_EN=" +
                      fs.readFileSync("/app-static/locales/en.json", "utf8") +
                      ";\n",
                  ),
                  fs.readFileSync("/app-static/i18n.js"),
                  Buffer.from("\n"),
                  fs.readFileSync("/app-static/network.js"),
                  Buffer.from("\n"),
                  fs.readFileSync("/app-static/app.js"),
                ])
              : fs.readFileSync("/app-static" + path),
        });
      if (path === "/api/me")
        return r.fulfill(
          expired
            ? { status: 401, json: { error: "Logga in" } }
            : {
                json: { id: "test", name: "Test", admin: false, aiReady: true },
              },
        );
      if (["/api/catalog", "/api/movies"].includes(path))
        return r.fulfill({ json: { movies: rows } });
      if (path === "/api/preferences") {
        if (r.request().method() === "POST") { const body=r.request().postDataJSON(); if(body.changes) { for(const [id,value] of Object.entries(body.changes)) {if(value===null) delete prefs[id];else prefs[id]=value;} } else prefs=body; }
        return r.fulfill({ json: prefs });
      }
      if (path === "/api/descriptions")
        return r.fulfill({
          json: { plots: { 1: "En domare på månen", 2: "En domare på månen" } },
        });
      if (path === "/api/description-language")
        return r.fulfill({ json: { language: "sv" } });
      if (path.startsWith("/api/poster/") || path === "/app-icon.png")
        return r.fulfill({
          contentType: "image/png",
          body: fs.readFileSync("/app-static/app-icon.png"),
        });
      if (path.startsWith("/api/details"))
        return r.fulfill({
          json: { summary: "Test summary", translated: true },
        });
      if (path.startsWith("/api/watchlist"))
        return r.fulfill({ json: { added: false } });
      return r.fulfill({ status: 404, body: "" });
    });
    await p.goto("http://test.local/");
    await p.locator("#cards .card").waitFor();
    await p.waitForTimeout(500);
    for (const [view, title] of [
      ["home", "1917"],
      ["series", "2012"],
    ]) {
      await p.locator("[data-view=" + view + "]").click();
      await p.locator("#query").fill(title);
      await p.waitForTimeout(250);
      if ((await p.locator("#cards .card").count()) !== 1)
        throw Error("Numeric title not found");
      await p.locator("#query").fill("domare");
      await p.waitForTimeout(250);
      if ((await p.locator("#cards .card").count()) !== 1)
        throw Error("Swedish description not searched");
      await p.locator("#cards .card").click();
      if (
        !(await p
          .locator("#movie-poster")
          .getAttribute("src")
          .then((s) => s.includes("?v=9")))
      )
        throw Error("Poster version absent");
      const style = await p.locator("#close-movie").evaluate((e) => {
        const s = getComputedStyle(e);
        return [s.outlineStyle, s.textDecorationLine, s.boxShadow];
      });
      if (style[0] !== "none" || style[1] !== "none" || style[2] === "none")
        throw Error("Close style regression");
      await p.locator("#close-movie").click();
    }
    await p.locator("#cards .card").click();
    expired = true;
    await p.evaluate(() => api("/api/me").catch(() => {}));
    const state = await p.evaluate(() => ({
      open: $("#movie-dialog").open,
      catalog: catalog.length,
      cache: readCache.size,
      video: $("#movie-video").children.length,
    }));
    if (state.open || state.catalog || state.cache || state.video)
      throw Error("Session data not cleared " + JSON.stringify(state));
    console.log(
      engine.name() +
        ": numeric titles, bilingual plots, movie/TV, poster URL, close styling and expired session passed",
    );
    await b.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
