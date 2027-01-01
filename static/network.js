"use strict";
let sessionEpoch = 0,
  activeRequests = new Set(),
  aiAbort = null;
function resetSession() {
  sessionEpoch++;
  aiAbort?.abort();
  for (const c of activeRequests) c.abort();
  activeRequests.clear();
  user = null;
  loadedAccountId = null;
  catalog = [];
  movies = [];
  selection = [];
  descriptionPlots = {};
  readCache.clear();
  pendingReads.clear();
  personalHistory = {};
  preferenceData = {};
  modeResults = {};
  popupEpoch++;
  activeMovie = null;
  $("#movie-dialog").close();
  $("#hidden-dialog")?.close();
  $("#hidden-list")?.replaceChildren();
  hiddenRows = [];
  $("#movie-video").replaceChildren();
  $("#movie-poster").removeAttribute("src");
  $("#movie-title").textContent = "";
  $("#movie-plot").textContent = "";
  $("#collection-cards").replaceChildren();
  $("#cards").replaceChildren();
  document.querySelector(".metadata-rows")?.replaceChildren();
  document.querySelector("#metadata-health-panel [role=status]")?.replaceChildren();
  $("#welcome").hidden = false;
  for (const id of ["library", "account", "navigation", "admin-panel"])
    $("#" + id).hidden = true;
  closeSettings();
  document.body.classList.remove("signed-in");
}
async function api(path, data, signal) {
  const controller = new AbortController(),
    epoch = sessionEpoch;
  activeRequests.add(controller);
  const abort = () => controller.abort();
  signal?.addEventListener("abort", abort, { once: true });
  if (signal?.aborted) controller.abort();
  const timeout = setTimeout(
    abort,
    (path.includes("recommend") || path.includes("metadata-repair")) ? 200000 : 45000,
  );
  try {
    const r = await fetch(path, {
      method: data === undefined ? "GET" : "POST",
      signal: controller.signal,
      headers: { "Content-Type": "application/json", "X-Filmkvall": "1" },
      body: data === undefined ? undefined : JSON.stringify(data),
    });
    if (r.status === 401) {
      resetSession();
      throw Error(t("Logga in igen."));
    }
    if (epoch !== sessionEpoch) throw Error(t("Sessionen har ändrats."));
    if (!r.headers.get("content-type")?.includes("application/json"))
      throw Error(t("Servern kunde inte nås. Försök igen."));
    const d = localizeResponse(await r.json());
    if (d.sessionEnded) {
      resetSession();
      throw Error(d.error || t("Logga in igen."));
    }
    if (epoch !== sessionEpoch) throw Error(t("Sessionen har ändrats."));
    if (!r.ok)
      throw Error(
        d.error ||
          (r.status === 429
            ? t("För många förfrågningar. Försök snart igen.")
            : t("Något gick fel. Försök igen.")),
      );
    return d;
  } catch (e) {
    if (e instanceof SyntaxError)
      throw Error(t("Servern gav ett ogiltigt svar. Försök igen."));
    if (e.name === "AbortError")
      throw Error(
        signal?.aborted
          ? t("Sökningen avbröts.")
          : t("Förfrågan tog för lång tid. Försök igen."),
      );
    if (e instanceof TypeError)
      throw Error(
        t("Ingen anslutning. Kontrollera nätverket och försök igen."),
      );
    throw e;
  } finally {
    clearTimeout(timeout);
    activeRequests.delete(controller);
    signal?.removeEventListener("abort", abort);
  }
}

async function recommendInBackground(payload, signal, progress) {
  const epoch = sessionEpoch;
  let result = await api("/api/recommend/jobs", payload, signal);
  const jobId = result.jobId;
  if (!jobId) throw Error(t("Servern gav ett ogiltigt svar. Försök igen."));
  while (result.status === "running") {
    if (signal.aborted) throw Error(t("Sökningen avbröts."));
    if (epoch !== sessionEpoch) throw Error(t("Sessionen har ändrats."));
    progress(result.elapsedSeconds || 0);
    await new Promise((resolve, reject) => {
      const onAbort = () => { clearTimeout(timer); reject(Error(t("Sökningen avbröts."))); };
      const timer = setTimeout(() => { signal.removeEventListener("abort", onAbort); resolve(); }, 2000);
      signal.addEventListener("abort", onAbort, { once: true });
    });
    if (epoch !== sessionEpoch) throw Error(t("Sessionen har ändrats."));
    result = await api("/api/recommend/jobs/" + encodeURIComponent(jobId), undefined, signal);
  }
  if (result.status === "failed") throw Error(result.error || t("Något gick fel. Försök igen."));
  return result;
}
