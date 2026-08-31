use std::sync::Arc;

use sha1::{Digest, Sha1};

use crate::{
    awssts::{
        aliyun::StsClient,
        ucloud::{AssumeRoleResponse, StsClient as UcloudStsClient, UcloudStsConfig},
    },
    rediscache::RedisPool,
    response::error::{AppError, AppResult},
};

pub const CACHE_ALIYUN_STS: &str = ":aliyun_sts:";
pub const CACHE_COS_STS: &str = ":cos_sts:";
pub const CACHE_UCLOUD_STS: &str = ":ucloud_sts:";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwsStsVo {
    pub access_key_id: String,
    pub access_key_secret: String,
    pub security_token: String,
    pub expiration: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}
#[derive(Debug, Clone)]
pub struct AwsConfig {
    pub cos_type: String,

    pub aliyun_accesskey_id: String,
    pub aliyun_accesskey_secret: String,
    pub aliyun_role_arn: String,
    pub aliyun_expiration: u32,
    pub aliyun_role_session_name: String,
    pub aliyun_endpoint: String,
    pub aliyun_region_id: String,
    pub aliyun_bucket: String,

    pub rustfs_accesskey_id: String,
    pub rustfs_accesskey_secret: String,
    pub rustfs_endpoint: String,
    pub rustfs_region_id: String,
    pub rustfs_bucket: String,
    pub rustfs_expiration: u32,

    pub minio_accesskey_id: String,
    pub minio_accesskey_secret: String,
    pub minio_endpoint: String,
    pub minio_region_id: String,
    pub minio_bucket: String,
    pub minio_expiration: u32,
}

#[derive(Clone)]
pub struct UcloudS3Config {
    pub access_key_id: String,
    pub access_key_secret: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub expiration: u32,
}

#[derive(Clone)]
pub struct UcloudConfig {
    pub s3: UcloudS3Config,
    pub sts: UcloudStsConfig,
}

#[derive(Clone)]
pub enum AwsProviderConfig {
    Legacy(AwsConfig),
    Ucloud(UcloudConfig),
}

impl From<AwsConfig> for AwsProviderConfig {
    fn from(config: AwsConfig) -> Self {
        Self::Legacy(config)
    }
}

pub struct CosService;

impl CosService {
    pub async fn get_provider_sts(
        config: &Arc<AwsProviderConfig>,
        redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        match config.as_ref() {
            AwsProviderConfig::Legacy(config) => {
                Self::get_cos_sts(&Arc::new(config.clone()), redis_pool, uid).await
            }
            AwsProviderConfig::Ucloud(config) => {
                Self::get_ucloud_sts(config, redis_pool, uid).await
            }
        }
    }

    /// Get COS STS credentials based on the configured COS type
    ///
    /// # Arguments
    /// * `config` - Reference to the environment configuration
    /// * `redis_pool` - Reference to the Redis connection pool
    /// * `uid` - User ID for whom the STS credentials are requested
    ///
    /// # Returns
    /// * `AppResult<AwsStsVo>` - Result containing the STS credentials or an error
    ///
    pub async fn get_cos_sts(
        config: &Arc<AwsConfig>,
        redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        let cos_type = config.cos_type.as_str();
        match cos_type {
            "aliyun" => CosService::get_aliyun_sts(config, redis_pool, uid).await,
            "rustfs" => CosService::get_rustfs_sts(config, redis_pool, uid).await,
            "minio" => CosService::get_minio_sts(config, redis_pool, uid).await,
            _ => Err(AppError::ClientError(format!(
                "Unsupported COS type: {}",
                cos_type
            ))),
        }
    }

    /// Get RustFS STS credentials
    ///
    /// # Arguments
    /// * `config` - Reference to the environment configuration
    /// * `redis_pool` - Reference to the Redis connection pool
    /// * `uid` - User ID for whom the STS credentials are requested
    ///
    /// # Returns
    /// * `AppResult<AwsStsVo>` - Result containing the STS credentials or an error
    ///
    pub async fn get_rustfs_sts(
        config: &Arc<AwsConfig>,
        _redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        let _redis_key = format!("{}{}", CACHE_COS_STS, uid);
        Ok(AwsStsVo {
            access_key_id: config.rustfs_accesskey_id.to_owned(),
            access_key_secret: config.rustfs_accesskey_secret.to_owned(),
            security_token: "".to_string(),
            expiration: "3600".to_string(),
            endpoint: config.rustfs_endpoint.to_owned(),
            region: config.rustfs_region_id.to_owned(),
            bucket: config.rustfs_bucket.to_owned(),
        })
    }

