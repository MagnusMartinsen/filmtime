"use strict";
const $ = (s) => document.querySelector(s);
let readCache = new Map(),
  pendingReads = new Map(),
  searchText = new WeakMap(),
  descriptionPlots = {},
  descriptionLanguage = "en",
  activeMovie = null,
  popupEpoch = 0,
  personalHistory = {},
  loadedAccountId = null,
  showAll = false,
  lastPrompt = "",
  catalog = [],
  movies = [],
  mediaKind = "movie",
  user = null,
  selection = [],
  limit = 30,
  timer,
  toastTimer;
function tell(message, sticky = false) {
  $("#status").textContent = message;
  $("#status").hidden = false;
  clearTimeout(toastTimer);
  if (!sticky)
    toastTimer = setTimeout(() => ($("#status").hidden = true), 6500);
}
let catalogGeneration = 0,
  catalogReady = false;
function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}
function normalize(s) {
  return String(s || "")
    .toLocaleLowerCase("sv")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "");
}
async function load(force = false) {
  const generation = ++catalogGeneration;
  catalogReady = false;
  if (force) {
    readCache.clear();
    pendingReads.clear();
    descriptionPlots = {};
  }
  user = await api("/api/me");
  if (loadedAccountId !== user.id) {
    loadedAccountId = user.id;
    readCache.clear();
    pendingReads.clear();
    descriptionPlots = {};
    personalHistory = {};
    descriptionLanguage = (await api("/api/description-language")).language;
    if (descriptionLanguage !== uiLanguage) {
      reloadLanguage(descriptionLanguage);
      return;
    }
    $("#description-language").value = descriptionLanguage;
    preferenceData = {};
    const preferenceAccount = user.id;
    preferenceRead = api("/api/preferences")
      .then((d) => {
        if (preferenceAccount === user?.id) { preferenceData = d; if (mode === "personal" && catalogReady) personal(); }
      })
      .catch(() => {});
    lastPrompt = "";
    modeResults = {};
    $("#chat-form").reset();
    $("#quiz-form").reset();
    $("#filters").reset();
    showAll = false;
    $("#refine-field").hidden = true;
    $("#refine-search").checked = false;
    $("#other-picks").hidden = true;
  }
  $("#username").textContent = user.name;
  api("/api/theme").then(applyTheme).catch(() => {});
  $("#account").hidden = false;
  $("#welcome").hidden = true;
  $("#edition").hidden = true;
  $("#library").hidden = false;
  $("#navigation").hidden = false;
  document.body.classList.add("signed-in");
  $("#admin-nav").hidden = !user.admin;
  $("#refresh").disabled = true;
  try {
    const initial = await api(
      "/api/catalog?cards=1" + (force ? "&refresh=1" : "&preview=1"),
    );
    if (generation !== catalogGeneration) return;
    catalog = initial.movies;
    movies = catalog.filter((m) => (m.kind || "movie") === mediaKind);
    if (force) { searchMetadataKey = ""; searchMetadataPending = null; }
    const prev = $("#genre").value;
    $("#genre").replaceChildren(el("option", "", t("Alla genrer")));
    $("#genre").firstChild.value = "";
    [...new Set(movies.flatMap((m) => m.genres))].sort().forEach((g) => {
      const o = el("option", "", genreLabel(g));
      o.value = g;
      $("#genre").append(o);
    });
    $("#genre").value = prev;
    try {
      hideWatched =
        localStorage.getItem("filmtime-hide-watched-" + user.id) === "true";
    } catch {}
    $("#seen").value = hideWatched ? "unseen" : "all";
    watchedControl();
    catalogReady = force;
    updateSelection();
    if (force && $("#query").value.trim()) ensureSearchLanguages();
    restoreUpdateDraft();
    if (!force) {
      const epoch = sessionEpoch,
        account = user.id;
      setTimeout(() => {
        if (epoch === sessionEpoch && user?.id === account)
          completeCatalog(epoch, account, generation);
      }, 100);
    }
  } finally {
    $("#refresh").disabled = false;
  }
}
// Glob matching uses a linear scan; user input is never executable regular expression.
function glob(text, pattern) {
  let i = 0,
    j = 0,
    star = -1,
    mark = 0;
  pattern = "*" + pattern + "*";
  while (i < text.length) {
    if (pattern[j] === "?" || pattern[j] === text[i]) {
      i++;
      j++;
    } else if (pattern[j] === "*") {
      star = j++;
      mark = i;
    } else if (star !== -1) {
      j = star + 1;
      i = ++mark;
    } else return false;
  }
  while (pattern[j] === "*") j++;
  return j === pattern.length;
}
function searchPlan(query) {
  const ratings = [];
  let text = normalize(query).replace(
    /imdb\s*(>=|<=|>|<|=|≥|≤|:)?\s*(\d+(?:[.,]\d+)?)/g,
    (_, op, n) => {
      ratings.push({ op: op || ">=", n: Number(n.replace(",", ".")) });
      return " ";
    },
  );
  return { words: text.split(/\s+/).filter(Boolean), ratings };
}
function ratingMatches(value, rule) {
  if (!Number.isFinite(value)) return false;
  return {
    ">=": () => value >= rule.n,
    "≥": () => value >= rule.n,
    ":": () => value >= rule.n,
    "<=": () => value <= rule.n,
    "≤": () => value <= rule.n,
    ">": () => value > rule.n,
    "<": () => value < rule.n,
    "=": () => value === rule.n,
  }[rule.op]();
}
function imdb(m) {
  return typeof m.imdbRating === "number" &&
    m.imdbRating > 0 &&
    m.imdbRating <= 10
    ? m.imdbRating
    : null;
}
const searchAliases = [
  ["komedi", "comedy", "comedies", "rolig", "funny"],
  ["skräck", "horror", "läskig", "scary"],
  ["äventyr", "adventure"],
  ["kriminalfilm", "kriminal", "crime", "brott"],
  ["romantik", "romance", "romantic", "romantisk"],
  ["science fiction", "sci-fi", "scifi", "rymdfilm"],
  ["familj", "family", "familjefilm"],
  ["animerat", "animation", "animated", "tecknat"],
  ["krig", "war", "krigsfilm"],
  ["dokumentär", "documentary"],
  ["historia", "history", "historisk", "historical"],
  ["mysterium", "mystery", "mysterier"],
  ["fantasi", "fantasy"],
  ["spänning", "suspense", "thriller"],
  ["musik", "music"],
  ["musikal", "musical"],
  ["västern", "western"],
  ["rymd", "space", "rymden"],
  ["rymdskepp", "spaceship", "spacecraft"],
  ["utomjording", "alien", "aliens", "utomjordingar"],
  ["astronaut", "astronauts", "astronauter"],
  ["tidsresa", "time travel", "tidsresor"],
  ["framtid", "future", "framtiden"],
  ["förflutet", "past", "dåtiden"],
  ["kärlek", "love"],
  ["vänskap", "friendship"],
  ["hämnd", "revenge", "vengeance"],
  ["mord", "murder", "murders"],
  ["mördare", "killer", "murderer"],
  ["seriemördare", "serial killer"],
  ["polis", "police", "poliser"],
  ["detektiv", "detective"],
  ["försvunnen", "missing", "försvinnande", "disappearance"],
  ["kidnappning", "kidnapping", "abduction"],
  ["rån", "robbery", "heist"],
  ["bankrån", "bank robbery", "bank heist"],
  ["fängelse", "prison", "jail"],
  ["flykt", "escape"],
  ["överlevnad", "survival", "survive", "överleva"],
  ["ö", "island", "isolerad ö"],
  ["hav", "ocean", "sea", "havet"],
  ["ubåt", "submarine"],
  ["sjöpirat", "pirate", "pirater"],
  ["skattjakt", "treasure hunt"],
  ["spöke", "ghost", "ghosts", "spöken"],
  ["hemsökt", "haunted"],
  ["vampyr", "vampire", "vampires", "vampyrer"],
  ["zombie", "zombies"],
  ["monster", "monsters"],
  ["häxa", "witch", "witches", "häxor"],
  ["magi", "magic"],
  ["superhjälte", "superhero", "superhjältar"],
  ["robot", "robots", "robotar"],
  ["artificiell intelligens", "artificial intelligence"],
  ["katastrof", "disaster"],
  ["jordbävning", "earthquake"],
  ["sjukdom", "disease", "illness"],
  ["pandemi", "pandemic"],
  ["soldat", "soldier", "soldiers", "soldater"],
  ["spion", "spy", "spies", "spioner"],
  ["terrorist", "terrorism"],
  ["andra världskriget", "world war ii", "second world war"],
  ["första världskriget", "world war i", "first world war"],
  ["barn", "child", "children"],
  ["ungdom", "teenager", "teenagers", "tonåring", "tonåringar"],
  ["skola", "school"],
  ["hund", "dog", "dogs", "hundar"],
  ["katt", "cat", "cats", "katter"],
  ["jul", "christmas"],
  ["bröllop", "wedding"],
  ["skilsmässa", "divorce"],
  ["sorg", "grief"],
  ["förlust", "loss"],
  ["fattigdom", "poverty"],
  ["rikedom", "wealth"],
  ["sjukhus", "hospital"],
  ["läkare", "doctor"],
  ["rättegång", "trial", "courtroom"],
  ["advokat", "lawyer"],
  ["journalist", "reporter"],
  ["sann historia", "true story"],
  ["baserad på verkliga händelser", "based on true events"],
  ["fotboll", "football", "soccer"],
  ["sport", "sports"],
  ["resa", "journey", "trip"],
  ["roadtrip", "road trip"],
  ["sverige", "sweden"],
  ["svensk", "swedish"],
  ["engelsk", "english"],
  ["fransk", "french"],
  ["japansk", "japanese"],
  ["koreansk", "korean"],
].map((group) => group.map(normalize));
function bilingualTerms(words) {
  const joined = words.join(" "),
    used = new Set(),
    terms = [];
  for (const group of searchAliases) {
    const found = group.find((alias) =>
      (" " + joined + " ").includes(" " + alias + " "),
    );
    if (found) {
      terms.push(group);
      for (const w of found.split(" ")) used.add(w);
    }
  }
  for (const word of words) if (!used.has(word)) terms.push([word]);
  return terms;
}
function choose(shuffle = false) {
  listMode = "all";
  const plan = searchPlan($("#query").value),
    terms = bilingualTerms(plan.words);
  const genre = $("#genre").value,
    max = Number($("#duration").value),
    seen = $("#seen").value;
  const minRating = $("#imdb-min").value,
    maxRating = $("#imdb-max").value;
  let pool = movies.filter((m) => {
    const rating = imdb(m),
      text = terms.length ? indexedText(m) : "";
    return (
      (!genre || m.genres.includes(genre)) &&
      (!max || (m.minutes > 0 && m.minutes <= max)) &&
      (seen !== "unseen" || !m.watched) &&
      (seen !== "seen" || m.watched) &&
      terms.every((group) => group.some((w) => glob(text, w))) &&
      plan.ratings.every((r) => ratingMatches(rating, r)) &&
      (minRating === "" || (rating !== null && rating >= Number(minRating))) &&
      (maxRating === "" || (rating !== null && rating <= Number(maxRating)))
    );
  });
  if (shuffle) {
    for (let i = pool.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [pool[i], pool[j]] = [pool[j], pool[i]];
    }
  } else {
    pool.sort((a, b) => {
      if (plan.ratings.length || minRating !== "" || maxRating !== "")
        return (
          (imdb(b) || 0) - (imdb(a) || 0) ||
          a.title.localeCompare(b.title, uiLocale())
        );
      const q = normalize($("#query").value);
      return (
        Number(normalize(b.title).includes(q)) -
          Number(normalize(a.title).includes(q)) ||
        a.title.localeCompare(b.title, uiLocale())
      );
    });
  }
  const trending =
    !showAll &&
    !$("#query").value.trim() &&
    !genre &&
    !max &&
    $("#imdb-min").value === "" &&
    $("#imdb-max").value === "" &&
    !shuffle;
  if (trending) {
    const popular = pool.filter((m) => Number.isFinite(m.popularRank));
    if (popular.length)
      pool = popular.sort((a, b) => a.popularRank - b.popularRank);
  }
  selection = pool;
  $("#result-title").textContent =
    seen === "seen"
      ? mediaKind === "show"
        ? t("Sedda serier")
        : t("Sedda filmer")
      : mediaKind === "show"
        ? t("TV-serier")
        : t("Filmer");
  if (trending)
    $("#result-title").textContent = pool.some((m) =>
      Number.isFinite(m.popularRank),
    )
      ? t("Populärt just nu")
      : t("Ditt bibliotek");
  $("#result-info").textContent =
    trending && pool.some((m) => Number.isFinite(m.popularRank))
      ? t("TMDB via Seerr · i ditt bibliotek")
      : t("{0} träffar", pool.length.toLocaleString(uiLocale()));
  limit = 32;
  render();
  if ("requestIdleCallback" in window)
    requestIdleCallback(warmCovers, { timeout: 3000 });
}
function render(append = false) {
  if (!append) $("#cards").replaceChildren();
  $("#empty").hidden = selection.length > 0;
  $("#empty").textContent =
    (mode === "chat" || mode === "quiz") && !modeResults[mode]
      ? t("Dina förslag visas här.")
      : catalogReady
        ? t("Inga titlar matchar dina val.")
        : t("Söker i resten av biblioteket…");
  selection
    .slice(append ? Math.max(0, limit - 32) : 0, limit)
    .forEach((m, index) => {
      const card = movieCard(m, index, append);
      $("#cards").append(card);
    });
  $("#more").hidden = selection.length <= limit;
}
function openMovie(m) {
  activeMovie = m;
  $("#movie-watchlist").disabled = false;
  $("#movie-watchlist").textContent = t("Lägg till i min Watchlist");
  const epoch = ++popupEpoch;
  $("#movie-video").replaceChildren();
  $("#movie-video").hidden = true;
  $("#movie-collection").hidden = true;
  $("#movie-title").textContent = m.title;
  $("#movie-poster").src = m.watchlistOnly ? posterUrl(m) : posterUrl(m) + "&size=detail";
  $("#movie-plex").hidden = !!m.watchlistOnly;
  $("#movie-not-interested").parentElement.hidden = !!m.watchlistOnly;
  feedbackOptions.hidden = true; dislike.setAttribute("aria-expanded", "false");
  $("#movie-poster").onerror = posterFallback;
  $("#movie-poster").alt = m.title;
  $("#movie-meta").textContent = [
    m.year,
    m.kind === "show"
      ? (m.seasons || 0) + t(" säsonger · ") + (m.episodes || 0) + t(" avsnitt")
      : m.minutes
        ? m.minutes + " min"
        : null,
    ...m.genres.map(genreLabel),
  ]
    .filter(Boolean)
    .join(" · ");
  const rating = $("#movie-rating");
  rating.replaceChildren();
  if (imdb(m) !== null) {
    rating.append(el("strong", "", `IMDb ${uiRating(imdb(m))} / 10`));
    if (m.imdbVotes) rating.append(el("span", "movie-rating-votes", " " + Number(m.imdbVotes).toLocaleString(uiLocale()) + t(" röster")));
  } else {
    rating.textContent = t("IMDb-betyg saknas");
  }
  $("#movie-rating").title = "IMDb";
  if (/^tt\d+$/.test(m.imdbId || "")) rating.href = "https://www.imdb.com/title/" + m.imdbId + "/";
  else rating.removeAttribute("href");
  $("#movie-plot").textContent =
    m.summary || t("Handling saknas i Plex och den anslutna filmkällan.");
  $("#movie-plex").href =
    `https://app.plex.tv/desktop/#!/server/${encodeURIComponent(user.machine)}/details?key=${encodeURIComponent("/library/metadata/" + m.id)}`;
  $("#movie-plex").dataset.webHref = $("#movie-plex").href;
  if (isIOS()) {
    $("#movie-plex").href = `plex://libraries/${encodeURIComponent(user.machine)}/unmatched/${encodeURIComponent("/library/metadata/" + m.id)}`;
    $("#movie-plex").target = "_self";
  }
  const direct = /^https:\/\/www\.youtube\.com\/watch\?v=[\w-]{11}$/.test(
    m.trailerUrl || "",
  );
  $("#movie-trailer").href = direct
    ? m.trailerUrl
    : "https://www.youtube.com/results?search_query=" +
      encodeURIComponent(
        [m.originalTitle || m.title, m.year, "official trailer"]
          .filter(Boolean)
          .join(" "),
      );
  const trailerLabel = direct ? t("Se trailer ↗") : t("Sök trailer ↗");
  $("#movie-trailer").setAttribute("aria-label", trailerLabel);
  $("#movie-trailer").title = trailerLabel;
  $("#movie-imdb").hidden = !/^tt\d+$/.test(m.imdbId || "");
  if (!$("#movie-imdb").hidden)
    $("#movie-imdb").href = "https://www.imdb.com/title/" + m.imdbId + "/";
  if (!$("#movie-dialog").open) $("#movie-dialog").showModal();
  $("#movie-dialog").scrollTop = 0;
  $("#close-movie").focus({ preventScroll: true });
  if (!m.watchlistOnly) {
    loadMovieDetails(m, epoch);
    loadWatchlist(m, epoch);
  }
}
$("#close-movie").onclick = () => $("#movie-dialog").close();
$("#movie-dialog").addEventListener("click", (e) => {
  if (e.target === $("#movie-dialog")) {
    const r = e.target.getBoundingClientRect();
    if (
      e.clientX < r.left ||
      e.clientX > r.right ||
      e.clientY < r.top ||
      e.clientY > r.bottom
    )
      e.target.close();
  }
});
$("#login").addEventListener("click", async () => {
  const win = window.open("about:blank", "filmkvall-plex");
  $("#login").disabled = true;
  try {
    const d = await api("/api/login", {});
    if (win) win.location = d.url;
    $("#authlink").href = d.url;
    $("#authlink").hidden = false;
    tell(
      t("Logga in hos Plex. Den här sidan öppnas automatiskt när du är klar."),
      true,
    );
    const until = Date.now() + 600000;
    clearInterval(timer);
    let busy = false;
    timer = setInterval(async () => {
      if (busy) return;
      if (Date.now() > until) {
        clearInterval(timer);
        $("#login").disabled = false;
        tell(t("Inloggningen gick ut. Försök igen."));
        return;
      }
      busy = true;
      try {
        const d = await api("/api/login/poll", {});
        if (d.ready) {
          clearInterval(timer);
          if (win) win.close();
          $("#status").hidden = true;
          $("#authlink").hidden = true;
          $("#login").disabled = false;
          await load();
        }
      } catch (e) {
        clearInterval(timer);
        $("#login").disabled = false;
        tell(e.message);
      } finally {
        busy = false;
      }
    }, 2000);
  } catch (e) {
    if (win) win.close();
    $("#login").disabled = false;
    tell(e.message);
  }
});
$("#logout").addEventListener("click", async () => {
  try {
    await api("/api/logout", {});
    location.reload();
  } catch (e) {
    tell(e.message);
  }
});
$("#filters").addEventListener("submit", (e) => {
  e.preventDefault();
  updateSelection();
});
for (const id of ["genre", "seen", "duration", "imdb-min", "imdb-max"])
  $("#" + id).addEventListener("change", updateSelection);
