"use strict";
let uiLanguage = (() => {
  const requested = new URL(location.href).searchParams.get("lang");
  if (["sv", "en"].includes(requested)) return requested;
  try {
    const saved = localStorage.getItem("filmtime-ui-language");
    if (["sv", "en"].includes(saved)) return saved;
  } catch {}
  return navigator.language.toLowerCase().startsWith("sv") ? "sv" : "en";
})();
function uiLocale() {
  return uiLanguage === "sv" ? "sv-SE" : "en-GB";
}
function rememberLanguage(lang) {
  try {
    localStorage.setItem("filmtime-ui-language", lang);
  } catch {}
}
const translationPatterns = Object.keys(UI_EN)
  .filter((k) => /\{\d+\}/.test(k))
  .map((key) => ({
    key,
    regex: new RegExp(
      "^" +
        key
          .split(/(\{\d+\})/)
          .map((s) =>
            /^\{\d+\}$/.test(s)
              ? "(.+?)"
              : s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"),
          )
          .join("") +
        "$",
    ),
  }));
function t(key, ...args) {
  if (typeof key !== "string") return key;
  let value = uiLanguage === "en" ? UI_EN[key] || key : key;
  if (!args.length && uiLanguage === "en" && !UI_EN[key]) {
    for (const p of translationPatterns) {
      const match = key.match(p.regex);
      if (match) {
        value = UI_EN[p.key];
        args = match.slice(1);
        break;
      }
    }
  }
  return value.replace(/\{(\d+)\}/g, (token, i) =>
    args[i] === undefined ? token : String(args[i]),
  );
}
function localizeResponse(value) {
  if (value && typeof value === "object")
    for (const [key, v] of Object.entries(value)) {
      if ((key === "error" || key === "reason") && typeof v === "string")
        value[key] = t(v);
      else if (v && typeof v === "object") localizeResponse(v);
    }
  return value;
}
const genreNames = {
  Action: "Action",
  Adventure: "Äventyr",
  Animation: "Animerat",
  Comedy: "Komedi",
  Crime: "Kriminalfilm",
  Documentary: "Dokumentär",
  Drama: "Drama",
  Family: "Familj",
  Fantasy: "Fantasy",
  History: "Historia",
  Horror: "Skräck",
  Music: "Musik",
  Musical: "Musikal",
  Mystery: "Mysterium",
  Romance: "Romantik",
  "Science Fiction": "Science fiction",
  "Science fiction": "Science fiction",
  "Sci-Fi": "Science fiction",
  Thriller: "Thriller",
  War: "Krig",
  Western: "Västern",
  "TV Movie": "TV-film",
  "Action & Adventure": "Action och äventyr",
  "Sci-Fi & Fantasy": "Science fiction och fantasy",
  "War & Politics": "Krig och politik",
  Kids: "Barn",
  Reality: "Reality",
  Talk: "Pratprogram",
  News: "Nyheter",
};
function genreLabel(value) {
  if (uiLanguage === "sv") return genreNames[value] || value;
  return (
    Object.keys(genreNames).find(
      (k) => genreNames[k].toLowerCase() === String(value).toLowerCase(),
    ) || value
  );
}
function translateInitialPage() {
  for (const o of document.querySelectorAll("option"))
    if (!o.hasAttribute("value")) o.value = o.textContent;
  const walker = document.createTreeWalker(
    document.documentElement,
    NodeFilter.SHOW_TEXT,
  );
  const nodes = [];
  while (walker.nextNode()) {
    const n = walker.currentNode;
    if (!n.parentElement?.closest("script,style,textarea")) nodes.push(n);
  }
  for (const n of nodes) {
    const source = n.nodeValue.trim();
    if (UI_EN[source]) n.nodeValue = n.nodeValue.replace(source, t(source));
  }
  for (const e of document.querySelectorAll(
    "[placeholder],[aria-label],[title],[alt]",
  ))
    for (const attr of ["placeholder", "aria-label", "title", "alt"])
      if (e.hasAttribute(attr)) {
        const source = e.getAttribute(attr);
        if (UI_EN[source]) e.setAttribute(attr, t(source));
      }
  document.documentElement.lang = uiLanguage;
}
translateInitialPage();

function reloadLanguage(lang) {
  rememberLanguage(lang);
  const url = new URL(location.href);
  url.searchParams.set("lang", lang);
  location.replace(url.href);
}
function uiRating(value) {
  return Number(value).toLocaleString(uiLocale(), {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
}