    /// Get RustFS STS credentials
    ///
    /// # Arguments
    /// * `config` - Reference to the environment configuration
    /// * `redis_pool` - Reference to the Redis connection pool
    /// * `uid` - User ID for whom the STS credentials are requested
    ///
    /// # Returns
    /// * `AppResult<AwsStsVo>` - Result containing the STS credentials or an error
    ///
    pub async fn get_minio_sts(
        config: &Arc<AwsConfig>,
        _redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        let _redis_key = format!("{}{}", CACHE_COS_STS, uid);
        Ok(AwsStsVo {
            access_key_id: config.minio_accesskey_id.to_owned(),
            access_key_secret: config.minio_accesskey_secret.to_owned(),
            security_token: "".to_string(),
            expiration: "3600".to_string(),
            endpoint: config.minio_endpoint.to_owned(),
            region: config.minio_region_id.to_owned(),
            bucket: config.minio_bucket.to_owned(),
        })
    }

    /// Get Aliyun STS credentials, with caching in Redis
    ///
    /// # Arguments
    /// * `config` - Reference to the environment configuration
    /// * `redis_pool` - Reference to the Redis connection pool
    /// * `uid` - User ID for whom the STS credentials are requested
    ///
    /// # Returns
    /// * `AppResult<AwsStsVo>` - Result containing the STS credentials or an error
    ///
    pub async fn get_aliyun_sts(
        config: &Arc<AwsConfig>,
        redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        let redis_key = format!("{}{}", CACHE_ALIYUN_STS, uid);
        let sts: AwsStsVo = match redis_pool.get::<_, String>(&redis_key).await {
            Ok(Some(t)) => {
                let x = serde_json::from_str(&t).expect("Failed to deserialize AliyunStsVo");
                x
            }
            Ok(None) => {
                let client = StsClient::new(
                    &config.aliyun_accesskey_id,
                    &config.aliyun_accesskey_secret,
                    &config.aliyun_role_arn,
                    &config.aliyun_role_session_name,
                );
                let sts: AwsStsVo = match client.assume_role(config.aliyun_expiration).await {
                    Ok(response) => AwsStsVo {
                        access_key_id: response.credentials.access_key_id,
                        access_key_secret: response.credentials.access_key_secret,
                        security_token: response.credentials.security_token,
                        expiration: response.credentials.expiration,
                        endpoint: config.aliyun_endpoint.to_owned(),
                        region: config.aliyun_region_id.to_owned(),
                        bucket: config.aliyun_bucket.to_owned(),
                    },
                    Err(err) => {
                        return Err(AppError::ClientError(err.to_string()));
                    }
                };
                redis_pool
                    .setex(
                        redis_key,
                        serde_json::to_string(&sts).expect("Failed to serialize AliyunStsVo"),
                        config.aliyun_expiration as u64 - 60,
                    )
                    .await
                    .map_err(|e| AppError::RedisError(e.to_string()))?;
                sts
            }
            Err(err) => return Err(AppError::RedisError(err.to_string())),
        };
        Ok(sts)
    }

    pub async fn get_ucloud_sts(
        config: &UcloudConfig,
        redis_pool: &Arc<RedisPool>,
        uid: i64,
    ) -> AppResult<AwsStsVo> {
        let redis_key = ucloud_cache_key(config, uid);
        match redis_pool.get::<_, String>(&redis_key).await {
            Ok(Some(raw)) => match serde_json::from_str::<AwsStsVo>(&raw) {
                Ok(sts)
                    if ucloud_cache_ttl_seconds(&sts.expiration, chrono::Utc::now()).is_ok() =>
                {
                    return Ok(sts);
                }
                Ok(_) => tracing::warn!(
                    cache_key = redis_key,
                    "cached UCloud STS credentials are expired"
                ),
                Err(error) => tracing::warn!(
                    cache_key = redis_key,
                    error = %error,
                    "cached UCloud STS credentials could not be decoded"
                ),
            },
            Ok(None) => {}
            Err(error) => return Err(AppError::RedisError(error.to_string())),
        }

        let response = UcloudStsClient::new(config.sts.clone())
            .map_err(|error| AppError::ClientError(error.to_string()))?
            .assume_role()
            .await
            .map_err(|error| AppError::ClientError(error.to_string()))?;
        let sts = map_ucloud_sts(config, response)?;
        let ttl = ucloud_cache_ttl_seconds(&sts.expiration, chrono::Utc::now())?;
        let serialized =
            serde_json::to_string(&sts).map_err(|error| AppError::JsonError(error.to_string()))?;
        redis_pool
            .setex(&redis_key, serialized, ttl)
            .await
            .map_err(|error| AppError::RedisError(error.to_string()))?;
        Ok(sts)
    }
}

fn ucloud_cache_key(config: &UcloudConfig, uid: i64) -> String {
    let scope = [
        config.s3.endpoint.trim(),
        config.s3.region.trim(),
        config.s3.bucket.trim(),
        config.sts.endpoint.trim(),
        config.sts.public_key.trim(),
        config.sts.role_urn.trim(),
        config.sts.policy.as_deref().map(str::trim).unwrap_or(""),
    ]
    .join("\0");
    let scope_hash = hex::encode(Sha1::digest(scope.as_bytes()));
    format!(
        "{}{bucket}:{scope_hash}:{uid}",
        CACHE_UCLOUD_STS,
        bucket = config.s3.bucket.trim()
    )
}

