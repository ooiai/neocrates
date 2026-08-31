use std::{collections::BTreeMap, time::Duration};

use chrono::DateTime;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use thiserror::Error;

pub const DEFAULT_STS_ENDPOINT: &str = "https://api.ucloud.cn";
const ASSUME_ROLE_ACTION: &str = "AssumeRole";
const MIN_DURATION_SECONDS: u32 = 900;

#[derive(Clone)]
pub struct UcloudStsConfig {
    pub endpoint: String,
    pub public_key: String,
    pub private_key: String,
    pub role_urn: String,
    pub role_session_name: String,
    pub duration_seconds: u32,
    pub policy: Option<String>,
}

impl UcloudStsConfig {
    pub fn validate(&self) -> Result<(), StsError> {
        let endpoint = Url::parse(self.endpoint.trim())?;
        if endpoint.scheme() != "https"
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || !matches!(endpoint.path(), "" | "/")
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(StsError::Validation(
                "UCloud STS endpoint must be an HTTPS origin without credentials, query, or fragment"
                    .to_string(),
            ));
        }
        if self.public_key.trim().is_empty() || self.private_key.trim().is_empty() {
            return Err(StsError::Validation(
                "UCloud STS public and private keys are required".to_string(),
            ));
        }
        if !valid_role_urn(&self.role_urn) {
            return Err(StsError::Validation(
                "UCloud STS role URN is invalid".to_string(),
            ));
        }
        let session_name = self.role_session_name.trim();
        if session_name.is_empty()
            || session_name.len() > 64
            || !session_name
                .bytes()
                .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'_' | b'-' | b'.'))
        {
            return Err(StsError::Validation(
                "UCloud STS session name is invalid".to_string(),
            ));
        }
        if self.duration_seconds < MIN_DURATION_SECONDS {
            return Err(StsError::Validation(format!(
                "UCloud STS duration must be at least {MIN_DURATION_SECONDS} seconds"
            )));
        }
        if let Some(policy) = self
            .policy
            .as_deref()
            .map(str::trim)
            .filter(|policy| !policy.is_empty())
        {
            serde_json::from_str::<serde_json::Value>(policy).map_err(|_| {
                StsError::Validation("UCloud STS policy must be valid JSON".to_string())
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum StsError {
    #[error("UCloud STS validation failed: {0}")]
    Validation(String),
    #[error("UCloud STS URL is invalid: {0}")]
    Url(#[from] url::ParseError),
    #[error("UCloud STS request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("UCloud STS response is invalid JSON: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("UCloud STS service failed: RetCode={ret_code} Action={action} Message={message}")]
    Service {
        ret_code: i32,
        action: String,
        message: String,
    },
    #[error("UCloud STS response is invalid: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    #[serde(rename = "SecurityToken")]
    pub security_token: String,
    #[serde(rename = "AccessKeyId")]
    pub access_key_id: String,
    #[serde(rename = "AccessKeySecret")]
    pub access_key_secret: String,
    #[serde(rename = "Expiration")]
    pub expiration: String,
}

#[derive(Debug, Clone)]
pub struct AssumeRoleResponse {
    pub action: String,
    pub credentials: Credentials,
}

#[derive(Debug, Deserialize)]
struct RawAssumeRoleResponse {
    #[serde(rename = "Action", default)]
    action: String,
    #[serde(rename = "RetCode")]
    ret_code: i32,
    #[serde(rename = "Message", default)]
    message: String,
    #[serde(rename = "Credentials")]
    credentials: Option<Credentials>,
}

pub struct StsClient {
    config: UcloudStsConfig,
    client: reqwest::Client,
}

impl StsClient {
    pub fn new(config: UcloudStsConfig) -> Result<Self, StsError> {
        config.validate()?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { config, client })
    }

    pub fn signed_url(&self) -> Result<Url, StsError> {
        build_signed_url(&self.config)
    }

    pub async fn assume_role(&self) -> Result<AssumeRoleResponse, StsError> {
        let url = self.signed_url()?;
        let response = self.client.get(url).send().await?;
        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            return Err(StsError::InvalidResponse(format!(
                "HTTP status {}",
                status.as_u16()
            )));
        }
        parse_assume_role_response(&body)
    }
}

fn valid_role_urn(value: &str) -> bool {
    let Some((account_id, role_name)) = value
        .trim()
        .strip_prefix("ucs:iam::")
        .and_then(|value| value.split_once(":role/"))
    else {
        return false;
    };
    !account_id.is_empty()
        && !role_name.is_empty()
        && !account_id.chars().any(char::is_whitespace)
        && !role_name.chars().any(char::is_whitespace)
}

fn assume_role_parameters(config: &UcloudStsConfig) -> BTreeMap<String, String> {
    let mut parameters = BTreeMap::from([
        ("Action".to_string(), ASSUME_ROLE_ACTION.to_string()),
        (
            "DurationSeconds".to_string(),
            config.duration_seconds.to_string(),
        ),
        (
            "PublicKey".to_string(),
            config.public_key.trim().to_string(),
        ),
        (
            "RoleSessionName".to_string(),
            config.role_session_name.trim().to_string(),
        ),
        ("RoleUrn".to_string(), config.role_urn.trim().to_string()),
    ]);
    if let Some(policy) = config
        .policy
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        parameters.insert("Policy".to_string(), policy.to_string());
    }
    parameters
}

pub fn sign_parameters(
    parameters: &BTreeMap<String, String>,
    private_key: &str,
) -> Result<String, StsError> {
    let private_key = private_key.trim();
    if private_key.is_empty() {
        return Err(StsError::Validation(
            "UCloud STS private key is required".to_string(),
        ));
    }
    let mut source = String::new();
    for (name, value) in parameters {
        source.push_str(name);
        source.push_str(value);
    }
    source.push_str(private_key);
    Ok(hex::encode(Sha1::digest(source.as_bytes())))
}

pub fn build_signed_url(config: &UcloudStsConfig) -> Result<Url, StsError> {
    config.validate()?;
    let parameters = assume_role_parameters(config);
    let signature = sign_parameters(&parameters, &config.private_key)?;
    let mut url = Url::parse(config.endpoint.trim())?;
    {
        let mut query = url.query_pairs_mut();
        for (name, value) in &parameters {
            query.append_pair(name, value);
        }
        query.append_pair("Signature", &signature);
    }
    Ok(url)
}

pub fn parse_assume_role_response(body: &[u8]) -> Result<AssumeRoleResponse, StsError> {
    let response: RawAssumeRoleResponse = serde_json::from_slice(body)?;
    if response.ret_code != 0 {
        return Err(StsError::Service {
            ret_code: response.ret_code,
            action: response.action,
            message: response.message,
        });
    }
    let credentials = response.credentials.ok_or_else(|| {
        StsError::InvalidResponse("successful response is missing Credentials".to_string())
    })?;
    if credentials.security_token.trim().is_empty()
        || credentials.access_key_id.trim().is_empty()
        || credentials.access_key_secret.trim().is_empty()
    {
        return Err(StsError::InvalidResponse(
            "successful response contains incomplete Credentials".to_string(),
        ));
    }
    DateTime::parse_from_rfc3339(credentials.expiration.trim()).map_err(|error| {
        StsError::InvalidResponse(format!("credential Expiration is invalid: {error}"))
    })?;
    Ok(AssumeRoleResponse {
        action: response.action,
        credentials,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        StsError, UcloudStsConfig, build_signed_url, parse_assume_role_response, sign_parameters,
    };

    fn valid_config() -> UcloudStsConfig {
        UcloudStsConfig {
            endpoint: "https://api.ucloud.cn".to_string(),
            public_key: "TOKEN_abc".to_string(),
            private_key: "PRIVATE_xyz".to_string(),
            role_urn: "ucs:iam::123456789:role/lanningcloud-us3".to_string(),
            role_session_name: "lanningcloud-session".to_string(),
            duration_seconds: 3600,
            policy: Some("{\"Statement\":[{\"Effect\":\"Allow\"}]}".to_string()),
        }
    }

    #[test]
    fn signature_sorts_parameters_and_appends_private_key() {
        let parameters = BTreeMap::from([
            (
                "RoleUrn".to_string(),
                "ucs:iam::123456789:role/lanningcloud-us3".to_string(),
            ),
            ("Action".to_string(), "AssumeRole".to_string()),
            ("PublicKey".to_string(), "TOKEN_abc".to_string()),
            ("DurationSeconds".to_string(), "3600".to_string()),
            (
                "Policy".to_string(),
                "{\"Statement\":[{\"Effect\":\"Allow\"}]}".to_string(),
            ),
            (
                "RoleSessionName".to_string(),
                "lanningcloud-session".to_string(),
            ),
        ]);

        assert_eq!(
            sign_parameters(&parameters, "PRIVATE_xyz").expect("signature should build"),
            "3fb240b17710558d5acafcdc02d1c27b3439165f"
        );
    }

    #[test]
    fn signed_url_contains_required_parameters_without_private_key() {
        let url = build_signed_url(&valid_config()).expect("signed URL should build");
        let parameters = url.query_pairs().into_owned().collect::<BTreeMap<_, _>>();

        assert_eq!(
            parameters.get("Action").map(String::as_str),
            Some("AssumeRole")
        );
        assert_eq!(
            parameters.get("PublicKey").map(String::as_str),
            Some("TOKEN_abc")
        );
        assert_eq!(
            parameters.get("RoleUrn").map(String::as_str),
            Some("ucs:iam::123456789:role/lanningcloud-us3")
        );
        assert_eq!(
            parameters.get("RoleSessionName").map(String::as_str),
            Some("lanningcloud-session")
        );
        assert_eq!(
            parameters.get("DurationSeconds").map(String::as_str),
            Some("3600")
        );
        assert_eq!(
            parameters.get("Signature").map(String::as_str),
            Some("3fb240b17710558d5acafcdc02d1c27b3439165f")
        );
        assert!(!url.as_str().contains("PRIVATE_xyz"));
    }

    #[test]
    fn validation_rejects_unsafe_or_unsupported_sts_inputs() {
        let cases = [
            (
                UcloudStsConfig {
                    duration_seconds: 899,
                    ..valid_config()
                },
                "duration",
            ),
            (
                UcloudStsConfig {
                    role_session_name: "bad session".to_string(),
                    ..valid_config()
                },
                "session",
            ),
            (
                UcloudStsConfig {
                    role_urn: "not-a-role".to_string(),
                    ..valid_config()
                },
                "role",
            ),
            (
                UcloudStsConfig {
                    endpoint: "http://api.ucloud.cn".to_string(),
                    ..valid_config()
                },
                "HTTPS",
            ),
            (
                UcloudStsConfig {
                    endpoint: "https://api.ucloud.cn/proxy".to_string(),
                    ..valid_config()
                },
                "origin",
            ),
            (
                UcloudStsConfig {
                    policy: Some("not-json".to_string()),
                    ..valid_config()
                },
                "policy",
            ),
        ];

        for (config, expected) in cases {
            let error = config.validate().expect_err("config should be rejected");
            assert!(
                error.to_string().contains(expected),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn response_parser_accepts_complete_credentials() {
        let response = parse_assume_role_response(
            br#"{
                "Action":"AssumeRoleResponse",
                "RetCode":0,
                "Credentials":{
                    "SecurityToken":"temporary-token",
                    "AccessKeyId":"temporary-id",
                    "AccessKeySecret":"temporary-secret",
                    "Expiration":"2026-08-31T23:59:59Z"
                }
            }"#,
        )
        .expect("response should parse");

        assert_eq!(response.credentials.access_key_id, "temporary-id");
        assert_eq!(response.credentials.access_key_secret, "temporary-secret");
        assert_eq!(response.credentials.security_token, "temporary-token");
        assert_eq!(response.credentials.expiration, "2026-08-31T23:59:59Z");
    }

    #[test]
    fn response_parser_rejects_service_and_malformed_success_responses() {
        let service_error = parse_assume_role_response(
            br#"{"Action":"AssumeRoleResponse","RetCode":171,"Message":"permission denied"}"#,
        )
        .expect_err("service error should be rejected");
        assert!(matches!(
            service_error,
            StsError::Service { ret_code: 171, .. }
        ));

        for body in [
            br#"{"Action":"AssumeRoleResponse","RetCode":0}"#.as_slice(),
            br#"{"Action":"AssumeRoleResponse","RetCode":0,"Credentials":{"SecurityToken":"","AccessKeyId":"id","AccessKeySecret":"secret","Expiration":"2026-08-31T23:59:59Z"}}"#.as_slice(),
            br#"{"Action":"AssumeRoleResponse","RetCode":0,"Credentials":{"SecurityToken":"token","AccessKeyId":"id","AccessKeySecret":"secret","Expiration":"not-a-time"}}"#.as_slice(),
        ] {
            parse_assume_role_response(body).expect_err("malformed success should be rejected");
        }
    }
}
