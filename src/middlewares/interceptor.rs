use axum::{
    body::{Body, Bytes},
    extract::{OriginalUri, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use url::form_urlencoded;

use crate::{
    middlewares::{
        ip::get_request_host,
        models::{
            AUTHORIZATION, AuthModel, BASIC, BEARER, CACHE_AUTH_TOKEN, CACHE_PERMS,
            MiddlewareConfig,
        },
        token_store::{TokenStore, store_get},
    },
    response::error::{AppError, AppResult},
};

/// The web global interceptor that can be used for all requests.
///
/// # Arguments
/// request - The incoming HTTP request.
/// next - The next middleware or handler in the chain.
///
/// Returns
/// A Response after processing the request.
///
pub async fn interceptor(
    config: State<Arc<MiddlewareConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    // token store includes prefix, so don't add prefix here (let prefix = &config.prefix;)
    let token_store = &config.token_store;
    let ignore_urls = &config.ignore_urls;
    // let prefix = &config.prefix;
    let prefix = "";
    let pms_ignore_urls = &config.pms_ignore_urls;
    let auth_basics = &config.auth_basics;

    // Router nesting strips group prefixes from request.uri(); grants use full paths.
    // Keep the nested URI below for the existing ignore/PMS configuration contract.
    let permission_uri = request
        .extensions()
        .get::<OriginalUri>()
        .map(|original| original.0.path())
        .unwrap_or_else(|| request.uri().path())
        .to_owned();
    let (request_ip, uri, method) = get_request_host(&mut request);
    tracing::info!(
        "Middleware interceptor - client_ip: {} method: {} uri: {:?}",
        request_ip,
        method,
        uri
    );
    // If enable_auth is false, bypass all authorization checks
    if !config.enable_auth {
        tracing::info!("Middleware Authorization is disabled, bypassing all checks");
        return next.run(request).await;
    }
    // Bypass middleware for URLs matching configured ignore prefixes
    if let Some(ignore_url) = ignore_urls
        .iter()
        .find(|ignore_url| uri.starts_with(ignore_url.as_str()))
    {
        tracing::info!("Middleware Authorization Ignore Urls :{}", ignore_url);
        return next.run(request).await;
    }
    // PMS (Permission Management System) ignore URLs
    if let Some(ignore_url) = pms_ignore_urls
        .iter()
        .find(|ignore_url| uri.starts_with(ignore_url.as_str()))
    {
        let auth_str = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .filter(|auth_str| auth_str.starts_with(BASIC))
            .map(|auth_str| auth_str[(BASIC.len() + 1)..].trim());

        tracing::info!(
            "Middleware Authorization PMS Ignore Urls: {:?} configured_basics:{} basic_present:{}",
            ignore_url,
            auth_basics.len(),
            auth_str.is_some()
        );
        if let Some(auth_str) = auth_str {
            if auth_basics.iter().any(|basic| basic.as_str() == auth_str) {
                tracing::info!(
                    "Middleware Authorization BASIC accepted for PMS ignore url: {:?}",
                    ignore_url
                );
            } else {
                tracing::warn!(
                    "Middleware Authorization BASIC not allowed auth_str:{:?}",
                    auth_str
                );
                return AppError::Unauthorized.into_response();
            }
        } else {
            tracing::warn!("Middleware Missing or Invalid Authorization BASIC header");
            return AppError::Unauthorized.into_response();
        }
        return next.run(request).await;
    }
    // Support two token sources: Authorization header and accessToken query param
    let mut token_opt: Option<String> = None;
    if let Some(auth_header) = request.headers().get(AUTHORIZATION) {
        if let Ok(auth_str) = auth_header.to_str() {
            if auth_str.starts_with(BEARER) {
                token_opt = Some(auth_str[(BEARER.len() + 1)..].to_string());
            }
        }
    }
    if token_opt.is_none() {
        if let Some(query) = request.uri().query() {
            let params: HashMap<_, _> = form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect();
            if let Some(token) = params.get("accessToken") {
                token_opt = Some(token.clone());
            }
        }
    }
    if let Some(token) = token_opt {
        let store_key = format!("{}{}{}", prefix, CACHE_AUTH_TOKEN, token);
        // tracing::error!(
        //     "Middleware extracted token: {}, store_key:{}",
        //     token,
        //     store_key
        // );
        let auth_model: AuthModel = match crate::middlewares::token_store::store_get::<AuthModel>(
            token_store.as_ref(),
            &store_key,
        )
        .await
        {
            Ok(Some(m)) => m,
            Ok(None) => {
                return {
                    tracing::warn!(
                        "Middleware token expired: store_key:{} token:{}",
                        store_key,
                        token
                    );
                    AppError::TokenExpired.into_response()
                };
            }
            Err(e) => {
                tracing::warn!("Middleware failed to fetch token from store: {}", e);
                return AppError::TokenExpired.into_response();
            }
        };
        tracing::info!("Middleware extracted cache_token: {:?}", &auth_model);
        let rids = auth_model.rids.clone();
        let pmsids = auth_model.pmsids.clone();
        let uid = auth_model.uid;
        let tid = auth_model.tid;
        let ouid = auth_model.ouid;

        if let Err(err) =
            authorize_uri_permissions(token_store.as_ref(), &permission_uri, &rids, uid, tid, ouid)
                .await
        {
            tracing::warn!(
                "Middleware permission denied: uid={} tid={} ouid={} rids={:?} pmsids={:?} uri={} err={}",
                uid,
                tid,
                ouid,
                rids,
                pmsids,
                permission_uri,
                err
            );
            return err.into_response();
        }

        // Rewrite auth model into request extensions
        request.extensions_mut().insert(auth_model);
    } else {
        tracing::warn!(
            "Middleware Missing Authorization BEARER header and accessToken query param"
        );
        return AppError::Unauthorized.into_response();
    }
    // Read and modify the body
    let body_bytes = match read_and_print_body(&mut request).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let modified_bytes = match modify_body(body_bytes, &mut request).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    *request.body_mut() = Body::from(modified_bytes);

    // next response
    let response = next.run(request).await;
    response
}

/// Requires an exact action path from at least one usable role permission cache.
async fn authorize_uri_permissions(
    token_store: &dyn TokenStore,
    uri: &str,
    rids: &[i64],
    uid: i64,
    tid: i64,
    ouid: i64,
) -> AppResult<()> {
    if rids.is_empty() {
        tracing::warn!(
            "Middleware permission denied: uid={} tid={} ouid={} uri={} reason=no role ids",
            uid,
            tid,
            ouid,
            uri
        );
        return Err(AppError::Forbidden);
    }

    let mut has_usable_role_cache = false;
    for rid in rids {
        let store_key = format!("{}{}", CACHE_PERMS, rid);
        let perms = match store_get::<Vec<String>>(token_store, &store_key).await {
            Ok(Some(perms)) => {
                has_usable_role_cache = true;
                perms
            }
            Ok(None) => {
                tracing::warn!(
                    "Middleware permission skipped role: uid={} tid={} ouid={} rid={} uri={} key={} reason=permission cache missing",
                    uid,
                    tid,
                    ouid,
                    rid,
                    uri,
                    store_key
                );
                continue;
            }
            Err(err) => {
                tracing::warn!(
                    "Middleware permission skipped role: uid={} tid={} ouid={} rid={} uri={} key={} reason=permission cache invalid err={}",
                    uid,
                    tid,
                    ouid,
                    rid,
                    uri,
                    store_key,
                    err
                );
                continue;
            }
        };

        if perms
            .iter()
            .flat_map(|action| action.split(','))
            .any(|allowed_uri| allowed_uri.trim() == uri)
        {
            tracing::info!(
                "Middleware permission granted: uid={} tid={} ouid={} rid={} uri={}",
                uid,
                tid,
                ouid,
                rid,
                uri
            );
            return Ok(());
        }
    }

    tracing::warn!(
        "Middleware permission denied: uid={} tid={} ouid={} rids={:?} uri={} reason={}",
        uid,
        tid,
        ouid,
        rids,
        uri,
        if has_usable_role_cache {
            "uri not found in usable role permissions"
        } else {
            "no usable role permission cache"
        }
    );
    Err(AppError::Forbidden)
}

/// Read and print the request body
/// # Arguments
/// request - The incoming HTTP request.
///
/// Returns
/// The request body as Bytes.
async fn read_and_print_body(request: &mut Request) -> AppResult<Bytes> {
    let body = std::mem::replace(request.body_mut(), Body::empty());

    let bytes = axum::body::to_bytes(body, usize::MAX)
        .await
        .map_err(|_| AppError::ClientError("Middleware Invalid request body".into()))?;

    // if let Ok(body_str) = String::from_utf8(bytes.to_vec()) {
    //     warn!("「read_and_print_body」Request body: {}", body_str);
    // }

    Ok(bytes)
}

/// Modify the request body.
///
/// # Arguments
/// bytes - The original request body as Bytes.
/// request - The incoming HTTP request.
///
/// Returns
/// The modified request body as Bytes.
async fn modify_body(bytes: Bytes, request: &mut Request) -> AppResult<Bytes> {
    if bytes.is_empty() {
        return Ok(bytes);
    }
    if let Ok(mut json) = serde_json::from_slice::<Value>(&bytes) {
        match &mut json {
            Value::Object(obj) => {
                insert_auth_fields(obj, request);
            }
            Value::Array(arr) => {
                for item in arr.iter_mut() {
                    if let Value::Object(obj) = item {
                        insert_auth_fields(obj, request);
                    }
                }
            }
            _ => {
                tracing::warn!("Middleware Interceptor json is not object or array");
            }
        }

        let modified_bytes = serde_json::to_vec(&json)
            .map_err(|_| AppError::Internal("Middleware Interceptor JSON encode error".into()))?;
        return Ok(Bytes::from(modified_bytes));
    } else {
        tracing::warn!("Middleware Interceptor json parse failed");
    }

    Ok(bytes)
}

/// Insert authentication fields into the JSON object.
///
/// # Arguments
/// obj - The JSON object to modify.
/// request - The incoming HTTP request.
///
/// Returns
/// Nothing. The function modifies the JSON object in place.
fn insert_auth_fields(obj: &mut serde_json::Map<String, Value>, request: &mut Request) {
    match request.method().as_str() {
        "POST" => {
            if let Some(auth_model) = request.extensions().get::<AuthModel>() {
                obj.insert("creator".to_string(), json!(auth_model.uid));
                obj.insert("creator_by".to_string(), json!(auth_model.nickname));
                obj.insert("updater".to_string(), json!(auth_model.uid));
                obj.insert("updater_by".to_string(), json!(auth_model.nickname));
            } else {
                obj.insert("creator".to_string(), json!(0));
                obj.insert("creator_by".to_string(), json!("anonymous"));
                obj.insert("updater".to_string(), json!(0));
                obj.insert("updater_by".to_string(), json!("anonymous"));
            }
        }
        "PUT" => {
            if let Some(auth_model) = request.extensions().get::<AuthModel>() {
                obj.insert("updater".to_string(), json!(auth_model.uid));
                obj.insert("updater_by".to_string(), json!(auth_model.nickname));
            } else {
                obj.insert("updater".to_string(), json!(0));
                obj.insert("updater_by".to_string(), json!("anonymous"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
        middleware,
        routing::{get, post},
    };
    use tower::ServiceExt;

    use super::{authorize_uri_permissions, interceptor};
    use crate::middlewares::{
        models::{AuthModel, CACHE_AUTH_TOKEN, CACHE_PERMS, MiddlewareConfig},
        token_store::{default_in_memory_store, store_set},
    };
    use crate::response::error::AppError;

    async fn seed_role_permissions(
        rid: i64,
        perms: &[&str],
    ) -> crate::middlewares::token_store::DynTokenStore {
        let store = default_in_memory_store();
        let payload = perms
            .iter()
            .map(|perm| (*perm).to_string())
            .collect::<Vec<_>>();
        let store_key = format!("{}{}", CACHE_PERMS, rid);
        store_set(store.as_ref(), &store_key, &payload, None)
            .await
            .expect("failed to seed permissions");
        store
    }

    #[tokio::test]
    async fn anonymous_request_without_proxy_ip_headers_returns_unauthorized() {
        let config = Arc::new(MiddlewareConfig {
            token_store: default_in_memory_store(),
            ignore_urls: Vec::new(),
            pms_ignore_urls: Vec::new(),
            prefix: String::new(),
            auth_basics: Vec::new(),
            enable_auth: true,
        });
        let router = Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(config, interceptor));

        let response = router
            .oneshot(Request::new(Body::empty()))
            .await
            .expect("middleware response");

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn authorize_uri_permissions_allows_exact_uri_match() {
        let store = seed_role_permissions(1, &["/user/list", "/user/add"]).await;

        let result = authorize_uri_permissions(store.as_ref(), "/user/list", &[1], 7, 8, 9).await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn authorize_uri_permissions_allows_if_any_role_matches() {
        let store = default_in_memory_store();
        store_set(
            store.as_ref(),
            &format!("{}{}", CACHE_PERMS, 1),
            &vec!["/user/list".to_string()],
            None,
        )
        .await
        .expect("failed to seed role 1 permissions");
        store_set(
            store.as_ref(),
            &format!("{}{}", CACHE_PERMS, 2),
            &vec!["/user/add".to_string()],
            None,
        )
        .await
        .expect("failed to seed role 2 permissions");

        let result = authorize_uri_permissions(store.as_ref(), "/user/add", &[1, 2], 7, 8, 9).await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn authorize_uri_permissions_forbids_when_uri_not_present() {
        let store = seed_role_permissions(1, &["/user/list"]).await;

        let result = authorize_uri_permissions(store.as_ref(), "/user/delete", &[1], 7, 8, 9).await;

        assert!(matches!(result, Err(AppError::Forbidden)));
    }

    #[tokio::test]
    async fn authorize_uri_permissions_forbids_when_cache_missing() {
        let store = default_in_memory_store();

        let result = authorize_uri_permissions(store.as_ref(), "/user/list", &[1], 7, 8, 9).await;

        assert!(matches!(result, Err(AppError::Forbidden)));
    }

    #[tokio::test]
    async fn authorize_uri_permissions_forbids_when_cache_is_invalid_json() {
        let store = default_in_memory_store();
        store
            .as_ref()
            .set_raw(&format!("{}{}", CACHE_PERMS, 1), "not-json", None)
            .await
            .expect("failed to seed invalid permissions payload");

        let result = authorize_uri_permissions(store.as_ref(), "/user/list", &[1], 7, 8, 9).await;

        assert!(matches!(result, Err(AppError::Forbidden)));
    }

    #[tokio::test]
    async fn authorize_uri_permissions_allows_when_one_role_cache_is_missing_but_another_matches() {
        let store = default_in_memory_store();
        store_set(
            store.as_ref(),
            &format!("{}{}", CACHE_PERMS, 2),
            &vec!["/user/add".to_string()],
            None,
        )
        .await
        .expect("failed to seed role 2 permissions");

        let result = authorize_uri_permissions(store.as_ref(), "/user/add", &[1, 2], 7, 8, 9).await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn authorize_uri_permissions_allows_when_one_role_cache_is_invalid_but_another_matches() {
        let store = default_in_memory_store();
        store
            .as_ref()
            .set_raw(&format!("{}{}", CACHE_PERMS, 1), "not-json", None)
            .await
            .expect("failed to seed invalid permissions payload");
        store_set(
            store.as_ref(),
            &format!("{}{}", CACHE_PERMS, 2),
            &vec!["/user/add".to_string()],
            None,
        )
        .await
        .expect("failed to seed role 2 permissions");

        let result = authorize_uri_permissions(store.as_ref(), "/user/add", &[1, 2], 7, 8, 9).await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn authorize_uri_permissions_forbids_when_permission_only_contains_request_uri() {
        let store = seed_role_permissions(1, &["/user/list"]).await;

        let result = authorize_uri_permissions(store.as_ref(), "/user", &[1], 7, 8, 9).await;

        assert!(matches!(result, Err(AppError::Forbidden)));
    }

    #[tokio::test]
    async fn authorize_uri_permissions_forbids_when_request_uri_only_contains_permission() {
        let store = seed_role_permissions(1, &["/user"]).await;

        let result = authorize_uri_permissions(store.as_ref(), "/user/list", &[1], 7, 8, 9).await;

        assert!(matches!(result, Err(AppError::Forbidden)));
    }

    /// Seeds a session and grants for real router/middleware boundary checks.
    async fn nested_config(actions: &[&str]) -> MiddlewareConfig {
        let store = seed_role_permissions(1, actions).await;
        let auth: AuthModel = serde_json::from_value(serde_json::json!({
            "uid": 7, "tid": 8, "ouid": 9, "rids": [1]
        }))
        .expect("auth fixture");
        store_set(
            store.as_ref(),
            &format!("{CACHE_AUTH_TOKEN}test-token"),
            &auth,
            None,
        )
        .await
        .expect("seed session");
        MiddlewareConfig {
            token_store: store,
            ignore_urls: Vec::new(),
            pms_ignore_urls: Vec::new(),
            prefix: String::new(),
            auth_basics: Vec::new(),
            enable_auth: true,
        }
    }

    /// Exercises OriginalUri using group nesting, with a real token and cache lookup.
    async fn nested_status(
        config: MiddlewareConfig,
        prefix: &str,
        route: &str,
        target: &str,
        authorization: Option<&str>,
    ) -> StatusCode {
        let nested = Router::new()
            .route(route, post(|| async { StatusCode::NO_CONTENT }))
            .layer(middleware::from_fn_with_state(
                Arc::new(config),
                interceptor,
            ));
        let router = if prefix.is_empty() {
            nested
        } else {
            Router::new().nest(prefix, nested)
        };
        let mut request = Request::builder().method("POST").uri(target);
        if let Some(header) = authorization {
            request = request.header("Authorization", header);
        }
        router
            .oneshot(request.body(Body::empty()).expect("request"))
            .await
            .expect("response")
            .status()
    }

    #[tokio::test]
    async fn nested_permissions_do_not_grant_shorter_or_other_module_actions() {
        for (prefix, route, target, grant) in [
            (
                "/base",
                "/perms/remove",
                "/base/perms/remove",
                "/base/perms/remove_cascade",
            ),
            (
                "/psych",
                "/admins/update",
                "/psych/admins/update",
                "/psych/admins/update_status",
            ),
            (
                "/base",
                "/perms/remove",
                "/base/perms/remove",
                "/psych/perms/remove",
            ),
        ] {
            assert_eq!(
                nested_status(
                    nested_config(&[grant]).await,
                    prefix,
                    route,
                    target,
                    Some("Bearer test-token")
                )
                .await,
                StatusCode::FORBIDDEN,
                "{target} from {grant}"
            );
        }
    }

    #[tokio::test]
    async fn exact_paths_keep_comma_groups_query_tokens_and_unnested_routes() {
        for (prefix, route, target, grant, auth) in [
            (
                "/base",
                "/perms/remove",
                "/base/perms/remove",
                " /base/perms/get , /base/perms/remove ",
                Some("Bearer test-token"),
            ),
            (
                "/psych",
                "/submissions/get",
                "/psych/submissions/get?accessToken=test-token",
                "/psych/submissions/get",
                None,
            ),
            (
                "",
                "/user/list",
                "/user/list",
                "/user/list",
                Some("Bearer test-token"),
            ),
            (
                "/web/join",
                "/",
                "/web/join",
                "/web/join",
                Some("Bearer test-token"),
            ),
        ] {
            assert_eq!(
                nested_status(nested_config(&[grant]).await, prefix, route, target, auth).await,
                StatusCode::NO_CONTENT,
                "{target}"
            );
        }
    }

    #[tokio::test]
    async fn public_and_pms_ignore_rules_keep_nested_path_semantics() {
        let mut public = nested_config(&[]).await;
        public.ignore_urls.push("/signin/".to_string());
        assert_eq!(
            nested_status(
                public,
                "/auth",
                "/signin/tenants",
                "/auth/signin/tenants",
                None
            )
            .await,
            StatusCode::NO_CONTENT
        );
        for (header, expected) in [
            (Some("Basic fixture-basic"), StatusCode::NO_CONTENT),
            (Some("Basic wrong"), StatusCode::UNAUTHORIZED),
            (None, StatusCode::UNAUTHORIZED),
        ] {
            let mut pms = nested_config(&[]).await;
            pms.pms_ignore_urls.push("/signin/".to_string());
            pms.auth_basics.push("fixture-basic".to_string());
            assert_eq!(
                nested_status(
                    pms,
                    "/auth",
                    "/signin/tenants",
                    "/auth/signin/tenants",
                    header
                )
                .await,
                expected
            );
        }
    }
}
