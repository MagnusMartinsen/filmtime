use super::*;
// Only explicit numeric constraints; a numeric film title is never a constraint.
pub fn matches(m: &Value, query: &str) -> bool {
    let q = query.to_lowercase().replace(',', ".");
    // Explicit exclusions must survive even when a small model omits a clause.
    let normalized=format!(" {} ",crate::film_search::normalized(query));
    for (genre,aliases) in [
        ("animation",&["animation","animated","animerat","animerad","tecknat"][..]),
        ("horror",&["horror","skrack"][..]),
        ("comedy",&["comedy","comedies","komedi","komedier"][..]),
        ("drama",&["drama"][..]),
        ("documentary",&["documentary","dokumentar"][..]),
        ("action",&["action"][..]),
        ("thriller",&["thriller"][..]),
    ] {
        let excluded=aliases.iter().any(|alias|["inte","utan","not","no","without","excluding"].iter().any(|prefix|normalized.contains(&format!(" {prefix} {alias} "))));
        if excluded && m["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|g|crate::film_search::normalized(g)==genre) {return false;}
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if *w == "imdb" {
            let rest = &words[i + 1..];
            if rest.len() >= 2 {
                if let Ok(n) = rest[1].parse::<f64>() {
                    let op = rest[0];
                    if [
                        ">", ">=", "över", "over", "minst", "atleast", "<", "<=", "under", "högst",
                    ]
                    .contains(&op)
                    {
                        let Some(r) = m["imdbRating"].as_f64() else {
                            return false;
                        };
                        if !(match op {
                            ">" | "över" | "over" => r > n,
                            "<" | "under" => r < n,
                            "<=" | "högst" => r <= n,
                            _ => r >= n,
                        }) {
                            return false;
                        }
                    }
                }
            }
        }
        if [
            "från", "from", "efter", "after", "före", "before", "till", "until",
        ]
        .contains(w)
        {
            if let Some(n) = words
                .get(i + 1)
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| (1880..=2200).contains(n))
            {
                let Some(y) = m["year"].as_u64() else {
                    return false;
                };
                if !(match *w {
                    "efter" | "after" => y > n,
                    "före" | "before" => y < n,
                    "till" | "until" => y <= n,
                    _ => y >= n,
                }) {
                    return false;
                }
            }
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_genre_exclusions_are_enforced_without_a_model() {
        let animated=json!({"genres":["Drama","Animation"]});
        let drama=json!({"genres":["Drama"]});
        for query in ["Drama men inte animerat","Drama but not animated","Drama without animation"] {
            assert!(!matches(&animated,query));assert!(matches(&drama,query));
        }
        assert!(matches(&animated,"An animated drama"));
    }
    #[test]
    fn bilingual_numeric_requirements() {
        let m = json!({"year":2001,"imdbRating":7.5});
        for q in [
            "IMDb över 7",
            "imdb > 7",
            "imdb >= 7.5",
            "imdb under 8",
            "från 2000 till 2002",
            "from 2000 until 2002",
            "1917",
            "2012",
        ] {
            assert!(matches(&m, q), "{q}");
        }
        for q in [
            "IMDb över 8",
            "imdb < 7",
            "från 2010",
            "after 2001",
            "before 2000",
        ] {
            assert!(!matches(&m, q), "{q}");
        }
        assert!(!matches(&json!({}), "imdb > 7"));
    }
}