$("#shuffle").addEventListener("click", () => choose(true));
$("#more").addEventListener("click", () => {
  limit += 32;
  render(true);
});
$("#refresh").addEventListener("click", () =>
  load(true)
    .then(() => tell(t("Biblioteket är uppdaterat.")))
    .catch((e) => tell(e.message)),
);
load().catch((e) => {
  if (!user && /Logga in|[Ss]ign in/.test(e.message)) return;
  tell(e.message);
});
let view = "home",
  listMode = "all",
  hideWatched = false,
  savedKeys = {},
  mode = "search",
  modeResults = {},
  modeEpoch = 0;
let searchTimer;
$("#query").addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    if (mode === "search") choose();
  }, 180);
});
function watchedControl() {
  const b = $("#toggle-watched");
  b.textContent = hideWatched ? t("Visa sedda också") : t("Dölj sedda");
  b.setAttribute("aria-pressed", String(hideWatched));
}
$("#toggle-watched").onclick = () => {
  hideWatched = !hideWatched;
  $("#seen").value = hideWatched ? "unseen" : "all";
  try {
    localStorage.setItem(
      "filmtime-hide-watched-" + user.id,
      String(hideWatched),
    );
  } catch {}
  watchedControl();
  updateSelection();
};
$("#seen").addEventListener("change", () => {
  hideWatched = $("#seen").value === "unseen";
  try {
    localStorage.setItem(
      "filmtime-hide-watched-" + user.id,
      String(hideWatched),
    );
  } catch {}
  watchedControl();
});
function navigate(next) {
  if(view==='admin' && adminDirty.size){
    if(next==='admin')return;
    if(!confirm(adminText('Discard unsaved settings?','Vill du lämna utan att spara inställningarna?')))return;
    adminDirty.clear();
  }
  closeSettings();
  view = ["admin", "series", "watchlist"].includes(next) ? next : "home";
  if (["home", "series"].includes(view)) switchCatalog(view === "series" ? "show" : "movie");
  document.body.dataset.page = view;
  document.querySelectorAll("[data-view]").forEach((b) => {
    b.classList.toggle("active", b.dataset.view === view);
    if (b.dataset.view === view) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  });
  $("#admin-panel").hidden = view !== "admin";
  $("#library").hidden = ["admin", "watchlist"].includes(view);
  $("#watchlist-panel").hidden = view !== "watchlist";
  if (view === "watchlist") loadWatchlistPage();
  if (view === "admin") { loadAdmin().catch((e) => tell(e.message)); loadConnections().catch((e) => tell(e.message)); loadSystemSettings().catch((e) => tell(e.message)); }
}
document
  .querySelectorAll("[data-view]")
  .forEach((b) => (b.onclick = () => navigate(b.dataset.view)));
