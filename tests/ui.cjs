const { chromium, webkit } = require("playwright");
const fs = require("fs");
const assert = (x, s) => {
  if (!x) throw Error(s);
};
(async () => {
  for (const engine of [chromium, webkit]) {
    const browser = await engine.launch({
      headless: true,
      args: engine === chromium ? ["--no-sandbox"] : [],
    });
    const page = await browser.newPage({
      viewport: { width: 375, height: 900 },
      serviceWorkers: "block",
    });
    page.setDefaultTimeout(30000);
    let language = "en",
      errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    const rows = ["movie", "show"].flatMap((kind, k) =>
      Array.from({ length: 80 }, (_, i) => ({
        id: String(k * 100 + i + 1),
        kind,
        title: kind + " " + i,
        year: 2000 + i,
        tmdbId: String(k * 100 + i + 1),
        genres: ["Drama"],
        summary: "English plot",
        collections: [],
        watched: false,
        imdbRating: 7.8,
      })),
    );
    const base = "http://127.0.0.1:18110";
    await page.route(
      (u) => u.origin === base && u.pathname === "/",
      (r) =>
        r.fulfill({
          contentType: "text/html",
          body: fs.readFileSync("/app-static/index.html"),
        }),
    );
    for (const file of ["app.js", "style.css"])
      await page.route("**/" + file + "*", (r) =>
        r.fulfill({
          contentType: file.endsWith("js") ? "text/javascript" : "text/css",
          body:
            file === "app.js"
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
              : fs.readFileSync("/app-static/" + file),
        }),
      );
    await page.route("**/api/**", (r) => {
      const u = new URL(r.request().url());
      let json;
      if (u.pathname === "/api/me")
        json = { id: "1", name: "Test", admin: false, aiReady: true };
      else if (u.pathname === "/api/descriptions")
        json = {
          plots: Object.fromEntries(
            rows.map((m) => [
              m.id,
              language === "sv" ? "Svensk handling" : "English plot",
            ]),
          ),
        };
      else if (u.pathname.startsWith("/api/watchlist/"))
        json = { added: r.request().method() === "POST" };
      else if (["/api/movies", "/api/catalog"].includes(u.pathname))
        json = { movies: rows };
      else if (u.pathname === "/api/description-language") {
        if (r.request().method() === "POST")
          language = r.request().postDataJSON().language;
        json = { language };
      } else if (u.pathname.startsWith("/api/details/")) {
        const id = Number(u.pathname.split("/").pop());
        json = {
          summary:
            u.searchParams.get("language") === "sv"
              ? "Svensk handling"
              : "English plot",
          translated: true,
          plexTrailer: true,
          collectionName: "Samling",
          collectionIds: [String(id), String(id + 1), String(id + 2)],
        };
      } else return r.fulfill({ status: 404 });
      return r.fulfill({ json });
    });
    await page.addInitScript(
      () =>
        (HTMLMediaElement.prototype.play = function () {
          return Promise.resolve();
        }),
    );
    await page.route("**/api/poster/**", (r) =>
      r.fulfill({
        contentType: "image/png",
        body: fs.readFileSync("/app-static/app-icon.png"),
      }),
    );
    await page.goto(base);
    console.log(engine.name()+": loaded");
    await page.locator("#cards .card").first().waitFor();
    await page.locator("#settings-toggle").click();
    await Promise.all([
      page.waitForEvent("load"),
      page.locator("#description-language").selectOption("sv"),
    ]);
    await page.locator("#cards .card").first().waitFor();
    await page.waitForFunction(() => descriptionLanguage === "sv");
    console.log(engine.name()+": language set");
    if (await page.locator("#settings-toggle").getAttribute("aria-expanded") === "true")
      await page.locator("#settings-toggle").click();
    await page.evaluate(() =>
      catalog.forEach((m, i) => {
        m.watched = i % 2 === 0;
        m.imdbRating = i % 2 === 0 ? 8.5 : 6.5;
      }),
    );
    for (const width of [375, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      for (const kind of ["home", "series"]) {
        console.log(engine.name()+": "+width+" "+kind);
        await page.locator("[data-view=" + kind + "]").click();
        await page
          .locator(".advanced-filters")
          .evaluate((e) => (e.open = false));
        assert(
          (await page.locator("#imdb-min").isHidden()) &&
            (await page.locator("#toggle-watched").isHidden()),
          "controls collapsed under Filter",
        );
        await page.locator(".advanced-filters summary").click();
        assert(
          (await page.locator("#imdb-min").isVisible()) &&
            (await page.locator("#toggle-watched").isVisible()),
          "controls visible under Filter",
        );
        await page.locator("#seen").selectOption("all");
        await page.locator("#toggle-watched").click();
        assert(
          (await page.locator("#seen").inputValue()) === "unseen",
          "hide watched synced",
        );
        assert(
          await page.evaluate(() => selection.every((m) => !m.watched)),
          "watched hidden",
        );
        await page.locator("#toggle-watched").click();
        await page.locator("#imdb-min").fill("8");
        await page.locator("#imdb-min").dispatchEvent("change");
        assert(
          await page.evaluate(
            () =>
              selection.length > 0 && selection.every((m) => m.imdbRating >= 8),
          ),
          "IMDb works",
        );
        await page.locator("#imdb-min").fill("");
        await page.locator("#imdb-min").dispatchEvent("change");
        const card = page.locator("#cards .card").first();
        const spacing = await card.evaluate(e => {
          const title=e.querySelector('h3').getBoundingClientRect();
          const poster=e.querySelector('.poster').getBoundingClientRect();
          const facts=e.querySelector('.meta-facts').getBoundingClientRect();
          const genres=e.querySelector('.meta-genres').getBoundingClientRect();
          const box=e.getBoundingClientRect();
          return { top:title.top-poster.bottom, bottom:box.bottom-genres.bottom,
            separate:genres.top>=facts.bottom-.5,
            single:getComputedStyle(e.querySelector('.meta-facts')).whiteSpace==='nowrap',
            left:title.left-box.left };
        });
        assert(spacing.separate && spacing.single, 'genres on second metadata row');
        assert(Math.abs(spacing.top-12)<1 && Math.abs(spacing.bottom-12)<1 && Math.abs(spacing.left-12)<1, 'matching card title and genre insets');
        await card.hover();
        assert(
          await card.evaluate(
            (e) => !getComputedStyle(e).boxShadow.includes("201, 31, 50"),
          ),
          "no red hover",
        );
        await card.click();
        await page.waitForFunction(
          () => document.querySelectorAll("#collection-cards .card").length > 0,
          null,
          { timeout: 5000 },
        );
        await page.locator("#collection-cards .card").first().hover();
        assert(
          await page
            .locator("#collection-cards .card")
            .first()
            .evaluate(
              (e) => !getComputedStyle(e).boxShadow.includes("201, 31, 50"),
            ),
          "no red collection hover",
        );
        const selected = page.locator("#collection-cards [aria-current]");
        if (await selected.count())
          assert(
            (await selected.evaluate(
              (e) => getComputedStyle(e).outlineStyle,
            )) === "none",
            "no selection ring",
          );
        await page.locator("#close-movie").click();
      }
    }
    assert(!errors.length, errors.join(","));
    await browser.close();
    console.log(
      engine.name() + " movie/TV filters, watched state and card styles passed",
    );
  }
})();
