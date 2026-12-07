use super::session_token::{extract_session_token_with_style, is_session_token, InboundAuthStyle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestAuth {
    SessionToken(String),
    ProviderCredential,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutePlan {
    ExplicitSession { session_token: String },
    PassThrough,
    RejectMissingAuth,
}

pub fn classify_request_auth(authorization: Option<&str>, x_api_key: Option<&str>) -> RequestAuth {
    classify_request_auth_with_style(authorization, x_api_key, None, None).0
}

pub fn classify_request_auth_with_style(
    authorization: Option<&str>,
    x_api_key: Option<&str>,
    x_goog_api_key: Option<&str>,
    query: Option<&str>,
) -> (RequestAuth, Option<InboundAuthStyle>) {
    match extract_session_token_with_style(authorization, x_api_key, x_goog_api_key, query) {
        Some((token, style)) if is_session_token(token) => {
            (RequestAuth::SessionToken(token.to_string()), Some(style))
        }
        Some((_, style)) => (RequestAuth::ProviderCredential, Some(style)),
        None => (RequestAuth::Missing, None),
    }
}

pub fn decide_route_plan(auth: &RequestAuth) -> RoutePlan {
    match auth {
        RequestAuth::SessionToken(session_token) => RoutePlan::ExplicitSession {
            session_token: session_token.clone(),
        },
        RequestAuth::ProviderCredential => RoutePlan::PassThrough,
        RequestAuth::Missing => RoutePlan::RejectMissingAuth,
    }
}