// PERSONAL_RANKING_START: pure ranking also used by the regression suite.
function personalPicks(rows, preferences, recent, now = Date.now(), random = Math.random, count = 32) {
  const tastes = {};
  // Explicit feedback is stronger than watch history; watching is not a like.
  for (const m of rows) {
    const sentiment = preferences[m.id]?.sentiment;
    const weight = sentiment === "like" ? 4 : sentiment === "dislike" ? -2 : m.watched ? 0.15 : 0;
    for (const g of m.genres || []) tastes[g] = (tastes[g] || 0) + weight / Math.max(1,m.genres.length);
  }
  const pool = rows.filter(m => !m.watched && !preferences[m.id]?.hidden && (preferences[m.id]?.snoozedUntil || 0) <= now)
    .map(m => ({m, jitter:random(), at:preferences[m.id]?.at || 0,
      recent:recent.has(m.id) || now - (preferences[m.id]?.at || 0) < 86400000,
      taste:(m.genres || []).reduce((n,g) => n + Math.max(-3,Math.min(6,tastes[g] || 0)),0)}));
  const picked = [], genres = {};
  while (pool.length && picked.length < count) {
    const lane = picked.length % 4;
    pool.sort((a,b) => {
      if (a.recent !== b.recent) return Number(a.recent)-Number(b.recent);
      // Once all fresh titles are exhausted, oldest exposure wins.
      if (a.recent && a.at !== b.at) return a.at-b.at;
      const score = x => {
        const rating = Number(x.m.imdbRating || 5);
        const diversity = (x.m.genres || []).reduce((n,g) => n+(genres[g] || 0),0)*0.45;
        if (lane === 3) return rating + (x.m.imdbVotes > 0 && x.m.imdbVotes < 50000 ? 3 : 0) + x.jitter-diversity;
        if (lane === 2) return 4*x.jitter + rating/3 - Math.max(0,x.taste)/3-diversity;
        return x.taste + rating/2 + x.jitter-diversity;
      };
      return score(b)-score(a) || String(a.m.id).localeCompare(String(b.m.id));
    });
    const {m} = pool.shift(); picked.push(m);
    for (const g of m.genres || []) genres[g] = (genres[g] || 0)+1;
  }
  return picked;
}
// PERSONAL_RANKING_END
function personal() {
  if (!catalogReady) { selection = []; render(); return; }
  listMode = "personal";
  const seen = personalHistory[mediaKind] || (personalHistory[mediaKind] = new Set());
  selection = personalPicks(movies, feedback(), seen);
  const suggestedIds = selection.map(m => m.id);
  suggestedIds.forEach(id => seen.add(id));
  savePreferences(data => {
    for (const id of suggestedIds) data[id] = { ...data[id], at: Date.now() };
    // Bound passive exposure history while retaining deliberate user choices.
    const passive = Object.keys(data).filter(id => !data[id].hidden && !data[id].sentiment && !data[id].snoozedUntil)
      .sort((a,b) => (data[b].at || 0)-(data[a].at || 0));
    for (const id of passive.slice(Math.max(0,4900-(Object.keys(data).length-passive.length)))) delete data[id];
    return data;
  }).catch(e => tell(e.message));
  limit = 32;
  $("#result-title").textContent = t("Förslag för dig");
  $("#result-info").textContent = "";
  render();
}
function updateSelection() {
  if (mode === "personal") personal();
  else if (mode === "search") choose();
  else showModeResults();
}
function showModeResults() {
  const saved = modeResults[mode];
  selection = saved ? saved.movies : [];
  limit = 32;
  $("#result-title").textContent = t("Förslag");
  $("#result-info").textContent = saved ? saved.reason : "";
  render();
}
function setMode(next) {
  mode = next;
  modeEpoch++;
  document.querySelectorAll("[data-mode]").forEach((b) => {
    const active = b.dataset.mode === mode;
    b.setAttribute("aria-selected", String(active));
    b.tabIndex = active ? 0 : -1;
  });
  $("#search-panel").hidden = mode !== "search";
  $("#personal-panel").hidden = mode !== "personal";
  const ai = mode === "chat" || mode === "quiz";
  $("#ai-panel").hidden = !ai;
  $("#chat-form").hidden = mode !== "chat";
  $("#quiz-form").hidden = mode !== "quiz";
  $("#shuffle").hidden = mode !== "search";
  $("#browse-all").hidden = mode !== "search";
  if (ai) {
    $("#ai-panel").setAttribute(
      "aria-labelledby",
      mode === "quiz" ? "open-quiz" : "open-chat",
    );
    $("#ai-title").textContent =
      mode === "quiz"
        ? t("Din ") + (mediaKind === "show" ? t("serieguide") : t("filmguide"))
        : mediaKind === "show"
          ? t("Hitta en serie med AI")
          : t("Hitta en film med AI");
    $("#ai-note").textContent = mode === "quiz" || user.aiReady
      ? ""
      : t("Anslut AI under Admin för att börja.");
  }
  updateSelection();
}
document.querySelectorAll("[data-mode]").forEach((b) => {
  b.onclick = () => setMode(b.dataset.mode);
  b.addEventListener("keydown", (e) => {
    const tabs = [...document.querySelectorAll("[data-mode]")];
    let i = tabs.indexOf(b);
    if (e.key === "ArrowRight") i = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft") i = (i + tabs.length - 1) % tabs.length;
    else if (e.key === "Home") i = 0;
    else if (e.key === "End") i = tabs.length - 1;
    else return;
    e.preventDefault();
    tabs[i].focus();
    setMode(tabs[i].dataset.mode);
  });
});
async function askAI(form, prompt, answers = [], constraints = {}) {
  if (aiAbort) {
    $("#ai-note").textContent = t("En sökning pågår. Avbryt den innan du startar en ny.");
    return;
  }
  const button = form.querySelector("button[type=submit]"),
    requestedMode = mode,
    requestedKind = mediaKind;
  button.disabled = true;
  $("#other-picks").disabled = true;
  $("#ai-note").textContent = t("Din AI söker i biblioteket…");
  try {
    aiAbort = new AbortController();
    $("#cancel-ai").hidden = false;
    const d = await recommendInBackground(
      {
        prompt,
        answers,
        kind: mediaKind,
        language: uiLanguage,
        ...constraints,
      },
      aiAbort.signal,
      (seconds) => {
        if (mode === requestedMode && requestedKind === mediaKind)
          $("#ai-note").textContent = seconds < 20
            ? t("Din AI söker i biblioteket…")
            : t("AI:n arbetar fortfarande · {0} s. Lokala modeller kan behöva några minuter.", seconds);
      },
    );
    if (requestedKind !== mediaKind) return;
    modeResults[requestedMode] = d;
    if (mode !== requestedMode) return;
    if (requestedMode === "chat") {
      lastPrompt = constraints.previous_prompt
        ? constraints.previous_prompt + "; " + prompt
        : prompt;
      lastPrompt = lastPrompt.slice(-4000);
      $("#refine-field").hidden = false;
      $("#other-picks").hidden = !d.movies.length;
    }
    listMode = "ai";
    showModeResults();
    $("#ai-note").textContent = d.movies.length
      ? t("Klart.")
      : t("Inga filmer matchar dina svar.");
  } catch (e) {
    if (mode === requestedMode && requestedKind === mediaKind)
      $("#ai-note").textContent = e.message;
  } finally {
    button.disabled = false;
    $("#other-picks").disabled = false;
    $("#cancel-ai").hidden = true;
    aiAbort = null;
  }
}
$("#chat-form").onsubmit = (e) => {
  e.preventDefault();
  askAI(e.currentTarget, $("#ai-prompt").value, [], {
    previous_prompt: $("#refine-search").checked ? lastPrompt : "",
  });
};
async function runGuide(form, prompt, answers, constraints) {
  const epoch = sessionEpoch, kind = mediaKind, request = ++guideGeneration;
  const button = form.querySelector("button[type=submit]");
  button.disabled = true;
  $("#ai-note").textContent = t("Väljer från biblioteket…");
  try {
    const d = await api("/api/guide", {prompt, answers, kind, language:uiLanguage, ...constraints});
    if (epoch !== sessionEpoch || kind !== mediaKind || request !== guideGeneration) return;
    modeResults.quiz = d;
    if (mode === "quiz") { showModeResults(); $("#ai-note").textContent = d.movies.length ? "" : t("Inga filmer matchar dina svar."); }
  } catch(e) { if (epoch === sessionEpoch && mode === "quiz" && kind === mediaKind) $("#ai-note").textContent = e.message; }
  finally { if (request === guideGeneration) button.disabled = false; }
}
let guideGeneration = 0;
$("#quiz-form").onsubmit = (e) => {
  e.preventDefault();
  if (
    $("#q-year").value &&
    $("#q-year-to").value &&
    Number($("#q-year").value) > Number($("#q-year-to").value)
  ) {
    $("#ai-note").textContent = t(
      "Från-år måste vara före eller samma som till-år.",
    );
    return;
  }
  runGuide(
    e.currentTarget,
    t("Välj ") +
      (mediaKind === "show" ? t("TV-serier") : t("filmer")) +
      t(" utifrån mina svar."),
    [
      t("Känsla: ") + $("#q-mood").value,
      t("Genre: ") + $("#q-genre").value,
      t("Sett: ") + $("#q-seen").value,
      t("År: ") +
        ($("#q-year").value || t("Alla")) +
        t(" till ") +
        ($("#q-year-to").value || t("Alla")),
    ],
    {
      guide: { genre: $("#q-genre").selectedIndex, mood: $("#q-mood").selectedIndex },
      watched: [false, true, null][$("#q-seen").selectedIndex],
      min_year: $("#q-year").value ? Number($("#q-year").value) : null,
      max_year: $("#q-year-to").value ? Number($("#q-year-to").value) : null,
      count: Number($("#q-count").value),
    },
  );
};
let aiOrderSwapped = false;
function renderAISettings(d) {
  const c = d.settings;
  $("#ai-provider").value = c.provider;
  $("#ai-endpoint").value = c.endpoint;
  $("#ai-model").value = c.model;
  $("#ai-context").value = c.context_tokens || 64000;
  const secondary = c.secondary || {};
  $("#secondary-provider").value = secondary.provider || "";
  $("#secondary-endpoint").value = secondary.endpoint || "";
  $("#secondary-model").value = secondary.model || "";
  $("#secondary-context").value = secondary.context_tokens || 8192;
  $("#ai-fallback").checked = !!c.fallback;
  $("#secondary-key").value = "";
  $("#secondary-clear").checked = false;
  savedKeys = d.keys || {};
  secondaryFields();
  $("#ai-key").value = "";
  $("#clear-key").checked = false;
  providerFields();
  $("#require-approval").checked = c.approval;
  aiOrderSwapped = !!c.key_slots_swapped;
  $("#ai-move-down").disabled = $("#ai-move-up").disabled = !secondary.provider || !secondary.model || !c.model;
}
async function loadAdmin() {
  const d = await api("/api/admin");
  renderAISettings(d);
  const c = d.settings;
  $("#allowed-emails").value = (c.allowed_emails || []).join("\n");
  $("#user-list").replaceChildren();
  for (const [id, u] of Object.entries(c.users)) {
    const row = el("div", "user-row");
    row.append(
      el("span", "", u.name),
      el(
        "span",
        "fine",
        u.admin
          ? t("Administratör")
          : c.email_only
            ? u.blocked
              ? t("Spärrad")
              : (c.allowed_emails || []).includes((c.emails || {})[id])
                ? t("Tillåten e-post")
                : t("Ej tillåten e-post")
            : u.allowed
              ? t("Godkänd")
              : u.blocked
                ? t("Spärrad")
                : c.approval
                  ? t("Väntar på godkännande")
                  : t("Tillåten via Plex"),
      ),
    );
    if (
      !u.admin &&
      (!c.email_only ||
        u.blocked ||
        (c.allowed_emails || []).includes((c.emails || {})[id]))
    ) {
      const permitted = c.email_only
        ? !u.blocked
        : u.allowed || (!c.approval && !u.blocked);
      const button = el(
        "button",
        "quiet",
        permitted
          ? t("Spärra")
          : c.email_only
            ? t("Återställ spärr")
            : t("Godkänn"),
      );
      button.onclick = async () => {
        button.disabled = true;
        try {
          await api("/api/admin/users/" + encodeURIComponent(id), {
            watched: !permitted,
          });
          await loadAdmin();
        } catch (e) {
          tell(e.message);
          button.disabled = false;
        }
      };
      row.append(button);
    }
    $("#user-list").append(row);
  }
  if (!Object.keys(c.users).length)
    $("#user-list").textContent = t("Inga användare registrerade ännu.");
  $("#cache-list").replaceChildren();
  for (const c of d.caches)
    $("#cache-list").append(
      el(
        "p",
        "",
        t(
          "{0}: {1} titlar · synkad {2}",
          c.name,
          c.count.toLocaleString(uiLocale()),
          new Date(c.updated * 1000).toLocaleString(uiLocale()),
        ),
      ),
    );
  if (!d.caches.length)
    $("#cache-list").textContent = t(
      "Ingen cache ännu. Synka ditt bibliotek för att komma igång.",
    );
  renderHistory(d.history);
  renderLibraries(d.libraries);
  loadDiagnostics();
}
function providerFields() {
  const provider = $("#ai-provider").value,
    cloud = ["claude", "openai-cloud"].includes(provider);
  $("#endpoint-field").hidden = cloud;
  $("#key-field").hidden = !cloud;
  $("#clear-key-field").hidden = !cloud;
  $("#key-status").textContent = savedKeys[provider]
    ? t("Nyckel sparad.")
    : t("Ingen nyckel sparad.");
  $("#provider-note").textContent = cloud
    ? t(
        "Filmurval och sedd-status skickas till vald tjänst. API-kostnader kan tillkomma.",
      )
    : provider === "hermes"
      ? t("Anslut Hermes via ett lokalt OpenAI-kompatibelt API, exempelvis http://hermes:8000/v1. Välj modell efter anslutningstestet. Hermes i Ollama använder valet Ollama.")
      : t("Ange lokal serveradress. OpenAI-kompatibla API:er använder /v1.");
}
$("#ai-provider").onchange = () => {
  $("#ai-key").value = "";
  $("#clear-key").checked = false;
  $("#ai-model").value = "";
  $("#model-list").replaceChildren();
  if ($("#ai-provider").value === "ollama") {
    $("#ai-endpoint").value = "http://ollama:11434";
    $("#ai-model").value = "filmtime-qwen3.5:4b";
    $("#ai-context").value = 8192;
  }
  if ($("#ai-provider").value === "hermes") {
    $("#ai-endpoint").value = "";
    $("#ai-endpoint").placeholder = "http://hermes:8000/v1";
  }
  providerFields();
};
function renderHistory(h) {
  h = h || {};
  $("#history-status").textContent =
    h.error ||
    (!h.configured
      ? t("Tautulli är inte anslutet.")
      : h.updated
        ? t(
            "Senast synkad {0} · {1} filmvisningar",
            new Date(h.updated * 1000).toLocaleString(uiLocale()),
            h.events || 0,
          )
        : t("Första synkningen pågår…"));
  $("#history-list").replaceChildren();
  for (const u of h.accounts || []) {
    const row = el("div", "history-row");
    row.append(
      el("strong", "", u.name),
      el(
        "span",
        "",
        u.films
          ? t(
              "{0} filmer · {1} med avslutad visning · {2} senast påbörjade/spelande",
              u.films,
              u.completed,
              u.started,
            )
          : t("Ingen filmhistorik registrerad · status okänd"),
      ),
    );
    if (!u.active || u.archived)
      row.append(el("span", "fine", t("Inaktivt/tidigare konto")));
    if (!u.keepsHistory)
      row.append(el("span", "fine", t("Historik är avstängd i Tautulli")));
    $("#history-list").append(row);
  }
}
$("#history-sync").onclick = async () => {
  const b = $("#history-sync");
  b.disabled = true;
  try {
    renderHistory(await api("/api/admin/history-sync", {}));
    tell(t("Alla kontons tillgängliga historik är cachad."));
  } catch (e) {
    tell(e.message);
  } finally {
    b.disabled = false;
  }
};
async function saveAdmin() {
  const d = await api("/api/admin", {
    approval: $("#require-approval").checked,
    provider: $("#ai-provider").value,
    endpoint: $("#ai-endpoint").value.trim(),
    model: $("#ai-model").value.trim(),
    context_tokens: Number($("#ai-context").value),
    apiKey: $("#ai-key").value.trim(),
    clearKey: $("#clear-key").checked,
    fallback: $("#ai-fallback").checked,
    secondary: {
      provider: $("#secondary-provider").value,
      endpoint: $("#secondary-endpoint").value.trim(),
      model: $("#secondary-model").value.trim(),
      context_tokens: Number($("#secondary-context").value),
      apiKey: $("#secondary-key").value.trim(),
      clearKey: $("#secondary-clear").checked,
    },
  });
  savedKeys = d.keys || savedKeys;
  $("#secondary-key").value = "";
  $("#secondary-clear").checked = false;
  secondaryFields();
  $("#ai-key").value = "";
  $("#clear-key").checked = false;
  providerFields();
  user.aiReady = d.aiReady;
  user.aiProvider = $("#ai-provider").value;
  user.aiCloud = ["claude", "openai-cloud"].includes(user.aiProvider);
  adminDirty.delete("admin-form");
  $("#admin-note").textContent = t("Inställningarna är sparade.");
}
function updateSwapButtons() {
  const ready = $("#ai-model").value.trim() && $("#secondary-provider").value && $("#secondary-model").value.trim();
  $("#ai-move-down").disabled = $("#ai-move-up").disabled = !ready;
}
$("#admin-form").addEventListener("input", updateSwapButtons);
async function swapAIOrder() {
  const form = $("#admin-form");
  if (!form.reportValidity()) return;
  const states = [...form.elements].map(e => [e, e.disabled]);
  for (const [e] of states) e.disabled = true;
  let swapped = false;
  try {
    if (adminDirty.has("admin-form")) await saveAdmin();
    const d = await api("/api/admin/ai-order", {expectedSwapped: aiOrderSwapped});
    renderAISettings(d);
    $("#model-list").replaceChildren();
    $("#secondary-model-list").replaceChildren();
    user.aiReady = d.aiReady;
    user.aiProvider = d.settings.provider;
    user.aiCloud = ["claude", "openai-cloud"].includes(user.aiProvider);
    adminDirty.delete("admin-form");
    $("#admin-note").textContent = t("AI-ordningen är sparad.");
    swapped = true;
  } catch (e) {
    $("#admin-note").textContent = e.message;
  } finally {
    for (const [e, disabled] of states) e.disabled = disabled;
    if (swapped) $("#ai-move-down").disabled = $("#ai-move-up").disabled = false;
  }
}
$("#ai-move-down").onclick = swapAIOrder;
$("#ai-move-up").onclick = swapAIOrder;
$("#admin-form").onsubmit = (e) => {
  e.preventDefault();
  saveAdmin().catch((e) => ($("#admin-note").textContent = e.message));
};
$("#test-ai").onclick = async () => {
  const b = $("#test-ai");
  b.disabled = true;
  try {
    await saveAdmin();
    $("#admin-note").textContent = t("Testar anslutningen…");
    const d = await api("/api/admin/ai-test", {});
    $("#model-list").replaceChildren(
      ...d.models.map((m) => {
        const o = el("option");
        o.value = m;
        return o;
      }),
    );
    $("#admin-note").textContent = t(
      "Anslutningen fungerar. {0} modeller hittades. Välj modell och spara.",
      d.models.length,
    );
  } catch (e) {
    $("#admin-note").textContent = e.message;
  } finally {
    b.disabled = false;
  }
};
$("#admin-sync").onclick = async () => {
  const b = $("#admin-sync");
  b.disabled = true;
  try {
    const d = await api("/api/movies?refresh=1");
    catalogReady = true;
    catalog = d.movies;
    movies = catalog.filter((m) => (m.kind || "movie") === mediaKind);
    await loadAdmin();
    tell(t("Ditt bibliotek och din visningshistorik är synkade."));
  } catch (e) {
    tell(e.message);
  } finally {
    b.disabled = false;
  }
};

