//! Continuation handling — port of ytmusicapi/continuations.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

/// Resolve the last continuation token from a list of response contents
/// (the `results["contents"]` list in the modern flow).
pub fn get_continuation_token(results: &Value) -> Option<String> {
    let items = results.as_array()?;
    let last = items.last()?;
    // Modern direct form: continuationEndpoint.continuationCommand.token
    let direct = last
        .get("continuationItemRenderer")
        .and_then(|r| r.get("continuationEndpoint"))
        .and_then(|e| e.get("continuationCommand"))
        .and_then(|c| c.get("token"))
        .and_then(|t| t.as_str());
    if let Some(token) = direct {
        return Some(token.to_string());
    }
    // Nested commandExecutorCommand form: find the BROWSE-token command.
    let commands = last
        .get("continuationItemRenderer")
        .and_then(|r| r.get("continuationEndpoint"))
        .and_then(|e| e.get("commandExecutorCommand"))
        .and_then(|c| c.get("commands"))
        .and_then(|c| c.as_array());
    if let Some(commands) = commands {
        for command in commands {
            let is_browse = command
                .get("continuationCommand")
                .and_then(|c| c.get("request"))
                .and_then(|r| r.as_str())
                == Some("CONTINUATION_REQUEST_TYPE_BROWSE");
            if is_browse {
                if let Some(token) = command
                    .get("continuationCommand")
                    .and_then(|c| c.get("token"))
                    .and_then(|t| t.as_str())
                {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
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
    let mut items = Vec::new();
    let mut token = token_from_results(results);
    while let Some(tok) = token {
        if let Some(limit) = limit {
            if items.len() >= limit {
                break;
            }
        }
        let params = format!("&ctoken={tok}&continuation={tok}");
        let response = match request_func(&params) {
            Ok(response) => response,
            Err(_) => break,
        };
        let Some(raw_contents) = response
            .get("continuationContents")
            .and_then(|c| c.get(continuation_type))
        else {
            break;
        };
        // Live shape: the continuation shelf is an OBJECT carrying the next
        // page under its own "contents" array and the next token under its
        // own "continuations" array — not a bare array. Unwrap both.
        let (contents, next_token) = if raw_contents.is_object() {
            let token = token_from_results(raw_contents);
            let contents = raw_contents.get("contents").cloned().unwrap_or(Value::Array(Vec::new()));
            (contents, token)
        } else {
            (raw_contents.clone(), get_continuation_token(raw_contents))
        };
        let parsed = parse_func(&contents);
        if parsed.is_empty() {
            break;
        }
        items.extend(parsed);
        token = next_token;
    }
    items
}

/// Extract the continuation token from a `results` dict of the modern shape.
fn token_from_results(results: &Value) -> Option<String> {
    let arr = results.get("continuations")?.as_array()?;
    let last = arr.last()?;
    // Modern continuationCommand path.
    if let Some(token) = last
        .get("continuationCommand")
        .and_then(|c| c.get("token"))
        .and_then(|t| t.as_str())
    {
        return Some(token.to_string());
    }
    // Legacy nextContinuationData path.
    last.get("nextContinuationData")
        .and_then(|n| n.get("continuation"))
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
}

/// The modern (2025) contents flow: resolve the token, then loop.
pub fn get_continuations_2025<T>(
    results: &Value,
    limit: Option<usize>,
    request_func: &dyn Fn(&Value) -> std::result::Result<Value, crate::ytm::YtmError>,
    parse_func: &dyn Fn(&Value) -> Vec<T>,
) -> Vec<T> {
    let mut items = Vec::new();
    let mut token = results
        .get("contents")
        .and_then(|c| get_continuation_token(c));
    while let Some(tok) = token {
        if let Some(limit) = limit {
            if items.len() >= limit {
                break;
            }
        }
        let response = match request_func(&serde_json::json!({"continuation": tok})) {
            Ok(response) => response,
            Err(_) => break,
        };
        // ["onResponseReceivedActions", 0, "appendContinuationItemsAction", "continuationItems"]
        let Some(array) = response
            .get("onResponseReceivedActions")
            .and_then(|a| a.get(0))
            .and_then(|a| a.get("appendContinuationItemsAction"))
            .and_then(|a| a.get("continuationItems"))
            .cloned()
        else {
            break;
        };
        if !array.is_array() {
            break;
        }
        let parsed = parse_func(&array);
        if parsed.is_empty() {
            break;
        }
        items.extend(parsed);
        token = get_continuation_token(&array);
    }
    items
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
