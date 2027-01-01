use super::*;

// Only the authorized, locally filtered catalog may enter this function.
// Vector data, account history and the full catalog never enter the prompt.
pub async fn rank(a: &App, rows: &mut [Value], query: &str) {
    if !crate::semantic::rank(a, rows, query).await {
        rows.sort_by_cached_key(|m| std::cmp::Reverse(crate::film_search::score(m, query)));
    }
}
pub fn candidates(rows: &[Value], wanted: usize, budget: usize) -> Vec<Value> {
    candidate_refs(rows.iter(),wanted,budget)
}
pub fn candidate_refs<'a>(rows:impl IntoIterator<Item=&'a Value>,wanted:usize,budget:usize)->Vec<Value> {
    let mut budget = budget.min(64_000);
    rows.into_iter().filter_map(|m| {
        let mut candidate = crate::film_search::local_candidate(m);
        for field in ["watched", "progress", "episodesWatched"] {
            candidate.as_object_mut().unwrap().remove(field);
        }
        let size = candidate.to_string().len();
        if size > budget { return None; }
        budget -= size;
        Some(candidate)
    }).take((wanted * 12).clamp(60, 200)).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cloud_payload_is_bounded_and_contains_no_index_or_private_history() {
        for kind in ["movie", "show"] {
            let rows: Vec<_> = (0..400).map(|id| json!({"id":id.to_string(),"kind":kind,"title":"Example","summary":"Complete synopsis","cast":["Example Actor"],"imdbRating":7.5,"watched":true,"progress":999,"episodesWatched":3,"token":"secret","path":"private","_searchText":"internal","searchTranslations":"duplicate","vector":[0.5]})).collect();
            let result = candidates(&rows,6,160_000);
            assert_eq!(result.len(),72);
            for m in result {
                assert_eq!(m["kind"],kind);assert_eq!(m["summary"],"Complete synopsis");assert_eq!(m["cast"][0],"Example Actor");
                for field in ["watched","progress","episodesWatched","token","path","_searchText","searchTranslations","vector"] {assert!(m.get(field).is_none(),"{field}");}
            }
            assert_eq!(candidates(&rows,50,160_000).len(),200);
            assert!(candidates(&rows,6,1).is_empty());
            let restricted = candidates(&rows[12..15],6,64_000);
            assert_eq!(restricted.len(),3);assert_eq!(restricted[0]["id"],"12");
        }
    }
    #[test]
    fn context_budget_limits_total_metadata_bytes() {
        let rows:Vec<_>=(0..200).map(|i|json!({"id":i.to_string(),"summary":"a".repeat(4000)})).collect();
        let result=candidates(&rows,50,200_000);
        assert!(!result.is_empty());assert!(result.iter().map(|m|m.to_string().len()).sum::<usize>()<=64_000);
    }
}
#[cfg(test)]
mod packing_tests {
 use super::*;
 #[test] fn oversized_candidate_does_not_hide_later_titles(){
  let mut rows=vec![json!({"id":"1","summary":"x".repeat(70000)})];
  rows.extend((2..100).map(|id|json!({"id":id.to_string(),"title":"Small"})));
  let result=candidates(&rows,6,64000);assert_eq!(result.len(),72);assert_eq!(result[0]["id"],"2");
 }
}