function renderLibraries(d) {
  d = d || {};
  $("#library-service-status").textContent =
    d.error ||
    (d.updated
      ? t("Alla nuvarande Plex-konton · synkade ") +
        new Date(d.updated * 1000).toLocaleString(uiLocale())
      : t("Alla kontons Plex-cache förbereds…"));
  $("#library-service-list").replaceChildren();
  for (const u of d.accounts || []) {
    const row = el("div", "history-row");
    row.append(
      el("strong", "", u.name),
      el(
        "span",
        "",
        u.error ||
          t(
            "{0} titlar · {1} sedda · {2} med sparad position",
            u.count,
            u.watched,
            u.inProgress,
          ),
      ),
    );
    $("#library-service-list").append(row);
  }
}
$("#library-service-sync").onclick = async () => {
  const b = $("#library-service-sync");
  b.disabled = true;
  try {
    renderLibraries(await api("/api/admin/library-sync", {}));
    tell(t("Plex-status för serverkontona är synkad."));
  } catch (e) {
    tell(e.message);
  } finally {
    b.disabled = false;
  }
};

$("#email-form").onsubmit = async (e) => {
  e.preventDefault();
  const button = e.currentTarget.querySelector("button");
  button.disabled = true;
  try {
    await api("/api/admin/emails", {
      addresses: $("#allowed-emails")
        .value.split(/[\n,;]+/)
        .map((x) => x.trim())
        .filter(Boolean),
    });
    adminDirty.delete("email-form");
    $("#email-note").textContent = t("Sparat.");
  } catch (e) {
    $("#email-note").textContent = e.message;
  } finally {
    button.disabled = false;
  }
};
if ("serviceWorker" in navigator && window.isSecureContext)
  navigator.serviceWorker.register("/sw.js").catch(() => {});

function switchCatalog(kind) {
  if (mediaKind !== kind) {
    mediaKind = kind;
    showAll = false;
    $("#browse-all").textContent = t("Visa alla");
    modeResults = {};
    lastPrompt = "";
    $("#refine-field").hidden = true;
    $("#refine-search").checked = false;
    $("#other-picks").hidden = true;
    modeEpoch++;
    $("#query").value = "";
    $("#imdb-min").value = "";
    $("#imdb-max").value = "";
    $("#duration").value = "0";
    $("#ai-prompt").value = "";
  }
  movies = catalog.filter((m) => (m.kind || "movie") === kind);
  $("#genre").replaceChildren(el("option", "", t("Alla genrer")));
  $("#genre").firstChild.value = "";
  [...new Set(movies.flatMap((m) => m.genres))].sort().forEach((g) => {
    const o = el("option", "", genreLabel(g));
    o.value = g;
    $("#genre").append(o);
  });
  const tv = kind === "show";
  $("#q-seen").options[0].textContent = tv
    ? t("En serie jag inte har sett")
    : t("En film jag inte har sett");
  $("#q-seen").options[1].textContent = tv
    ? t("En serie jag gärna ser igen")
    : t("En film jag gärna ser igen");
  $("#filters .search-label").textContent = tv ? t("Sök serie") : t("Sök film");
  $("#ai-prompt").placeholder = tv
    ? t(
        "En spännande serie med oväntade vändningar. Gärna något jag inte sett.",
      )
    : t(
        "En smart, spännande film med oväntade vändningar. Gärna något jag inte sett.",
      );
  $("#q-genre").lastElementChild.textContent = tv
    ? t("Familjeserie")
    : t("Familjefilm");
  $("#open-search").textContent = tv ? t("Sök serier") : t("Sök filmer");
  $("#open-quiz").textContent = tv ? t("Serieguide") : t("Filmguide");
  $("#chat-form button").textContent = t("Visa förslag");
  $("#quiz-form button").textContent = t("Visa förslag");
  $("#q-genre-label").textContent = tv
    ? t("2. Vilken sorts serie lockar?")
    : t("2. Vilken sorts film lockar?");
  $("#duration").closest("label").hidden = tv;
  $("#seen option[value=all]").textContent = tv
    ? t("Alla serier")
    : t("Alla filmer");
  setMode("search");
}
// Disable page zoom while keeping ordinary scrolling and form focus on mobile.
for (const type of ["gesturestart", "gesturechange", "gestureend"])
  document.addEventListener(type, (e) => e.preventDefault(), {
    passive: false,
  });
