//! Continuation handling — port of ytmusicapi/continuations.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

/// Resolve the last continuation token from a list of response contents
/// (the `results["contents"]` list in the modern flow).
pub fn get_continuation_token(results: &Value) -> Option<String> {
    todo!()
}

/// Walk a `results` dict, calling `request_func` with the next page of
/// continuation items and accumulating parsed results, until the limit is
/// reached or there are no more continuations.
pub fn get_continuations<T>(
    results: &Value,
    continuation_type: &str,
    limit: Option<usize>,
    request_func: &dyn Fn(&str) -> std::result::Result<Value, crate::ytm::YtmError>,
    parse_func: &dyn Fn(&Value) -> Vec<T>,
) -> Vec<T> {
    todo!()
}

/// The modern (2025) contents flow: resolve the token, then loop.
pub fn get_continuations_2025<T>(
    results: &Value,
    limit: Option<usize>,
    request_func: &dyn Fn(&Value) -> std::result::Result<Value, crate::ytm::YtmError>,
    parse_func: &dyn Fn(&Value) -> Vec<T>,
) -> Vec<T> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn contents_with_token(token: Option<&str>) -> Value {
        match token {
            Some(t) => json!([{
                "continuationItemRenderer": {
                    "continuationEndpoint": {
                        "continuationCommand": {"token": t}
                    }
                }
            }]),
            None => json!([{
                "continuationItemRenderer": {
                    "continuationEndpoint": {
                        "commandExecutorCommand": {
                            "commands": [{
                                "continuationCommand": {
                                    "request": "CONTINUATION_REQUEST_TYPE_BROWSE",
                                    "token": "NESTED-TOKEN"
                                }
                            }]
                        }
                    }
                }
            }]),
        }
    }

    #[test]
    fn token_from_last_item() {
        let results = contents_with_token(Some("TOKEN-A"));
        assert_eq!(get_continuation_token(&results), Some("TOKEN-A".to_string()));
    }

    #[test]
    fn token_from_command_executor_commands() {
        let results = contents_with_token(None);
        assert_eq!(get_continuation_token(&results), Some("NESTED-TOKEN".to_string()));
    }

    #[test]
    fn token_absent_returns_none() {
        let results = json!([{"continuationItemRenderer": {}}]);
        assert_eq!(get_continuation_token(&results), None);
    }

    #[test]
    fn continuations_accumulate_through_pages_and_stop_at_limit() {
        // page 1 -> raw JSON with a single continuation item (token T2)
        let page1 = json!({
            "continuationContents": {
                "musicShelfContinuation": [{
                    "continuationItemRenderer": {"continuationEndpoint": {"commandExecutorCommand": {"commands": [{
                        "continuationCommand": {"request": "CONTINUATION_REQUEST_TYPE_BROWSE", "token": "T2"}
                    }]}}},
                    "someItem": {"text": "item-a"}
                }]
            }
        });
        let page2 = json!({
            "continuationContents": {
                "musicShelfContinuation": [{
                    "continuationItemRenderer": {"continuationEndpoint": {"commandExecutorCommand": {"commands": []}}},
                    "someItem": {"text": "item-b"}
                }]
            }
        });
        let initial = json!({
            "continuations": [{
                "continuationCommand": {"token": "T1"}
            }],
            "continuationContents": {
                "musicShelfContinuation": []
            }
        });
        let calls = std::sync::Mutex::new(0usize);
        let request_func = |_params: &str| -> std::result::Result<Value, crate::ytm::YtmError> {
            let n = *calls.lock().unwrap();
            *calls.lock().unwrap() = n + 1;
            Ok(if n == 0 { page1.clone() } else { page2.clone() })
        };
        let parse_func = |contents: &Value| -> Vec<String> {
            contents.as_array().map(|items| {
                items.iter()
                    .filter_map(|i| i.get("someItem").and_then(|s| s["text"].as_str()).map(|s| s.to_string()))
                    .collect()
            }).unwrap_or_default()
        };
        let items = get_continuations(&initial, "musicShelfContinuation", Some(10), &request_func, &parse_func);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], "item-a");
        assert_eq!(items[1], "item-b");
    }

    #[test]
    fn continuations_stop_when_a_page_has_no_contents() {
        let initial = json!({
            "continuations": [{
                "continuationCommand": {"token": "T1"}
            }]
        });
        let empty = json!({"continuationContents": {"musicShelfContinuation": []}});
        let request_func = |_params: &str| -> std::result::Result<Value, crate::ytm::YtmError> {
            Ok(empty.clone())
        };
        let parse_func = |_contents: &Value| -> Vec<String> { vec![] };
        let items = get_continuations(&initial, "musicShelfContinuation", None, &request_func, &parse_func);
        assert!(items.is_empty());
    }
}
