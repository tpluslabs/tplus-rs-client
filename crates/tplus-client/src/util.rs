use anyhow::anyhow;
use orderbook_messages::user::UserPublicKey;
use serde::de::DeserializeOwned;

pub(crate) struct ListPage<T> {
    pub items: Vec<T>,
    pub next_page: Option<usize>,
}

/// Hex-encoded user id used in OMS REST paths (`/nonce/{user_id}`, etc.).
pub fn get_user_id(signer: &UserPublicKey) -> String {
    hex::encode(signer)
}

pub fn describe_api_error(status: reqwest::StatusCode, text: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return format!("{status}: {text}");
    };

    match value.get("error") {
        Some(serde_json::Value::Object(body)) => {
            let code = body
                .get("code")
                .and_then(|c| c.as_str())
                .unwrap_or("UNKNOWN");
            let message = body.get("message").and_then(|m| m.as_str()).unwrap_or("");
            format!("{status} {code}: {message}")
        }
        Some(serde_json::Value::String(message)) => format!("{status}: {message}"),
        _ => format!("{status}: {text}"),
    }
}

/// Parse an OMS list response, which may be a bare JSON array or a paginated
/// wrapper of the form `{ "<key>": [...] }`. Both shapes are in use.
pub(crate) fn parse_list_or_wrapped<T: DeserializeOwned>(
    text: &str,
    key: &str,
) -> anyhow::Result<Vec<T>> {
    if let Ok(list) = serde_json::from_str::<Vec<T>>(text) {
        return Ok(list);
    }

    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        anyhow!("Failed to parse response as a list or `{{ {key} }}` envelope: {e}. Raw: {text}")
    })?;

    if let Some(inner) = value.get(key)
        && let Ok(list) = serde_json::from_value::<Vec<T>>(inner.clone())
    {
        return Ok(list);
    }

    anyhow::bail!(
        "Failed to parse response as a list or `{{ {key} }}` envelope. Response structure: {}",
        serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_string())
    )
}

/// Parse a bare legacy list or a current paginated list envelope. Bare lists
/// represent a complete response; current envelopes use `has_next_page` and
/// `next_page` rather than page length to identify continuation.
pub(crate) fn parse_list_page<T: DeserializeOwned>(
    text: &str,
    key: &str,
) -> anyhow::Result<ListPage<T>> {
    if let Ok(items) = serde_json::from_str::<Vec<T>>(text) {
        return Ok(ListPage {
            items,
            next_page: None,
        });
    }

    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        anyhow!("Failed to parse response as a list or `{{ {key} }}` envelope: {e}. Raw: {text}")
    })?;
    let items = value
        .get(key)
        .cloned()
        .ok_or_else(|| anyhow!("Paginated response is missing `{key}`: {value}"))
        .and_then(|items| serde_json::from_value::<Vec<T>>(items).map_err(Into::into))?;

    let has_next_page = value
        .get("has_next_page")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let next_page = if has_next_page {
        Some(
            value
                .get("next_page")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| anyhow!("Paginated response has another page but no `next_page`"))?
                .try_into()?,
        )
    } else {
        None
    };

    Ok(ListPage { items, next_page })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_describe_api_error_renders_code_and_message() {
        let body = r#"{"error":{"code":"SIGNER_REGISTRY_UNAVAILABLE","message":"no registry here","retryable":false}}"#;
        let out = describe_api_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, body);
        assert!(out.contains("SIGNER_REGISTRY_UNAVAILABLE"), "{out}");
        assert!(out.contains("no registry here"), "{out}");
    }

    #[test]
    fn test_describe_api_error_handles_a_flat_error_string() {
        let out = describe_api_error(reqwest::StatusCode::BAD_REQUEST, r#"{"error":"nope"}"#);
        assert!(out.contains("nope"), "{out}");
    }

    #[test]
    fn test_describe_api_error_falls_back_to_the_raw_body() {
        let out = describe_api_error(reqwest::StatusCode::BAD_GATEWAY, "upstream exploded");
        assert!(out.contains("upstream exploded"), "{out}");
    }

    #[test]
    fn test_bare_list() {
        let out: Vec<u64> = parse_list_or_wrapped("[1,2,3]", "items").unwrap();
        assert_eq!(out, vec![1, 2, 3]);
    }

    #[test]
    fn test_wrapped_list() {
        let out: Vec<u64> = parse_list_or_wrapped(r#"{"items":[4,5]}"#, "items").unwrap();
        assert_eq!(out, vec![4, 5]);
    }

    #[test]
    fn test_empty_bare_list() {
        let out: Vec<u64> = parse_list_or_wrapped("[]", "items").unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn test_wrapped_empty_list() {
        let out: Vec<u64> = parse_list_or_wrapped(r#"{"items":[]}"#, "items").unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn test_wrong_key_errors() {
        let result: anyhow::Result<Vec<u64>> = parse_list_or_wrapped(r#"{"other":[1]}"#, "items");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_json_errors() {
        let result: anyhow::Result<Vec<u64>> = parse_list_or_wrapped("not json", "items");
        assert!(result.is_err());
    }

    #[test]
    fn test_ignores_extra_envelope_fields() {
        let json = r#"{"items":[7],"page":0,"has_next_page":true}"#;
        let out: Vec<u64> = parse_list_or_wrapped(json, "items").unwrap();
        assert_eq!(out, vec![7]);
    }

    #[test]
    fn test_paginated_list_uses_next_page_metadata() {
        let page: ListPage<u64> = parse_list_page(
            r#"{"items":[7],"page":4,"has_next_page":true,"next_page":9}"#,
            "items",
        )
        .unwrap();
        assert_eq!(page.items, vec![7]);
        assert_eq!(page.next_page, Some(9));
    }

    #[test]
    fn test_paginated_list_rejects_missing_next_page() {
        let result: anyhow::Result<ListPage<u64>> =
            parse_list_page(r#"{"items":[],"has_next_page":true}"#, "items");
        let error = result.err().unwrap().to_string();
        assert!(error.contains("no `next_page`"), "{error}");
    }

    #[test]
    fn test_paginated_list_rejects_missing_items_key() {
        let result: anyhow::Result<ListPage<u64>> =
            parse_list_page(r#"{"other":[],"has_next_page":false}"#, "items");
        let error = result.err().unwrap().to_string();
        assert!(error.contains("missing `items`"), "{error}");
    }

    #[test]
    fn test_paginated_list_rejects_invalid_json() {
        let result: anyhow::Result<ListPage<u64>> = parse_list_page("not json", "items");
        let error = result.err().unwrap().to_string();
        assert!(error.contains("Failed to parse response"), "{error}");
        assert!(error.contains("Raw: not json"), "{error}");
    }

    #[test]
    fn test_paginated_list_rejects_wrong_items_shape() {
        let result: anyhow::Result<ListPage<u64>> =
            parse_list_page(r#"{"items":{},"has_next_page":false}"#, "items");
        let error = result.err().unwrap().to_string();
        assert!(error.contains("invalid type"), "{error}");
    }
}