document.addEventListener(
  "touchmove",
  (e) => {
    if (e.touches.length > 1) e.preventDefault();
  },
  { passive: false },
);

$("#other-picks").onclick = () =>
  askAI($("#chat-form"), lastPrompt, [], {
    exclude: (modeResults.chat?.movies || []).map((m) => m.id),
  });

function warmCovers() {
  for (const m of selection.slice(4, 12)) {
    const img = new Image();
    img.decoding = "async";
    img.src =
      "/api/poster/" +
      encodeURIComponent(m.id) +
      "?v=" +
      encodeURIComponent(m.posterVersion || "1");
  }
}

$("#browse-all").onclick = () => {
  showAll = !showAll;
  $("#browse-all").textContent = showAll
    ? t("Populärt just nu")
    : t("Visa alla");
  choose();
};

function closeSettings(restore = false) {
  $("#settings-menu").hidden = true;
  $("#settings-toggle").setAttribute("aria-expanded", "false");
  if (restore) $("#settings-toggle").focus();
}
$("#settings-toggle").onclick = () => {
  const open = $("#settings-menu").hidden;
  $("#settings-menu").hidden = !open;
  $("#settings-toggle").setAttribute("aria-expanded", String(open));
  if (open) $("#settings-menu button:not([hidden])").focus();
};
document.addEventListener("click", (e) => {
  if (!$("#account").contains(e.target)) closeSettings();
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !$("#settings-menu").hidden) {
    e.preventDefault();
    closeSettings(true);
  }
});
document.addEventListener("focusin", (e) => {
  if (!$("#account").contains(e.target)) closeSettings();
});

$("#description-language").onchange = async () => {
  const select = $("#description-language");
  if (adminDirty.size) {
    select.value = descriptionLanguage;
    tell(t("Spara eller avbryt dina adminändringar innan du byter språk."));
    return;
  }
  select.disabled = true;
  try {
    const d = await api("/api/description-language", {
      language: select.value,
    });
    saveUpdateDraft();
    reloadLanguage(d.language);
  } catch (e) {
    select.value = descriptionLanguage;
    tell(e.message);
    select.disabled = false;
  }
};

$("#movie-dialog").addEventListener("close", () => {
  popupEpoch++;
  activeMovie = null;
  $("#movie-video").replaceChildren();
});
function embedTrailer(m, d) {
  const box = $("#movie-video");
  box.replaceChildren();
  let youtube = (m.trailerUrl || "").match(
    /[?&]v=([a-zA-Z0-9_-]{11})(?:$|&)/,
  )?.[1];
  const related = (d.videos || []).find(
    (v) =>
      v.site === "YouTube" &&
      v.type === "Trailer" &&
      /^[a-zA-Z0-9_-]{11}$/.test(v.key),
  );
  if (related) youtube = related.key;
  const poster =
    "/api/poster/" +
    encodeURIComponent(m.id) +
    "?v=" +
    encodeURIComponent(m.posterVersion || "1");
  const fallback = () => {
    box.replaceChildren();
    if (youtube) {
      const frame = el("iframe");
      frame.src =
        "https://www.youtube-nocookie.com/embed/" + youtube + "?autoplay=1";
      frame.title = "Trailer – " + m.title;
      frame.allow = "autoplay; fullscreen; encrypted-media; picture-in-picture";
      frame.allowFullscreen = true;
      frame.referrerPolicy = "strict-origin-when-cross-origin";
      box.append(frame);
      box.hidden = false;
      frame.focus();
    } else {
      box.hidden = false;
      box.append(el("p", "fine", t("Ingen spelbar trailer tillgänglig.")));
    }
  };
  box.hidden = !d.plexTrailer && !youtube;
  if (box.hidden) return;
  const preview = el("button", "trailer-preview");
  preview.type = "button";
  preview.setAttribute("aria-label", t("Spela trailer för ") + m.title);
  const img = el("img");
  img.src = poster;
  img.alt = "";
  img.decoding = "async";
  img.onerror = () => {
    img.onerror = null;
    img.src = "/app-icon.png?v=popcorn-1";
  };
  const play = el("span", "trailer-play", "▶");
  play.setAttribute("aria-hidden", "true");
  preview.append(img, play, el("span", "trailer-label", t("Spela trailer")));
  box.append(preview);
  preview.onclick = () => {
    box.replaceChildren();
    if (d.plexTrailer) {
      const video = el("video", "trailer-player");
      video.controls = true;
      video.playsInline = true;
      video.preload = "none";
      video.poster = poster;
      video.src = "/api/trailer/" + encodeURIComponent(m.id);
      video.setAttribute("aria-label", "Trailer – " + m.title);
      video.tabIndex = 0;
      video.onplaying = () => video.classList.add("started");
      video.onerror = () => {
        if (video.isConnected && activeMovie?.id === m.id) fallback();
      };
      box.append(video);
      video.focus();
      video.play().catch(() => {});
    } else fallback();
  };
}
function showCollection(m, d) {
  const ids = new Set(d.collectionIds || []);
  const related = catalog
    .filter(
      (x) => (x.kind || "movie") === (m.kind || "movie") && ids.has(x.tmdbId),
    )
    .sort(
      (a, b) => (a.year || 0) - (b.year || 0) || a.title.localeCompare(b.title),
    );
  const box = $("#movie-collection");
  box.hidden = related.length < 2;
  if (box.hidden) return;
  $("#collection-title").textContent = d.collectionName || t("I samma samling");
  $("#collection-cards").replaceChildren();
  for (const x of related) {
    const b = movieCard(x);
    b.classList.add("collection-card");
    if (x.id === m.id) b.setAttribute("aria-current", "true");
    $("#collection-cards").append(b);
  }
}
async function loadMovieDetails(m, epoch) {
  $("#movie-plot").textContent =
    descriptionPlots[descriptionLanguage]?.[m.id] ||
    m.summary ||
    t("Handling saknas.");
  try {
    const d = await cachedRead(
      "/api/details/" +
        encodeURIComponent(m.id) +
        "?language=" +
        descriptionLanguage,
      300000,
    );
    if (epoch !== popupEpoch || !$("#movie-dialog").open) return;
    $("#movie-plot").textContent =
      d.summary || m.summary || t("Handling saknas.");
    if (!d.translated)
      $("#movie-plot").append(
        el(
          "small",
          "translation-note",
          t("Vald språkversion saknas – originaltext visas."),
        ),
      );
    embedTrailer(m, d);
    showCollection(m, d);
  } catch (e) {
    if (epoch !== popupEpoch) return;
    $("#movie-plot").textContent = m.summary || t("Handling saknas.");
    $("#movie-plot").append(
      el("small", "translation-note", t("Språkversionen kunde inte hämtas.")),
    );
    embedTrailer(m, {});
    showCollection(m, {});
  }
}

function movieCard(m, index = 9, append = false) {
  const card = el("div", "card");
  card.tabIndex = 0;
  card.setAttribute("role", "button");
  card.onkeydown = e => { if (e.target === card && ["Enter", " "].includes(e.key)) { e.preventDefault(); openMovie(m); } };
  card.setAttribute("aria-label", t("Visa information om ") + m.title);
  card.addEventListener("click", () => openMovie(m));
  const poster = el("span", "poster");
  const img = el("img");
  img.src = posterUrl(m);
  img.referrerPolicy = "no-referrer";
  img.onerror = posterFallback;
  img.alt = "";
  img.loading = index < 4 && !append ? "eager" : "lazy";
  img.decoding = "async";
  if (index < 4 && !append) img.fetchPriority = "high";
  poster.append(
    img,
    el(
      "span",
      "badge",
      m.watched ? t("Sedd") : m.progress ? t("Påbörjad") : t("Osedd"),
    ),
  );
  const ratingBadge = el(/^tt\d+$/.test(m.imdbId || "") ? "a" : "span", "imdb-rating poster-rating", imdb(m) !== null ? "IMDb " + uiRating(imdb(m)) : "IMDb —");
  if (ratingBadge.tagName === "A") {
    ratingBadge.href = "https://www.imdb.com/title/" + m.imdbId + "/";
    ratingBadge.target = "_blank"; ratingBadge.rel = "noopener noreferrer";
    ratingBadge.onclick = e => e.stopPropagation();
  }
  poster.append(ratingBadge);
  const title = el("h3", "", m.title);
  title.title = m.title;
  const facts = [
    m.year,
    m.kind === "show"
      ? (m.seasons || 0) + t(" säsonger · ") + (m.episodes || 0) + t(" avsnitt")
      : m.minutes ? m.minutes + " min" : null,
  ].filter(Boolean).join(" · ");
  const genres = m.genres.slice(0, 2).map(genreLabel).join(" · ");
  const meta = el("div", "meta");
  const factsRow = el("span", "meta-facts", facts);
  const genresRow = el("span", "meta-genres", genres);
  factsRow.title = facts;
  genresRow.title = genres;
  meta.append(factsRow, genresRow);
  card.append(poster, title, meta);
  return card;
}

async function loadDescriptions() {
  const account = user?.id,
    lang = descriptionLanguage;
  try {
    const d = await api("/api/descriptions?language=" + lang);
    if (user?.id === account) {
      descriptionPlots[lang] = d.plots || {};
      searchText = new WeakMap();
      if (mode === "search" && $("#query").value.trim()) choose();
    }
  } catch {}
}

function watchlistButton(added) {
  $("#movie-watchlist").disabled = false;
  $("#movie-watchlist").textContent = added
    ? t("Flytta överst i min Watchlist")
    : t("Lägg till i min Watchlist");
}
async function loadWatchlist(m, epoch) {
  const revision = watchlistRevision;
  try {
    const d = await cachedRead(
      "/api/watchlist/" + encodeURIComponent(m.id),
      30000,
    );
    if (
      epoch === popupEpoch &&
      revision === watchlistRevision &&
      $("#movie-dialog").open &&
      !watchlistBusy
    )
      watchlistButton(d.added);
  } catch {}
}
let watchlistBusy = false,
  watchlistRevision = 0;
$("#movie-watchlist").onclick = async () => {
  if (!activeMovie || watchlistBusy) return;
  const m = activeMovie,
    epoch = popupEpoch;
  readCache.delete("/api/watchlist/" + encodeURIComponent(m.id));
  pendingReads.delete("/api/watchlist/" + encodeURIComponent(m.id));
  watchlistBusy = true;
  watchlistRevision++;
  $("#movie-watchlist").disabled = true;
  $("#movie-watchlist").textContent = t("Lägger till…");
  try {
    const d = await api("/api/watchlist/" + encodeURIComponent(m.id), {});
    if (epoch === popupEpoch) watchlistButton(d.added);
    tell(
      m.title +
        (d.refreshed
          ? t(" har lagts till på nytt i din Plex-Watchlist.")
          : t(" finns i din Plex-Watchlist.")),
    );
  } catch (e) {
    if (epoch === popupEpoch) watchlistButton(false);
    tell(e.message);
  } finally {
    watchlistBusy = false;
  }
};

