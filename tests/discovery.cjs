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
      prefs = {}, fullReads = 0, descriptionReads = 0;
    const rows = ["movie", "show"].map((kind, i) => ({
      id: String(i + 1),
      kind,
      title: i ? "2012" : "1917",
      genres: ["Drama"],
      summary: "Test summary", cast:["Test Actor"],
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
        { if (!u.searchParams.has("cards")) fullReads++;
          return r.fulfill({json:{movies:rows.map(m=>u.searchParams.has("cards") ? Object.fromEntries(Object.entries(m).filter(([k])=>!["cast","summary"].includes(k))) : m)}}); }

      if (path === "/api/preferences") {
        if (r.request().method() === "POST") { const body=r.request().postDataJSON(); if(body.changes) { for(const [id,value] of Object.entries(body.changes)) {if(value===null) delete prefs[id];else prefs[id]=value;} } else prefs=body; }
        return r.fulfill({ json: prefs });
      }
      if (path === "/api/descriptions") { descriptionReads++;
        return r.fulfill({
          json: { plots: { 1: "En domare på månen", 2: "En domare på månen" } },
        });
      }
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
    if (fullReads || descriptionReads) throw Error("Search metadata loaded before demand");
    for (const [view, title] of [
      ["home", "1917"],
      ["series", "2012"],
    ]) {
      await p.locator("[data-view=" + view + "]").click();
      await p.locator("#query").fill("Test Actor");
      await p.waitForFunction(()=>document.querySelectorAll("#cards .card").length===1);
      if (fullReads!==1) throw Error("Metadata should load once per catalog generation");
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
      for(const action of ['like','tonight','reset']) {
        await p.locator('#movie-not-interested').click();
        await p.locator('[data-feedback='+action+']').click();
        await p.waitForFunction(()=>document.querySelector('#movie-feedback-options').hidden);
        const id=view==='home'?'1':'2';
        if(action==='like' && prefs[id].sentiment!=='like') throw Error('Like not persisted');
        if(action==='tonight' && !(prefs[id].snoozedUntil>Date.now() && !prefs[id].hidden)) throw Error('Snooze not persisted');
        if(action==='reset' && prefs[id].sentiment) throw Error('Reset failed');
      }
      await p.locator("#close-movie").click();
    }
    await p.locator('#open-chat').click();
    for(const width of [320,390,1440]) {
      await p.setViewportSize({width,height:900});
      await p.locator('#other-picks').evaluate(e=>e.hidden=false);
      const a=await p.locator('#chat-form button[type=submit]').boundingBox(),other=await p.locator('#other-picks').boundingBox();
      const gap=Math.abs(a.y-other.y)<1?other.x-a.x-a.width:other.y-a.y-a.height;
      if(gap<9) throw Error('Suggestion actions touch at '+width);
      await p.evaluate(()=>{document.querySelector('#admin-panel').hidden=false;document.querySelector('#theme-form').hidden=false;});
      const boxes=await p.locator('#theme-form input[type=color]').evaluateAll(es=>es.map(e=>{let r=e.getBoundingClientRect();return {x:r.x,y:r.y,width:r.width};}));
      if(boxes.some(box=>Math.abs(box.y-boxes[0].y)>1 || Math.abs(box.width-boxes[0].width)>1 || box.width<=0)) throw Error('Theme colors not in equal thirds at '+width);
      if(await p.locator('#ai-provider option[value=hermes]').count()!==1 || await p.locator('#secondary-provider option[value=hermes]').count()!==1) throw Error('Hermes profile option missing');
      await p.evaluate(()=>document.querySelector('#admin-panel').hidden=true);
    }
    await p.locator('#open-search').click();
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
        ": lazy metadata, bilingual actor/plot search, feedback, action spacing, color thirds, Hermes options and session cleanup passed",
    );
    await b.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
