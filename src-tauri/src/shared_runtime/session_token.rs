pub const SESSION_TOKEN_PREFIX: &str = "session-";
pub const CODEX_SESSION_TOKEN_SETTING_KEY: &str = "codex_session_token";
/// `"coexist"` (default, official + custom side-by-side via `openai_base_url`) or `"takeover"`.
pub const CODEX_TAKEOVER_MODE_SETTING_KEY: &str = "codex_takeover_mode";
/// JSON array of client-visible custom model slugs currently routed to cc-use in coexist mode.
pub const CODEX_COEXIST_MODELS_SETTING_KEY: &str = "codex_coexist_models";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboundAuthStyle {
    Bearer,
    XApiKey,
    XGoogApiKey,
    QueryKey,
}

pub fn new_session_token() -> String {
    format!("{}{}", SESSION_TOKEN_PREFIX, nanoid::nanoid!(16))
}

pub fn is_session_token(token: &str) -> bool {
    token.starts_with(SESSION_TOKEN_PREFIX)
}

pub fn extract_session_token<'a>(
    authorization: Option<&'a str>,
    x_api_key: Option<&'a str>,
) -> Option<&'a str> {
    extract_session_token_with_style(authorization, x_api_key, None, None).map(|(token, _)| token)
}

pub fn extract_session_token_with_style<'a>(
    authorization: Option<&'a str>,
    x_api_key: Option<&'a str>,
    x_goog_api_key: Option<&'a str>,
    query: Option<&'a str>,
) -> Option<(&'a str, InboundAuthStyle)> {
    if let Some(auth) = authorization
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let token = strip_bearer_prefix(auth);
        if !token.is_empty() {
            return Some((token, InboundAuthStyle::Bearer));
        }
    }

    if let Some(token) = x_api_key.map(str::trim).filter(|value| !value.is_empty()) {
        return Some((token, InboundAuthStyle::XApiKey));
    }

    if let Some(token) = x_goog_api_key
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some((token, InboundAuthStyle::XGoogApiKey));
    }

    if let Some(token) = extract_query_param(query, "key") {
        return Some((token, InboundAuthStyle::QueryKey));
    }

    None
}

pub fn strip_query_param(path_and_query: &str, param_name: &str) -> String {
    let Some((path, query)) = path_and_query.split_once('?') else {
        return path_and_query.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|part| !part.is_empty())
        .filter(|part| {
            let key = part.split_once('=').map(|(k, _)| k).unwrap_or(part);
            key != param_name
        })
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

fn extract_query_param<'a>(query: Option<&'a str>, param_name: &str) -> Option<&'a str> {
    let query = query?.trim_start_matches('?');
    for part in query.split('&') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key == param_name {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn strip_bearer_prefix(value: &str) -> &str {
    let value = value.trim();
    let Some((scheme_end, _)) = value
        .char_indices()
        .find(|(_, ch)| ch.is_ascii_whitespace())
    else {
        return value;
    };
    let (scheme, rest) = value.split_at(scheme_end);
    if scheme.eq_ignore_ascii_case("bearer") {
        rest.trim_start()
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_token_detects_all_inbound_styles() {
        assert_eq!(
            extract_session_token_with_style(Some("Bearer sk-bearer"), None, None, None),
            Some(("sk-bearer", InboundAuthStyle::Bearer))
        );
        assert_eq!(
            extract_session_token_with_style(None, Some("sk-anthropic"), None, None),
            Some(("sk-anthropic", InboundAuthStyle::XApiKey))
        );
        assert_eq!(
            extract_session_token_with_style(None, None, Some("session-gem123"), None),
            Some(("session-gem123", InboundAuthStyle::XGoogApiKey))
        );
        assert_eq!(
            extract_session_token_with_style(None, None, None, Some("alt=sse&key=session-q456")),
            Some(("session-q456", InboundAuthStyle::QueryKey))
        );
    }

    #[test]
    fn strip_query_param_preserves_other_params_like_alt_sse() {
        assert_eq!(
            strip_query_param(
                "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse&key=session-1",
                "key"
            ),
            "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            strip_query_param("/v1beta/models?key=session-1", "key"),
            "/v1beta/models"
        );
        assert_eq!(strip_query_param("/v1beta/models", "key"), "/v1beta/models");
    }
}