const loadedBuild = document.querySelector(
  'meta[name="filmtime-build"]',
)?.content;
let versionCheckBusy = false,
  versionReloading = false,
  adminDirty = new Set();
$("#admin-panel").addEventListener("input", (e) => {
  const f = e.target.closest("form");
  if (f) adminDirty.add(f.id);
});
function saveUpdateDraft() {
  try {
    const fields = {};
    for (const form of ["filters", "chat-form", "quiz-form"])
      for (const e of document.querySelectorAll(
        "#" + form + " input,#" + form + " textarea,#" + form + " select",
      ))
        if (e.id) fields[e.id] = { value: e.value, checked: e.checked };
    sessionStorage.setItem(
      "filmtime-update-draft",
      JSON.stringify({ account: user?.id, view, mode, fields }),
    );
  } catch {}
}
function restoreUpdateDraft() {
  try {
    const raw = sessionStorage.getItem("filmtime-update-draft");
    if (!raw) return;
    sessionStorage.removeItem("filmtime-update-draft");
    const d = JSON.parse(raw);
    if (d.account !== user?.id) return;
    navigate(d.view);
    for (const [id, v] of Object.entries(d.fields || {})) {
      const e = document.getElementById(id);
      if (e && e.closest("#filters,#chat-form,#quiz-form")) {
        e.value = v.value;
        if (e.type === "checkbox") e.checked = v.checked;
      }
    }
    setMode(d.mode);
  } catch {}
}
function canUpdate() {
  return (
    !document.hidden &&
    !watchlistBusy &&
    !$("#movie-dialog").open &&
    adminDirty.size === 0 &&
    !document.querySelector("#ai-panel button[type=submit]:disabled") &&
    !document.querySelector("#login:disabled") &&
    !document.activeElement?.matches("input,textarea,select")
  );
}
async function checkAppVersion() {
  if (
    versionCheckBusy ||
    versionReloading ||
    !loadedBuild ||
    loadedBuild.startsWith("__") ||
    !canUpdate()
  )
    return;
  versionCheckBusy = true;
  try {
    const r = await fetch("/api/version", { cache: "no-store" });
    if (!r.ok) return;
    const d = await r.json();
    if (d.sessionEnded) {
      resetSession();
      throw Error(d.error || t("Logga in igen."));
    }
    if (typeof d.build === "string" && d.build !== loadedBuild && canUpdate()) {
      versionReloading = true;
      saveUpdateDraft();
      location.reload();
    }
  } catch {
  } finally {
    versionCheckBusy = false;
  }
}
setInterval(checkAppVersion, 30000);
document.addEventListener("visibilitychange", checkAppVersion);
window.addEventListener("pageshow", checkAppVersion);
window.addEventListener("online", checkAppVersion);
$("#movie-dialog").addEventListener("close", checkAppVersion);
setTimeout(checkAppVersion, 2000);

function indexedText(m) {
  let text = searchText.get(m);
  if (text === undefined) {
    text = normalize(
      [
        m.title,
        m.originalTitle,
        m.summary,
        ...m.genres,
        ...m.genres.map(genreLabel),
        ...(m.cast || []),
        ...(m.directors || []),
        ...(m.writers || []),
        ...(m.keywords || []),
        descriptionPlots.sv?.[m.id] || "",
        descriptionPlots.en?.[m.id] || "",
      ].join(" "),
    );
    searchText.set(m, text);
  }
  return text;
}
async function cachedRead(path, ttl) {
  const account = user?.id;
  const hit = readCache.get(path);
  if (hit && hit.account === account && Date.now() - hit.at < ttl)
    return hit.data;
  const pending = pendingReads.get(path);
  if (pending && pending.account === account) return pending.promise;
  const entry = { account };
  entry.promise = api(path)
    .then((data) => {
      if (user?.id === account && pendingReads.get(path) === entry) {
        if (readCache.size >= 128)
          readCache.delete(readCache.keys().next().value);
        readCache.set(path, { account, at: Date.now(), data });
      }
      return data;
    })
    .finally(() => {
      if (pendingReads.get(path) === entry) pendingReads.delete(path);
    });
  pendingReads.set(path, entry);
  return entry.promise;
}

function posterUrl(m) {
  if (m.watchlistPoster) return m.watchlistPoster;
  return (
    "/api/poster/" +
    encodeURIComponent(m.id) +
    "?v=" +
    encodeURIComponent(m.posterVersion || "1")
  );
}
function posterFallback() {
  this.onerror = null;
  this.src = "/app-icon.png?v=popcorn-1";
}
const cancelAI = el("button", "quiet", t("Avbryt sökning"));
cancelAI.type = "button";
cancelAI.id = "cancel-ai";
cancelAI.hidden = true;
cancelAI.onclick = () => {
  api("/api/recommend/cancel", {}).catch(() => {});
  aiAbort?.abort();
};
$("#ai-panel").append(cancelAI);
function feedbackKey() {
  return "filmtime-feedback-" + user?.id;
}
let preferenceData = {}, preferenceRead = Promise.resolve();
function feedback() {
  return preferenceData;
}
let preferenceWrite = Promise.resolve();
function savePreferences(update) {
  const epoch = sessionEpoch;
  const job = preferenceWrite.catch(() => {}).then(async () => {
    await preferenceRead;
    if (epoch !== sessionEpoch) return;
    const data = typeof update === "function" ? update({ ...feedback() }) : update;
    const changes = {};
    for (const id of new Set([...Object.keys(feedback()), ...Object.keys(data)])) {
      if (JSON.stringify(data[id]) !== JSON.stringify(feedback()[id])) changes[id] = data[id] || null;
    }
    if (!Object.keys(changes).length) return;
    const result = await api("/api/preferences", {changes});
    if (epoch === sessionEpoch) preferenceData = result;
  });
  preferenceWrite = job;
  return job;
}
const dislike = el("button", "action-button", t("Inte intresserad"));
dislike.id = "movie-not-interested";
dislike.type = "button";
const feedbackOptions = el("div", "feedback-options");
feedbackOptions.hidden = true;
feedbackOptions.id = "movie-feedback-options";
feedbackOptions.setAttribute("role", "group");
feedbackOptions.setAttribute("aria-label", t("Inte intresserad"));
dislike.setAttribute("aria-controls", feedbackOptions.id);
dislike.setAttribute("aria-expanded", "false");
dislike.onclick = () => {
  const saved = feedback()[activeMovie?.id] || {};
  for (const button of feedbackOptions.querySelectorAll("button")) {
    const action = button.dataset.feedback;
    button.setAttribute("aria-pressed", String(action === "tonight" ? (saved.snoozedUntil || 0)>Date.now() : action !== "reset" && saved.sentiment === action));
  }
  feedbackOptions.hidden = !feedbackOptions.hidden;
  dislike.setAttribute("aria-expanded", String(!feedbackOptions.hidden));
};
for (const [action,label] of [["tonight","Inte ikväll"],["dislike","Ogillar"],["like","Mer som denna"],["reset","Återställ smakval"]]) {
  const button = el("button", "action-button", t(label)); button.type = "button"; button.dataset.feedback = action;
  button.onclick = async () => {
    if (!activeMovie) return;
    const id = activeMovie.id, epoch = sessionEpoch;
    button.disabled = true;
    try {
      await savePreferences(data => {
        const old = data[id] || {};
        data[id] = action === "reset" ? {at:old.at || 0} : {
          ...old, hidden:action === "dislike", sentiment:action === "tonight" ? old.sentiment || "" : action,
          snoozedUntil:action === "tonight" ? Date.now()+86400000 : 0
        };
        return data;
      });
      if (epoch !== sessionEpoch) return;
      feedbackOptions.hidden = true; dislike.setAttribute("aria-expanded", "false");
      if (mode === "personal") personal();
      tell(t("Sparat på ditt konto."));
    } catch(e) { tell(e.message); } finally { button.disabled = false; }
  };
  feedbackOptions.append(button);
}
const moviePreferences = el("div", "movie-preferences");
$("#movie-watchlist").before(moviePreferences);
moviePreferences.append(dislike, $("#movie-watchlist"));
moviePreferences.after(feedbackOptions);
$("#movie-dialog").addEventListener("close", () => {feedbackOptions.hidden = true; dislike.setAttribute("aria-expanded", "false");});
const hiddenPicks = el("button", "quiet", t("Dolda förslag"));
hiddenPicks.id = "hidden-picks";
hiddenPicks.type = "button";
let hiddenRows = [], hiddenLimit = 50, hiddenGeneration = 0;
async function restoreHidden(ids) {
  const epoch = sessionEpoch;
  await savePreferences(data => { for (const id of ids) delete data[id]; return data; });
  if (epoch !== sessionEpoch) return;
  hiddenRows = hiddenRows.filter(m => !ids.includes(m.id));
  renderHiddenRows();
  personalHistory[mediaKind] = new Set();
  if (mode === "personal") personal();
}
function renderHiddenRows() {
  const list = $("#hidden-list"); list.replaceChildren();
  $("#hidden-status").textContent = hiddenRows.length ? t("{0} dolda titlar", hiddenRows.length) : t("Inga dolda förslag.");
  for (const m of hiddenRows.slice(0, hiddenLimit)) {
    const row = el("li", "hidden-row"), image = el("img"), copy = el("div", "hidden-copy");
    image.src = posterUrl(m); image.onerror = posterFallback; image.alt = ""; image.loading = "lazy";
    copy.append(el("strong", "", m.title), el("span", "fine", m.year || ""));
    const restore = el("button", "", t("Visa igen")); restore.type = "button";
    restore.setAttribute("aria-label", t("Visa {0} igen", m.title));
    restore.onclick = async () => {
      restore.disabled = true;
      try { await restoreHidden([m.id]); } catch(e) { tell(e.message); restore.disabled = false; }
    };
    row.append(image, copy, restore); list.append(row);
  }
  $("#restore-hidden-all").disabled = hiddenRows.length === 0;
  $("#hidden-more").hidden = hiddenRows.length <= hiddenLimit;
}
hiddenPicks.onclick = async () => {
  const epoch = sessionEpoch, kind = mediaKind, generation = ++hiddenGeneration;
  hiddenRows = []; hiddenLimit = 50; renderHiddenRows();
  $("#hidden-title").textContent = kind === "show" ? t("Dolda serier") : t("Dolda filmer");
  $("#hidden-status").textContent = t("Laddar…");
  $("#hidden-dialog").showModal();
  try {
    const rows = catalogReady ? catalog : (await api("/api/catalog?cards=1")).movies;
    if (epoch !== sessionEpoch || generation !== hiddenGeneration || !$("#hidden-dialog").open) return;
    hiddenRows = rows.filter(m => (m.kind || "movie") === kind && feedback()[m.id]?.hidden)
      .sort((a,b) => a.title.localeCompare(b.title, uiLocale()));
    renderHiddenRows();
  } catch(e) { if (epoch === sessionEpoch && generation === hiddenGeneration) $("#hidden-status").textContent = e.message; }
};
$("#hidden-dialog").addEventListener("close", () => { hiddenGeneration++; });
$("#close-hidden").onclick = () => $("#hidden-dialog").close();
$("#hidden-more").onclick = () => { hiddenLimit += 50; renderHiddenRows(); };
$("#restore-hidden-all").onclick = async () => {
  const button = $("#restore-hidden-all"); button.disabled = true;
  try { await restoreHidden(hiddenRows.map(m => m.id)); } catch(e) { tell(e.message); button.disabled = false; }
};
$("#personal-panel").append(hiddenPicks);

