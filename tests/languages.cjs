const { chromium, webkit } = require("playwright"),
  fs = require("fs");
const assert = (x, m) => {
  if (!x) throw Error(m);
};
const script =
  "const UI_EN=" +
  fs.readFileSync("/app-static/locales/en.json", "utf8") +
  ";\n" +
  ["i18n.js", "network.js", "app.js"]
    .map((f) => fs.readFileSync("/app-static/" + f, "utf8"))
    .join("\n");
(async () => {
  for (const engine of [chromium, webkit]) {
    const b = await engine.launch({
      headless: true,
      args: engine === chromium ? ["--no-sandbox"] : [],
    });
    const p = await b.newPage({
      locale: "sv-SE",
      viewport: { width: 390, height: 900 },
      serviceWorkers: "block",
    });
    let lang = "sv",
      prompts = [],
      savedAdmin = null,
      pendingAI = null,
      pollCount = 0,
      prefs = {},
      errors = [];
    let adminState = {
            provider: "claude",
            endpoint: "",
            model: "test",
            context_tokens: 64000,
            secondary: {provider:'ollama',endpoint:'http://ollama:11434',model:'filmtime-qwen3.5:4b',context_tokens:8192},
            fallback: false,
            users: {},
            allowed_emails: [],
          };
    p.on("pageerror", (e) => errors.push(e.message));
    const rows = ["movie", "show"].map((kind, i) => ({
      id: String(i + 1),
      kind,
      title: i ? "Show Original" : "Movie Original",
      genres: ["Comedy"],
      summary: "Original synopsis",
      year: 2020,
      imdbRating: 8,
      imdbVotes: 11763,
      imdbId: "tt1234567",
      watched: false,
      posterVersion: "1",
      seasons: 2,
      episodes: 12,
    }));
    await p.route("**/*", (r) => {
      const u = new URL(r.request().url()),
        path = u.pathname;
      const reply = (json) => r.fulfill({ json });
      if (path === "/")
        return r.fulfill({
          contentType: "text/html",
          body: fs.readFileSync("/app-static/index.html"),
        });
      if (path === "/app.js")
        return r.fulfill({ contentType: "text/javascript", body: script });
      if (path === "/style.css")
        return r.fulfill({
          contentType: "text/css",
          body: fs.readFileSync("/app-static/style.css"),
        });
      if (path === "/api/admin/integrations") return reply({revision:1,plex:{url:"http://plex:32400"},integrations:[{kind:"radarr",url:"http://radarr:7878",enabled:true,keySaved:true}]});
      if (path === "/api/admin/config") return reply({revision:1,history_seconds:300,library_seconds:300,public_url:"",hosts:["test.local"],environmentOverrides:{hosts:true}});
      if (path === "/api/me")
        return reply({
          id: "1",
          name: "Test User",
          admin: true,
          aiReady: true,
        });
      if (path === "/api/description-language") {
        if (r.request().method() === "POST")
          lang = r.request().postDataJSON().language;
        return reply({ language: lang });
      }
      if (path === "/api/preferences") {
        if (r.request().method() === 'POST') { const body=r.request().postDataJSON(); if(body.changes) { for(const [id,value] of Object.entries(body.changes)) {if(value===null) delete prefs[id];else prefs[id]=value;} } else prefs=body; }
        return reply(prefs);
      }
      if (path === "/api/catalog") return reply({ movies: rows });
      if (path === "/api/descriptions")
        return reply({
          plots: {
            1:
              u.searchParams.get("language") === "sv"
                ? "Svensk handling"
                : "English synopsis",
            2:
              u.searchParams.get("language") === "sv"
                ? "Svensk handling"
                : "English synopsis",
          },
        });
      if (path.startsWith("/api/details"))
        return reply({
          summary: lang === "sv" ? "Svensk handling" : "English synopsis",
          translated: true,
        });
      if (path.startsWith("/api/watchlist")) return reply({ added: false });
      if (path === "/api/guide") { const body=r.request().postDataJSON(); prompts.push(body); return reply({movies:rows.filter(m=>m.kind===body.kind),reason:"",retrieval:"metadata-guide"}); }
      if (path === "/api/recommend/jobs") {
        const body = r.request().postDataJSON();
        prompts.push(body);
        pendingAI = body;
        pollCount = 0;
        return reply({jobId:"test-job",status:"running"});
      }
      if (path === "/api/recommend/jobs/test-job") {
        if (++pollCount === 1) return reply({status:"running",elapsedSeconds:25});
        const body = pendingAI;
        return reply({
          movies: rows.filter((m) => m.kind === body.kind),
          reason:
            lang === "sv"
              ? "Förslag utifrån dina önskemål."
              : "Suggestions based on your preferences.",
        });
      }
      if (path === "/api/admin" && r.request().method() === "POST") {
        savedAdmin = r.request().postDataJSON();
        adminState = {...adminState,...savedAdmin};
        return reply({ok:true,aiReady:true,keys:{}});
      }
      if (path === "/api/admin")
        return reply({
          settings: adminState,
          caches: [],
          keys: {},
          history: { configured: false },
          libraries: {},
        });
      if (path === "/api/admin/ai-order") {
        assert(r.request().postDataJSON().expectedSwapped === !!adminState.key_slots_swapped, 'swap expected revision');
        const first=Object.fromEntries(['provider','endpoint','model','context_tokens'].map(k=>[k,adminState[k]]));
        adminState={...adminState,...adminState.secondary,secondary:first,key_slots_swapped:!adminState.key_slots_swapped};
        return reply({settings:adminState,keys:{},aiReady:true});
      }
      if (path === "/api/admin/diagnostics")
        return reply({
          requests: 1,
          serverErrors: 0,
          meanMs: 1,
          jobs: {
            "poster-library-status": { cached: 2, total: 2, updated: 1 },
          },
        });
      if (path.startsWith("/api/error"))
        return r.fulfill({
          status: 403,
          json: { error: "Endast administratören har åtkomst." },
        });
      if (path.startsWith("/api/poster") || path === "/app-icon.png")
        return r.fulfill({
          contentType: "image/png",
          body: fs.readFileSync("/app-static/app-icon.png"),
        });
      return r.fulfill({ status: 404, body: "" });
    });
    await p.goto("http://test.local/");
    await p.locator("#cards .card").first().waitFor();
    for (const selected of ["sv", "en", "sv"]) {
      if (selected !== lang) {
        await p.locator("#settings-toggle").click();
        await Promise.all([
          p.waitForEvent("load"),
          p.locator("#description-language").selectOption(selected),
        ]);
        await p.locator("#cards .card").first().waitFor();
      }
      assert(
        (await p.locator("html").getAttribute("lang")) === selected,
        "document language",
      );
      for (const view of ["home", "series"]) {
        await p.locator("[data-view=" + view + "]").click();
        await p.locator("#open-search").click();
        assert(
          (await p.locator("#open-search").textContent()).includes(
            selected === "sv" ? "Sök" : "Search",
          ),
          "navigation",
        );
        assert(await p.locator('#cards .card > .imdb-rating').count() === 0, 'old rating footer removed');
        assert(await p.locator('#cards .card .poster .poster-rating').count() > 0, 'card rating on poster');
        await p.locator("#cards .card").first().click();
        await p.waitForFunction(
          () =>
            document
              .querySelector("#movie-plot")
              .textContent.includes("synopsis") ||
            document
              .querySelector("#movie-plot")
              .textContent.includes("handling"),
        );
        assert(
          (await p.locator("#movie-title").textContent()).includes("Original"),
          "title untouched",
        );
        assert(
          (await p.locator("#movie-watchlist").textContent()).includes(
            selected === "sv" ? "Lägg till" : "Add to",
          ),
          "watchlist",
        );
        assert(
          (await p.locator("#movie-meta").textContent()).includes(
            selected === "sv" ? "Komedi" : "Comedy",
          ),
          "genre",
        );
        for (const width of [390, 1280]) {
          await p.setViewportSize({ width, height: 900 });
          const layout = await p.evaluate(() => {
            const a = document.querySelector('#movie-not-interested');
            const b = document.querySelector('#movie-watchlist');
            const ra = a.getBoundingClientRect(), rb = b.getBoundingClientRect();
            const sa = getComputedStyle(a), sb = getComputedStyle(b);
            return { left: ra.right <= rb.left, aligned: Math.abs(ra.top-rb.top)<1,
              styled: ['backgroundColor','color','borderRadius','padding','fontWeight'].every(k => sa[k]===sb[k]),
              fits: rb.right <= innerWidth };
          });
          const icons = await p.evaluate(() => {
            const group = document.querySelector('.movie-resource-links');
            return group.previousElementSibling.id === 'movie-meta' &&
              [...group.querySelectorAll('a')].every(a => a.querySelector('svg') && a.getAttribute('aria-label') &&
                getComputedStyle(a).backgroundColor === 'rgba(0, 0, 0, 0)' && getComputedStyle(a).borderWidth === '0px' &&
                getComputedStyle(a).boxShadow === 'none');
          });
          assert(icons, 'bare accessible icons below metadata');
          const badge = await p.evaluate(() => {
            const rating=document.querySelector('#movie-rating');
            const r=rating.getBoundingClientRect(), img=document.querySelector('#movie-poster').getBoundingClientRect();
            return r.top >= img.top && r.bottom < img.bottom && Math.abs(r.left-img.left-10)<1 && Math.abs(r.top-img.top-10)<1 && getComputedStyle(rating).backgroundColor==='rgb(245, 197, 24)' && rating.querySelector('.movie-rating-votes')?.textContent.includes('11');
          });
          assert(badge, 'IMDb rating and votes within top-left poster corner');
          assert(layout.left && layout.aligned && layout.styled && layout.fits, 'Watchlist action layout at '+width);
        }
        for (const selector of ['#movie-not-interested', '#movie-watchlist']) {
          await p.mouse.move(0,0);
          await p.waitForFunction(s=>getComputedStyle(document.querySelector(s)).backgroundColor==='rgb(246, 235, 237)', selector, {timeout:5000});
          await p.locator(selector).hover();
          await p.waitForFunction(s=>getComputedStyle(document.querySelector(s)).backgroundColor==='rgb(179, 28, 45)', selector, {timeout:5000});
        }
        await p.setViewportSize({ width:390, height:900 });
        await p.locator('#movie-not-interested').click();
        await p.locator('[data-feedback=dislike]').click();
        await p.locator('#close-movie').click();
        await p.waitForFunction(() => preferenceData[mediaKind === 'movie' ? '1' : '2']?.hidden === true);
        await p.locator('#personal-picks').click();
        await p.locator('#hidden-picks').click();
        await p.locator('#hidden-list .hidden-row').waitFor();
        assert(await p.locator('#hidden-list .hidden-row').count()===1, 'hidden titles scoped to media type');
        const other = view === 'home' ? '2' : '1';
        const otherBefore = JSON.stringify(prefs[other]);
        const current = view === 'home' ? '1' : '2';
        assert((await p.locator('#hidden-list').textContent()).includes(view==='home'?'Movie Original':'Show Original'), 'hidden title shown');
        await p.locator('#hidden-list .hidden-row button').click();
        await p.waitForFunction(() => document.querySelectorAll('#hidden-list .hidden-row').length===0);
        assert(!prefs[current]?.hidden && JSON.stringify(prefs[other])===otherBefore, 'restore only selected title');
        assert(await p.locator('#restore-hidden-all').isDisabled(), 'empty hidden list');
        await p.locator('#close-hidden').click();
        const sameStyle = await p.evaluate(() => {
          const base = getComputedStyle(document.querySelector('#open-chat'));
          return ['#hidden-picks','#refresh','#more','#test-ai','#movie-watchlist'].every(id => {
            const other=getComputedStyle(document.querySelector(id));
            return ['borderRadius','borderWidth','fontSize','fontWeight','padding','minHeight'].every(k => base[k]===other[k]);
          });
        });
        assert(sameStyle,'shared Ask AI button geometry');
        await p.locator("#open-quiz").click();
        assert(
          (await p.locator("#q-mood").locator("..").textContent()).includes(
            selected === "sv" ? "Vilken känsla" : "What mood",
          ),
          "guide",
        );
        await p.locator("#quiz-form button[type=submit]").click();
        await p.waitForFunction(() => !document.querySelector('#quiz-form button[type=submit]').disabled);
        await p.locator('#open-search').click();
        await p.locator('#open-quiz').click();
        await p.waitForFunction(
          () =>
            !document.querySelector("#quiz-form button[type=submit]").disabled,
        );
        assert(prompts.at(-1).language === selected, "AI language");
        assert(Number.isInteger(prompts.at(-1).guide.genre) && Number.isInteger(prompts.at(-1).guide.mood), "guide sends structured choices in both languages and media views");
        assert(await p.locator('#ai-note').textContent() === '', 'metadata guide has no AI waiting message');
        assert(await p.locator('#cards .card').count() === 1, 'completed background result is rendered');
        assert(await p.locator('#result-title').textContent() === (selected==='sv'?'Förslag':'Suggestions'), 'neutral suggestion heading');
        for (const selector of ['#quiz-form button[type=submit]', '#chat-form button[type=submit]'])
          assert(await p.locator(selector).textContent() === (selected==='sv'?'Visa förslag':'Show suggestions'), 'neutral action label');
        await p.locator("#open-search").click();
      }
      await p.locator("#settings-toggle").click();
      await p.locator("#admin-nav").click();
      await p.locator("#diagnostics").waitFor();
      await p.locator('#admin-form button[type=submit]').click();
      await p.waitForFunction(() => document.querySelector('#admin-note').textContent.length > 0);
      assert(savedAdmin?.provider === 'claude' && savedAdmin?.secondary?.provider === 'ollama', 'independent profiles saved');
      assert(savedAdmin.secondary.endpoint === 'http://ollama:11434' && savedAdmin.fallback === false, 'local endpoint and opt-in reserve saved');
      await p.locator('#ai-key').fill('typed-new-key');
      await p.locator('#ai-move-up').click();
      await p.waitForFunction(()=>document.querySelector('#ai-provider').value==='ollama');
      assert(savedAdmin.apiKey==='typed-new-key','unsaved key saved before swap');
      assert(await p.locator('#ai-model').inputValue()==='filmtime-qwen3.5:4b','model moved with provider');
      assert(await p.locator('#ai-context').inputValue()==='8192','context moved with model');
      assert(await p.locator('#secondary-provider').inputValue()==='claude','primary becomes secondary');
      assert(await p.locator('#ai-key').inputValue()==='' && await p.locator('#secondary-key').inputValue()==='','secret fields cleared');
      assert(await p.locator('#ai-move-down').getAttribute('aria-label')===(selected==='sv'?'Flytta till sekundär AI':'Move to secondary AI'),'localized arrow');
      await p.locator('#ai-move-down').click();
      await p.waitForFunction(()=>document.querySelector('#ai-provider').value==='claude');
      assert(await p.locator('#ai-context').inputValue()==='64000','reverse swap restores context');
      await p.locator('#cache-details').evaluate(e => e.open=true);
      const syncGap = await p.evaluate(() => {
        const a=document.querySelector('#history-sync').getBoundingClientRect();
        const b=document.querySelector('#admin-sync').getBoundingClientRect();
        return Math.abs(a.top-b.top)<1 ? b.left-a.right : b.top-a.bottom;
      });
      assert(Math.abs(syncGap-12)<1, 'sync controls have consistent separation');
      await p.locator('#cache-details').evaluate(e => e.open=false);
      assert(await p.locator('#secondary-provider').inputValue() === 'ollama', 'secondary provider loaded');
      assert(await p.locator('#secondary-model').inputValue() === 'filmtime-qwen3.5:4b', 'secondary model loaded');
      assert(!(await p.locator('#ai-fallback').isChecked()), 'fallback disabled by default');
      assert(await p.locator('#admin-form h2').first().textContent() === (selected==='sv'?'Primär AI':'Primary AI'), 'primary heading');
      assert(await p.locator('#admin-form h2').nth(1).textContent() === (selected==='sv'?'Sekundär AI':'Secondary AI'), 'secondary heading');
      assert(
        (await p.locator("#admin-panel h1").textContent()) ===
          (selected === "sv" ? "Inställningar" : "Settings"),
        "admin heading",
      );
      assert(
        (await p.locator("#diagnostics h2").textContent()) ===
          (selected === "sv" ? "Driftstatus" : "System status"),
        "diagnostics",
      );
      const error = await p.evaluate(() =>
        api("/api/error").catch((e) => e.message),
      );
      assert(
        error ===
          (selected === "sv"
            ? "Endast administratören har åtkomst."
            : "Only administrators have access."),
        "backend error",
      );
      await p.locator("[data-view=home]").click();
    }
    await p.addInitScript(()=>{Storage.prototype.setItem=function(){throw new DOMException('Storage blocked','SecurityError')}});
    await p.reload();await p.locator('#cards .card').first().waitFor();await p.locator('#settings-toggle').click();await Promise.all([p.waitForEvent('load'),p.locator('#description-language').selectOption('en')]);await p.locator('#cards .card').first().waitFor();assert(await p.locator('html').getAttribute('lang')==='en','Language switch with blocked storage');
    const dynamic=await p.evaluate(()=>t('32 träffar i hela ditt bibliotek.'));assert(dynamic==='32 results across your library.','Dynamic backend text');
    assert(!errors.length, errors.join("\n"));
    console.log(
      engine.name() +
        ": sv/en/sv, saved language, movie/TV, guide, AI payload, popup, admin and errors passed",
    );
    await b.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