fn map_ucloud_sts(config: &UcloudConfig, response: AssumeRoleResponse) -> AppResult<AwsStsVo> {
    Ok(AwsStsVo {
        access_key_id: response.credentials.access_key_id,
        access_key_secret: response.credentials.access_key_secret,
        security_token: response.credentials.security_token,
        expiration: response.credentials.expiration,
        endpoint: config.s3.endpoint.clone(),
        region: config.s3.region.clone(),
        bucket: config.s3.bucket.clone(),
    })
}

fn ucloud_cache_ttl_seconds(
    expiration: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> AppResult<u64> {
    let expiration = chrono::DateTime::parse_from_rfc3339(expiration.trim())
        .map_err(|error| AppError::ClientError(format!("invalid UCloud STS expiration: {error}")))?
        .with_timezone(&chrono::Utc);
    let ttl = expiration.signed_duration_since(now).num_seconds() - 60;
    if ttl <= 0 {
        return Err(AppError::ClientError(
            "UCloud STS credentials are expired or too close to expiration".to_string(),
        ));
    }
    Ok(ttl as u64)
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use crate::awssts::ucloud::{AssumeRoleResponse, Credentials, UcloudStsConfig};

    use super::{UcloudConfig, UcloudS3Config, map_ucloud_sts, ucloud_cache_ttl_seconds};

    fn ucloud_config() -> UcloudConfig {
        UcloudConfig {
            s3: UcloudS3Config {
                access_key_id: "server-token-id".to_string(),
                access_key_secret: "server-token-secret".to_string(),
                endpoint: "https://s3-cn-sh2.ufileos.com".to_string(),
                region: "cn-sh2".to_string(),
                bucket: "lanningcloud".to_string(),
                expiration: 3600,
            },
            sts: UcloudStsConfig {
                endpoint: "https://api.ucloud.cn".to_string(),
                public_key: "iam-public-key".to_string(),
                private_key: "iam-private-key".to_string(),
                role_urn: "ucs:iam::123456789:role/lanningcloud-us3".to_string(),
                role_session_name: "lanningcloud".to_string(),
                duration_seconds: 3600,
                policy: None,
            },
        }
    }

    #[test]
    fn ucloud_sts_mapping_preserves_temporary_credentials_and_s3_target() {
        let response = AssumeRoleResponse {
            action: "AssumeRoleResponse".to_string(),
            credentials: Credentials {
                access_key_id: "temporary-id".to_string(),
                access_key_secret: "temporary-secret".to_string(),
                security_token: "temporary-token".to_string(),
                expiration: "2026-08-31T23:59:59Z".to_string(),
            },
        };

        let mapped = map_ucloud_sts(&ucloud_config(), response).expect("mapping should succeed");

        assert_eq!(mapped.access_key_id, "temporary-id");
        assert_eq!(mapped.access_key_secret, "temporary-secret");
        assert_eq!(mapped.security_token, "temporary-token");
        assert_eq!(mapped.expiration, "2026-08-31T23:59:59Z");
        assert_eq!(mapped.endpoint, "https://s3-cn-sh2.ufileos.com");
        assert_eq!(mapped.region, "cn-sh2");
        assert_eq!(mapped.bucket, "lanningcloud");
    }

    #[test]
    fn ucloud_cache_ttl_uses_returned_expiration_with_safety_margin() {
        let now = Utc
            .with_ymd_and_hms(2026, 8, 31, 12, 0, 0)
            .single()
            .expect("valid time");

        assert_eq!(
            ucloud_cache_ttl_seconds("2026-08-31T13:00:00Z", now).expect("future expiration"),
            3540
        );
        assert!(ucloud_cache_ttl_seconds("2026-08-31T12:01:00Z", now).is_err());
        assert!(ucloud_cache_ttl_seconds("not-a-time", now).is_err());
    }

    #[test]
    fn ucloud_cache_key_changes_with_the_credential_scope() {
        let base = ucloud_config();
        let mut changed_policy = base.clone();
        changed_policy.sts.policy = Some(r#"{"Statement":[]}"#.to_string());
        let mut changed_endpoint = base.clone();
        changed_endpoint.s3.endpoint = "https://s3-cn-bj.ufileos.com".to_string();

        let key = super::ucloud_cache_key(&base, 42);
        assert!(key.starts_with(":ucloud_sts:lanningcloud:"));
        assert!(key.ends_with(":42"));
        assert_ne!(key, super::ucloud_cache_key(&changed_policy, 42));
        assert_ne!(key, super::ucloud_cache_key(&changed_endpoint, 42));
    }
}