async function completeCatalog(epoch, account, generation) {
  try {
    const d = await api("/api/catalog?cards=1");
    if (
      epoch !== sessionEpoch ||
      user?.id !== account ||
      generation !== catalogGeneration
    )
      return;
    catalogReady = true;
    catalog = d.movies;
    movies = catalog.filter((m) => (m.kind || "movie") === mediaKind);
    const selected = $("#genre").value;
    $("#genre").replaceChildren(el("option", "", t("Alla genrer")));
    $("#genre").firstChild.value = "";
    for (const g of [...new Set(movies.flatMap((m) => m.genres))].sort()) {
      const o = el("option", "", genreLabel(g));
      o.value = g;
      $("#genre").append(o);
    }
    $("#genre").value = selected;
    updateSelection();
    if ($("#query").value.trim()) ensureSearchLanguages();
  } catch (e) {
    if (epoch === sessionEpoch)
      tell(
        t(
          "Hela biblioteket kunde inte laddas. Tryck Uppdatera för att försöka igen.",
        ),
      );
  }
}

async function loadDiagnostics() {
  try {
    const d = await api("/api/admin/diagnostics");
    let box = $("#diagnostics");
    if (!box) {
      box = el("section", "panel");
      box.id = "diagnostics";
      $("#admin-panel").append(box);
    }
    box.replaceChildren(
      el("h2", "", t("Driftstatus")),
      el(
        "p",
        "fine",
        t(
          "{0} anrop · {1} serverfel · {2} ms i genomsnitt · {3} AI-anrop · {4} rapporterade token sedan start",
          d.requests,
          d.serverErrors,
          d.meanMs,
          d.aiCalls || 0,
          d.aiTokens || 0,
        ),
      ),
    );
    const names = {
      "description-cache-status": t("Handlingar"),
      "poster-library-status": t("Omslag"),
      "poster-popup-status": t("Popupomslag"),
      "cache-maintenance-status": t("Cacherensning"),
      "library-service": t("Bibliotek"),
      "semantic-index": t("AI-sökindex"),
    };
    for (const [key, v] of Object.entries(d.jobs)) {
      box.append(
        el(
          "p",
          "fine",
          `${names[key] || key}: ${v.hasError ? t("synkfel") : v.running ? t("pågår") : v.failed ? t("kontrollera fel") : t("klar")}${v.cached !== undefined ? " · " + v.cached + "/" + v.total + t(" cachade") : ""}${v.missing ? " · " + v.missing + t(" saknar text") : ""}${v.failed ? " · " + v.failed + t(" misslyckade") : ""}${v.updated ? " · " + new Date(v.updated * 1000).toLocaleString(uiLocale()) : ""}`,
        ),
      );
    }
    const download=el("button","",adminText("Download diagnostics","Hämta diagnostik"));
    download.type="button";
    download.onclick=()=>{const url=URL.createObjectURL(new Blob([JSON.stringify({generatedAt:new Date().toISOString(),version:loadedBuild,diagnostics:d},null,2)],{type:"application/json"}));const link=document.createElement("a");link.href=url;link.download="filmtime-diagnostics-"+new Date().toISOString().slice(0,10)+".json";link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);};
    box.append(download);
  } catch (e) {
    tell(e.message);
  }
}

let languagePending = new Set();
let searchMetadataKey = "", searchMetadataPending = null;
async function ensureSearchMetadata() {
  if (!catalogReady) return;
  const key = sessionEpoch + ":" + catalogGeneration;
  if (searchMetadataKey === key) return;
  if (searchMetadataPending?.key === key) return searchMetadataPending.promise;
  const promise = api("/api/catalog").then(d => {
    if (key !== sessionEpoch + ":" + catalogGeneration) return;
    const byId = new Map(d.movies.map(m => [m.id, m]));
    for (const m of catalog) Object.assign(m, byId.get(m.id) || {});
    searchMetadataKey = key;
    searchText = new WeakMap();
    if (mode === "search") choose();
  }).catch(e => { if (key === sessionEpoch + ":" + catalogGeneration) tell(e.message); })
    .finally(() => { if (searchMetadataPending?.key === key) searchMetadataPending = null; });
  searchMetadataPending = {key, promise};
  return promise;
}
function ensureSearchLanguages() {
  ensureSearchMetadata();
  const account = user?.id,
    epoch = sessionEpoch;
  for (const lang of ["sv", "en"]) {
    if (descriptionPlots[lang] || languagePending.has(lang)) continue;
    languagePending.add(lang);
    api("/api/descriptions?language=" + lang)
      .then((d) => {
        if (epoch === sessionEpoch && user?.id === account) {
          descriptionPlots[lang] = d.plots || {};
          searchText = new WeakMap();
          if (mode === "search") choose();
        }
      })
      .catch(() => {})
      .finally(() => languagePending.delete(lang));
  }
}
$("#query").addEventListener("input", () => {
  if ($("#query").value.trim()) ensureSearchLanguages();
});

const contextLabel = el("label", "", t("AI-modellens kontextgräns (token)"));
const contextInput = el("input");
contextInput.id = "ai-context";
contextInput.type = "number";
contextInput.min = "8192";
contextInput.max = "200000";
contextInput.step = "1";
contextInput.value = "64000";
contextLabel.append(contextInput);
$("#admin-form .quiz-grid").append(contextLabel);

function secondaryFields() {
  const provider = $("#secondary-provider").value;
  const cloud = ["claude", "openai-cloud"].includes(provider);
  $("#secondary-endpoint-field").hidden = !provider || cloud;
  $("#secondary-key-field").hidden = !cloud;
  $("#secondary-clear-field").hidden = !cloud;
  $("#secondary-key-status").textContent = savedKeys["secondary:"+provider] ? t("Nyckel sparad.") : t("Ingen nyckel sparad.");
  $("#secondary-runtime-note").hidden = provider !== "ollama";
  $("#test-secondary-ai").disabled = !provider;
  $("#ai-fallback").disabled = !provider;
  if (!provider) $("#ai-fallback").checked = false;
}
$("#secondary-provider").onchange = () => {
  $("#secondary-key").value = "";
  $("#secondary-clear").checked = false;
  $("#secondary-model-list").replaceChildren();
  const local = $("#secondary-provider").value === "ollama";
  $("#secondary-endpoint").value = local ? "http://ollama:11434" : "";
  $("#secondary-model").value = local ? "filmtime-qwen3.5:4b" : "";
  secondaryFields();
};
$("#test-secondary-ai").onclick = async () => {
  const button = $("#test-secondary-ai");
  button.disabled = true;
  try {
    await saveAdmin();
    button.disabled = true;
    $("#secondary-note").textContent = t("Testar anslutningen…");
    const result = await api("/api/admin/secondary-ai-test", {});
    $("#secondary-model-list").replaceChildren(...result.models.map(model => {
      const option = el("option"); option.value = model; return option;
    }));
    $("#secondary-note").textContent = t("Anslutningen fungerar. {0} modeller hittades. Välj modell och spara.", result.models.length);
  } catch (e) { $("#secondary-note").textContent = e.message; }
  finally { secondaryFields(); }
};

function isIOS() { return /iPad|iPhone|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1); }
// Direct user-tapped HTTPS links allow iOS Universal Links to select installed apps.
for (const id of ["movie-trailer", "movie-imdb"]) if (isIOS()) $("#" + id).target = "_self";
$("#movie-plex").addEventListener("click", () => {
  if (!isIOS()) return;
  const web = $("#movie-plex").dataset.webHref;
  let left = false;
  const hidden = () => { if (document.hidden) left = true; };
  document.addEventListener("visibilitychange", hidden);
  setTimeout(() => { document.removeEventListener("visibilitychange", hidden); if (!left && !document.hidden) location.assign(web); }, 1800);
});
function applyTheme(v) {
  if (!v) return;
  for (const k of ["primary", "hover", "selected"]) if (/^#[0-9a-f]{6}$/i.test(v[k] || "")) {
    document.documentElement.style.setProperty("--button-" + k, v[k]);
    const rgb = v[k].slice(1).match(/../g).map(x => parseInt(x, 16) / 255).map(x => x <= .04045 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4);
    const l = rgb[0] * .2126 + rgb[1] * .7152 + rgb[2] * .0722;
    document.documentElement.style.setProperty("--button-" + k + "-text", l > .179 ? "#171717" : "#ffffff");
    $("#theme-" + k).value = v[k];
  }
}
$("#theme-form").onsubmit = async e => { e.preventDefault(); try { applyTheme(await api("/api/theme", Object.fromEntries(["primary", "hover", "selected"].map(k => [k, $("#theme-" + k).value])))); tell(t("Inställningarna är sparade.")); } catch(e) { tell(e.message); } };
let watchlistItems = [], watchlistEpoch = 0;
async function loadWatchlistPage() {
  const epoch = ++watchlistEpoch, account = user?.id;
  $("#watchlist-status").textContent = t("Laddar…");
  $("#watchlist-items").replaceChildren();
  try { const data = await api("/api/watchlist"); if (epoch !== watchlistEpoch || account !== user?.id) return; watchlistItems = data.items || []; renderWatchlist(); }
  catch(e) { if (epoch === watchlistEpoch) $("#watchlist-status").textContent = e.message; }
}
function renderWatchlist() {
  const query = normalize($("#watchlist-query").value), kind = $("#watchlist-kind").value, sort = $("#watchlist-sort").value;
  const rows = watchlistItems.filter(m => (!kind || m.kind === kind) && normalize(m.title).includes(query)).sort((a,b) => sort === "title" ? a.title.localeCompare(b.title, uiLocale()) : Number(b[sort] || 0) - Number(a[sort] || 0));
  $("#watchlist-status").textContent = rows.length ? "" : t("Inga träffar");
  $("#watchlist-items").replaceChildren(...rows.map(m => {
    const local = m.libraryMovie || catalog.find(x=>m.imdbId && x.imdbId===m.imdbId && x.kind===m.kind);
    const display = local ? {...local, imdbId:local.imdbId || m.imdbId, imdbRating:local.imdbRating || m.imdbRating} : {...m, watchlistOnly:true, genres:m.genres || [], watchlistPoster:m.poster || "/app-icon.png?v=popcorn-1"};
    const row = el("article", "watchlist-row"), card = movieCard(display);
    if (!local) card.querySelector(".badge")?.remove();
    row.append(card);
    const remove = el("button", "", t("Ta bort"));
    remove.onclick = async () => { remove.disabled = true; try { await api("/api/watchlist/remove/" + encodeURIComponent(m.id), {}); watchlistItems = watchlistItems.filter(x => x.id !== m.id); readCache.delete("/api/watchlist"); renderWatchlist(); } catch(e) { tell(e.message); remove.disabled = false; } };
    remove.classList.add("watchlist-remove"); row.append(remove); return row;
  }));
}
for (const id of ["watchlist-query", "watchlist-sort", "watchlist-kind"]) $("#" + id).addEventListener("input", renderWatchlist);

// Connection settings share the same admin authorization and transactional revision.
let installationRevision = null;
const adminText = (en, sv) => uiLocale().startsWith('sv') ? sv : en;
async function loadConnections() {
  const panel = document.getElementById('connections-panel');
  if (!panel || !user?.admin) return;
  const state = await api('/api/admin/integrations');
  installationRevision = state.revision;
  panel.replaceChildren();
  const title = document.createElement('h2'); title.textContent = adminText('Connections','Anslutningar'); panel.append(title);
  const plex = document.createElement('p'); plex.textContent = `Plex · ${state.plex.url}`; panel.append(plex);
  for (const row of state.integrations) {
    const form = document.createElement('form'); form.className = 'panel';form.id='connection-'+row.kind;
    const heading = document.createElement('h3'); heading.textContent = row.kind[0].toUpperCase()+row.kind.slice(1); form.append(heading);
    function field(name, type, value) {const label=document.createElement('label');label.textContent=name;const input=document.createElement('input');input.type=type;if(type==='checkbox'){input.checked=value;label.className='check';label.prepend(input);}else{input.value=value;label.append(input);}form.append(label);return input;}
    const enabled=field(adminText('Enabled','Aktiverad'),'checkbox',row.enabled);
    const url=field(adminText('Internal address','Intern adress'),'url',row.url);url.placeholder=`http://${row.kind}:PORT`;
    const key=field(adminText('API key','API-nyckel'),'password','');key.autocomplete='new-password';key.placeholder=row.keySaved?adminText('Key saved — leave empty to keep it','Nyckel sparad — lämna tomt för att behålla'):adminText('API key','API-nyckel');
    const clear=field(adminText('Remove saved key','Ta bort sparad nyckel'),'checkbox',false);
    const status=document.createElement('p');status.setAttribute('role','status');
    const test=document.createElement('button');test.type='button';test.textContent=adminText('Test connection','Testa anslutning');
    const save=document.createElement('button');save.type='submit';save.textContent=adminText('Save','Spara');
    function payload(){return {revision:installationRevision,kind:row.kind,url:url.value.trim(),key:key.value,enabled:enabled.checked,clear_key:clear.checked};}
    let dirty=false;form.oninput=()=>{dirty=true;adminDirty.add(form.id);};
    test.onclick=async()=>{test.disabled=true;try{await api('/api/admin/integrations/test',payload());status.textContent=adminText('Connection verified. Changes are not saved yet.','Anslutningen verifierad. Ändringarna är inte sparade ännu.');}catch(e){status.textContent=e.message;}finally{test.disabled=false;}};
    form.onsubmit=async e=>{e.preventDefault();save.disabled=true;try{const result=await api('/api/admin/integrations',payload());installationRevision=result.revision;key.value='';clear.checked=false;dirty=false;adminDirty.delete(form.id);status.textContent=adminText('Saved','Sparat');}catch(e){status.textContent=e.message;}finally{save.disabled=false;}};
    form.append(test,save,status);panel.append(form);
  }
}
const connectionsPanel=document.createElement('section');connectionsPanel.id='connections-panel';connectionsPanel.className='panel';document.querySelector('#admin-panel > h1').after(connectionsPanel);
const adminNavigation=document.createElement('div');adminNavigation.className='admin-navigation';
const adminCategory=document.createElement('select');adminCategory.id='admin-category';adminCategory.setAttribute('aria-label',adminText('Settings category','Inställningskategori'));
for(const [id,en,sv] of [['all','All settings','Alla inställningar'],['connections','Connections','Anslutningar'],['ai','AI and recommendations','AI och rekommendationer'],['access','Users and access','Användare och åtkomst'],['cache','Cache and synchronization','Cache och synkning'],['general','Appearance','Utseende'],['system','System status','Systemstatus']])adminCategory.add(new Option(adminText(en,sv),id));
const adminSearch=document.createElement('input');adminSearch.type='search';adminSearch.placeholder=adminText('Search settings','Sök inställningar');adminSearch.setAttribute('aria-label',adminSearch.placeholder);
adminNavigation.append(adminCategory,adminSearch);document.querySelector('#admin-panel > h1').after(adminNavigation);
function filterAdminPanels(){for(const section of document.querySelectorAll('#admin-panel > .panel')){const group=section.id==='connections-panel'?'connections':section.id==='admin-form'?'ai':section.id==='theme-form'?'general':['cache-details','system-config-form','metadata-health-panel'].includes(section.id)?'cache':section.id==='diagnostics'?'system':'access';const query=adminSearch.value.trim().toLocaleLowerCase();const words=[...section.querySelectorAll('h2,h3,label,summary')].map(e=>e.textContent).join(' ').toLocaleLowerCase();section.hidden=(adminCategory.value!=='all'&&adminCategory.value!==group)||(query&&!words.includes(query));}}
adminCategory.onchange=filterAdminPanels;adminSearch.oninput=filterAdminPanels;
new MutationObserver(filterAdminPanels).observe(document.getElementById('admin-panel'),{childList:true});
async function loadSystemSettings(){
 const d=await api('/api/admin/config');let form=document.getElementById('system-config-form');if(!form){form=document.createElement('form');form.id='system-config-form';form.className='panel';document.getElementById('admin-panel').append(form);}form.replaceChildren();let revision=d.revision;
 const heading=document.createElement('h2');heading.textContent=adminText('Synchronization and network','Synkning och nätverk');form.append(heading);
 function field(label,type,value){const l=document.createElement('label');l.textContent=label;const i=document.createElement('input');i.type=type;i.value=value;l.append(i);form.append(l);return i;}
 const history=field(adminText('History sync interval (seconds)','Intervall för historik (sekunder)'),'number',d.history_seconds);history.min=60;history.max=86400;
 const library=field(adminText('Library sync interval (seconds)','Intervall för bibliotek (sekunder)'),'number',d.library_seconds);library.min=60;library.max=86400;
 const url=field(adminText('Public app URL (reference)','Publik appadress (referens)'),'url',d.public_url);
 const plex=field(adminText('Plex address (restart required to apply changes)','Plex-adress (ändring kräver omstart)'),'url',d.plex_url);plex.disabled=!!d.environmentOverrides.plex;
 const locked=document.createElement('p');locked.textContent=adminText('Allowed hosts: ','Tillåtna värdar: ')+d.hosts.join(', ')+(d.environmentOverrides.hosts?adminText(' · Controlled by ALLOWED_HOSTS',' · Styrs av ALLOWED_HOSTS'):'');form.append(locked);
 const note=document.createElement('p');note.textContent=adminText('Intervals apply to the next scheduled cycle. Changing the reference URL does not change proxy or Host permissions.','Intervallen används vid nästa schemalagda cykel. Referensadressen ändrar inte proxy eller tillåtna värdar.');form.append(note);
 const status=document.createElement('p');status.setAttribute('role','status');const save=document.createElement('button');save.type='submit';save.textContent=adminText('Save','Spara');form.append(save,status);
 if(d.events?.length){const log=document.createElement('details');const summary=document.createElement('summary');summary.textContent=adminText('Recent configuration changes','Senaste konfigurationsändringar');log.append(summary);for(const event of d.events.slice(-20).reverse()){const row=document.createElement('p');row.textContent=new Date(event.at*1000).toLocaleString(uiLocale())+' · '+event.kind+' · '+adminText('revision ','revision ')+event.revision;log.append(row);}form.append(log);}
 form.onsubmit=async e=>{e.preventDefault();save.disabled=true;try{const r=await api('/api/admin/config',{revision:installationRevision??revision,history_seconds:Number(history.value),library_seconds:Number(library.value),public_url:url.value.trim(),plex_url:plex.value.trim()});revision=r.revision;installationRevision=r.revision;adminDirty.delete(form.id);status.textContent=r.restartRequired?adminText('Saved. Restart Filmtime to apply the Plex address.','Sparat. Starta om Filmtime för att använda Plex-adressen.'):adminText('Saved','Sparat');}catch(e){status.textContent=e.message;}finally{save.disabled=false;}};
}

// Admin metadata audit: opt-in, paginated, shared film/TV flow.
const metadataPanel=el('section','panel');metadataPanel.id='metadata-health-panel';
metadataPanel.append(el('h2','',t('Metadatakvalitet')));
const metadataKind=el('select');metadataKind.id='metadata-kind';metadataKind.setAttribute('aria-label',t('Bibliotekstyp'));
metadataKind.add(new Option(t('Filmer'),'movie'));metadataKind.add(new Option(t('TV-serier'),'show'));
const metadataScan=el('button','',t('Kontrollera metadata'));metadataScan.type='button';
const metadataStatus=el('p','fine');metadataStatus.setAttribute('role','status');
const metadataList=el('div','metadata-rows');const metadataPages=el('div','suggestion-actions');
const metadataPrevious=el('button','',t('Föregående'));const metadataNext=el('button','',t('Nästa'));metadataPrevious.type=metadataNext.type='button';metadataPages.append(metadataPrevious,metadataNext);metadataPages.hidden=true;
metadataPanel.append(metadataKind,metadataScan,el('p','fine',t('Uppdatera handlingar och omslag per titel. Saknade betyg, genrer och medverkande hämtas via bibliotekssynkningen. Befintlig cache behålls om källan inte svarar.')),metadataStatus,metadataList,metadataPages);
$('#admin-panel').append(metadataPanel);
let metadataPage=0,metadataGeneration=0;
const metadataLabels={summary:t('Handling'),rating:'IMDb',genres:t('Genrer'),cast:t('Medverkande'),poster:t('Omslag'),detailPoster:t('Popupomslag'),sv:t('Svensk handling'),en:t('Engelsk handling'),tmdb:'TMDB ID'};
async function scanMetadata(){
 const generation=++metadataGeneration,epoch=sessionEpoch;metadataScan.disabled=true;metadataStatus.textContent=t('Kontrollerar…');
 try{
  const d=await api('/api/admin/metadata-health?kind='+metadataKind.value+'&page='+metadataPage);
  if(epoch!==sessionEpoch||generation!==metadataGeneration)return;
  metadataList.replaceChildren();metadataStatus.textContent=t('{0} av {1} titlar behöver kontrolleras.',d.affected,d.total);
  for(const row of d.rows){
   const item=el('div','metadata-row'),copy=el('div');copy.append(el('strong','',row.title+' ('+(row.year||'—')+')'),el('p','fine',row.issues.map(x=>metadataLabels[x]||x).join(' · ')));
   const repair=el('button','',t('Uppdatera cache'));repair.type='button';repair.onclick=async()=>{
    repair.disabled=true;metadataStatus.textContent=t('Uppdaterar handlingar och omslag…');
    try{const r=await api('/api/admin/metadata-repair/'+encodeURIComponent(row.id),{});if(epoch!==sessionEpoch||generation!==metadataGeneration)return;await scanMetadata();metadataStatus.textContent=t('Klara: {0}. Inte verifierade: {1}.',['sv','en','poster','detailPoster'].filter(k=>r[k]).map(k=>metadataLabels[k]).join(', ')||'—',['sv','en','poster','detailPoster'].filter(k=>!r[k]).map(k=>metadataLabels[k]).join(', ')||'—');}catch(e){if(epoch===sessionEpoch)metadataStatus.textContent=e.message;}finally{repair.disabled=false;}
   };item.append(copy,repair);metadataList.append(item);
  }
  metadataPages.hidden=d.affected<=50;metadataPrevious.disabled=d.page===0;metadataNext.disabled=(d.page+1)*50>=d.affected;
 }catch(e){if(epoch===sessionEpoch&&generation===metadataGeneration)metadataStatus.textContent=e.message;}finally{if(generation===metadataGeneration)metadataScan.disabled=false;}
}
metadataScan.onclick=()=>{metadataPage=0;scanMetadata();};metadataKind.onchange=metadataScan.onclick;
metadataPrevious.onclick=()=>{metadataPage--;scanMetadata();};metadataNext.onclick=()=>{metadataPage++;scanMetadata();};
