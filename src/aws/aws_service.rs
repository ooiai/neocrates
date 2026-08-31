use once_cell::sync::OnceCell;
use std::{sync::Arc, time::Duration};

use crate::{
    aws::sts_service::{AwsConfig, AwsProviderConfig},
    awss3::aws::{AwsClient, normalize_s3_endpoint},
    response::error::{AppError, AppResult},
};

pub struct OssConfig {
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    pub access_key: String,
    pub secret_key: String,
    pub force_path_style: bool,
}

static OSS_CONFIG: OnceCell<OssConfig> = OnceCell::new();

impl OssConfig {
    /// Create an OssConfig instance from the provided AwsConfig
    ///
    /// # Arguments
    /// * `cfg` - Reference to the AwsConfig containing configuration details
    ///
    /// # Returns
    /// * `OssConfig` - The constructed OssConfig instance
    ///
    pub fn from_env_config(cfg: &AwsConfig) -> OssConfig {
        match cfg.cos_type.as_str() {
            "aliyun" => OssConfig {
                bucket: cfg.aliyun_bucket.clone(),
                region: cfg.aliyun_region_id.clone(),
                endpoint: cfg.aliyun_endpoint.clone(),
                access_key: cfg.aliyun_accesskey_id.clone(),
                secret_key: cfg.aliyun_accesskey_secret.clone(),
                force_path_style: false,
            },
            "rustfs" => OssConfig {
                bucket: cfg.rustfs_bucket.clone(),
                region: cfg.rustfs_region_id.clone(),
                endpoint: cfg.rustfs_endpoint.clone(),
                access_key: cfg.rustfs_accesskey_id.clone(),
                secret_key: cfg.rustfs_accesskey_secret.clone(),
                force_path_style: true,
            },
            "minio" => OssConfig {
                bucket: cfg.minio_bucket.clone(),
                region: cfg.minio_region_id.clone(),
                endpoint: cfg.minio_endpoint.clone(),
                access_key: cfg.minio_accesskey_id.clone(),
                secret_key: cfg.minio_accesskey_secret.clone(),
                force_path_style: true,
            },
            _ => panic!("Unsupported COS type: {}", cfg.cos_type),
        }
    }

    pub fn from_provider_config(config: &AwsProviderConfig) -> OssConfig {
        match config {
            AwsProviderConfig::Legacy(config) => Self::from_env_config(config),
            AwsProviderConfig::Ucloud(config) => OssConfig {
                bucket: config.s3.bucket.clone(),
                region: config.s3.region.clone(),
                endpoint: config.s3.endpoint.clone(),
                access_key: config.s3.access_key_id.clone(),
                secret_key: config.s3.access_key_secret.clone(),
                force_path_style: true,
            },
        }
    }

    fn sdk_endpoint(&self) -> String {
        normalize_s3_endpoint(&self.endpoint, &self.region)
    }
}

pub struct AwsService;

impl AwsService {
    pub fn init_from_env_config(config: &Arc<AwsConfig>) {
        Self::init_from_provider_config(&AwsProviderConfig::Legacy(config.as_ref().clone()));
    }

    pub fn init_from_provider_config(config: &AwsProviderConfig) {
        let _ = OSS_CONFIG.set(OssConfig::from_provider_config(config));
    }

    /// The download object from aws service
    ///
    /// # Arguments
    /// * `path` - The path where the object is stored
    ///
    /// # Returns
    /// * `AppResult<Vec<u8>>` - Result containing the downloaded data or an error
    ///
    pub async fn download_object(path: &str) -> AppResult<Vec<u8>> {
        let cfg = OSS_CONFIG.get().expect("OSS_CONFIG not initialized");
        let client = match Self::build_client(cfg).await {
            Ok(client) => client,
            Err(err) => {
                tracing::error!("「download_object」Failed to create AWS client: {}", err);
                return Err(err);
            }
        };

        let data = match client.get_object(path).await {
            Ok(data) => data,
            Err(e) => {
                tracing::error!(
                    "「download_object」Failed to download object from AWS: {}",
                    e
                );
                return Err(AppError::ClientError(e.to_string()));
            }
        };
        Ok(data)
    }

    /// The upload object to aws service
    ///
    /// # Arguments
    /// * `path` - The path where the object will be stored
    /// * `data` - The data to be uploaded
    ///
    /// # Returns
    /// * `AppResult<()>` - Result indicating success or failure
    ///
    pub async fn put_object(path: &str, data: Vec<u8>) -> AppResult<()> {
        let cfg = OSS_CONFIG.get().expect("OSS_CONFIG not initialized");
        let client = match Self::build_client(cfg).await {
            Ok(client) => client,
            Err(err) => {
                tracing::error!("「put_object」Failed to create AWS client: {}", err);
                return Err(err);
            }
        };

        match client.put_object(path, data).await {
            Ok(data) => data,
            Err(e) => {
                tracing::error!("「put_object」Failed to upload object to AWS: {}", e);
                return Err(AppError::ClientError(e.to_string()));
            }
        };
        Ok(())
    }

    /// Get a signed URL for accessing an object
    ///
    /// # Arguments
    /// * `path` - The path of the object
    /// * `expires_in` - The expiration time in seconds (default: 3600)
    ///
    /// example: `get_signed_url("path/to/object", 3600).await`
    /// let signed_url = AwsService::get_signed_url("path/to/file.png", 3600).await?;
    ///
    /// # Returns
    /// * `AppResult<String>` - The signed URL or an error
    ///
    pub async fn get_signed_url(path: &str, expires_in: u64) -> AppResult<String> {
        let cfg = OSS_CONFIG.get().expect("OSS_CONFIG not initialized");
        let client = match Self::build_client(cfg).await {
            Ok(client) => client,
            Err(err) => {
                tracing::error!("「get_signed_url」Failed to create AWS client: {}", err);
                return Err(err);
            }
        };

        match client
            .get_presigned_url(path, Duration::from_secs(expires_in.max(1)))
            .await
        {
            Ok(url) => {
                tracing::info!("「get_signed_url」Generated signed URL for path: {}", path);
                Ok(url)
            }
            Err(e) => {
                tracing::error!("「get_signed_url」Failed to generate signed URL: {}", e);
                return Err(AppError::ClientError(e.to_string()));
            }
        }
    }

    /// Get a signed PUT URL for uploading an object.
    pub async fn get_signed_put_url(path: &str, expires_in: u64) -> AppResult<String> {
        let cfg = OSS_CONFIG.get().expect("OSS_CONFIG not initialized");
        let client = match Self::build_client(cfg).await {
            Ok(client) => client,
            Err(err) => {
                tracing::error!("「get_signed_put_url」Failed to create AWS client: {}", err);
                return Err(err);
            }
        };

        match client
            .get_presigned_put_url(path, Duration::from_secs(expires_in.max(1)))
            .await
        {
            Ok(url) => {
                tracing::info!(
                    "「get_signed_put_url」Generated signed PUT URL for path: {}",
                    path
                );
                Ok(url)
            }
            Err(e) => {
                tracing::error!(
                    "「get_signed_put_url」Failed to generate signed PUT URL: {}",
                    e
                );
                Err(AppError::ClientError(e.to_string()))
            }
        }
    }

    /// Download object bytes via signed URL.
    pub async fn download_object_via_signed_url(path: &str, expires_in: u64) -> AppResult<Vec<u8>> {
        let signed_url = Self::get_signed_url(path, expires_in).await?;
        let safe_url = Self::redact_url(&signed_url);
        let response = reqwest::Client::new()
            .get(&signed_url)
            .send()
            .await
            .map_err(|err| {
                AppError::ClientError(Self::request_error_message(
                    "download_object_via_signed_url request failed",
                    &safe_url,
                    err,
                ))
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::ClientError(format!(
                "download_object_via_signed_url failed: status={} url={} body={}",
                status, safe_url, body
            )));
        }

        let bytes = response.bytes().await.map_err(|err| {
            AppError::ClientError(Self::request_error_message(
                "download_object_via_signed_url read body failed",
                &safe_url,
                err,
            ))
        })?;
        Ok(bytes.to_vec())
    }

    /// Upload object bytes via signed PUT URL.
    pub async fn put_object_via_signed_url(
        path: &str,
        data: Vec<u8>,
        expires_in: u64,
    ) -> AppResult<()> {
        let signed_put_url = Self::get_signed_put_url(path, expires_in).await?;
        let safe_url = Self::redact_url(&signed_put_url);
        let response = reqwest::Client::new()
            .put(&signed_put_url)
            .body(data)
            .send()
            .await
            .map_err(|err| {
                AppError::ClientError(Self::request_error_message(
                    "put_object_via_signed_url request failed",
                    &safe_url,
                    err,
                ))
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::ClientError(format!(
                "put_object_via_signed_url failed: status={} url={} body={}",
                status, safe_url, body
            )));
        }

        Ok(())
    }

    fn redact_url(url: &str) -> String {
        url.split('?').next().unwrap_or(url).to_string()
    }

    fn request_error_message(context: &str, safe_url: &str, error: reqwest::Error) -> String {
        format!("{context}: url={safe_url} err={}", error.without_url())
    }

    async fn build_client(cfg: &OssConfig) -> AppResult<AwsClient> {
        let endpoint = cfg.sdk_endpoint();
        AwsClient::new_with_options(
            &cfg.bucket,
            &cfg.region,
            &endpoint,
            &cfg.access_key,
            &cfg.secret_key,
            cfg.force_path_style,
        )
        .await
        .map_err(|e| AppError::ClientError(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        aws::sts_service::{AwsProviderConfig, UcloudConfig, UcloudS3Config},
        awssts::ucloud::UcloudStsConfig,
    };

    fn sample_aws_config(cos_type: &str) -> AwsConfig {
        AwsConfig {
            cos_type: cos_type.to_string(),
            aliyun_accesskey_id: "aliyun-ak".to_string(),
            aliyun_accesskey_secret: "aliyun-sk".to_string(),
            aliyun_role_arn: "aliyun-role".to_string(),
            aliyun_expiration: 3600,
            aliyun_role_session_name: "aliyun-session".to_string(),
            aliyun_endpoint: "https://oss-cn-hangzhou.aliyuncs.com".to_string(),
            aliyun_region_id: "cn-hangzhou".to_string(),
            aliyun_bucket: "aliyun-bucket".to_string(),
            rustfs_accesskey_id: "rustfs-ak".to_string(),
            rustfs_accesskey_secret: "rustfs-sk".to_string(),
            rustfs_endpoint: "https://rustfs.internal.example.com".to_string(),
            rustfs_region_id: "cn-local".to_string(),
            rustfs_bucket: "rustfs-bucket".to_string(),
            rustfs_expiration: 3600,
            minio_accesskey_id: "minio-ak".to_string(),
            minio_accesskey_secret: "minio-sk".to_string(),
            minio_endpoint: "https://minio.internal.example.com".to_string(),
            minio_region_id: "us-east-1".to_string(),
            minio_bucket: "minio-bucket".to_string(),
            minio_expiration: 3600,
        }
    }

    fn sample_ucloud_provider_config() -> AwsProviderConfig {
        AwsProviderConfig::Ucloud(UcloudConfig {
            s3: UcloudS3Config {
                access_key_id: "ucloud-token-id".to_string(),
                access_key_secret: "ucloud-token-secret".to_string(),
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
        })
    }

    #[test]
    fn aliyun_oss_config_normalizes_sdk_endpoint() {
        let config = sample_aws_config("aliyun");
        let oss_config = OssConfig::from_env_config(&config);

        assert_eq!(
            oss_config.sdk_endpoint(),
            "https://s3.oss-cn-hangzhou.aliyuncs.com"
        );
    }

    #[test]
    fn non_aliyun_oss_config_preserves_endpoint() {
        let config = sample_aws_config("minio");
        let oss_config = OssConfig::from_env_config(&config);

        assert_eq!(
            oss_config.sdk_endpoint(),
            "https://minio.internal.example.com"
        );
        assert!(oss_config.force_path_style);

        let rustfs_config = OssConfig::from_env_config(&sample_aws_config("rustfs"));
        assert!(rustfs_config.force_path_style);
    }

    #[test]
    fn ucloud_provider_maps_to_path_style_s3_config() {
        let config = sample_ucloud_provider_config();
        let oss_config = OssConfig::from_provider_config(&config);

        assert_eq!(oss_config.bucket, "lanningcloud");
        assert_eq!(oss_config.region, "cn-sh2");
        assert_eq!(oss_config.endpoint, "https://s3-cn-sh2.ufileos.com");
        assert_eq!(oss_config.access_key, "ucloud-token-id");
        assert_eq!(oss_config.secret_key, "ucloud-token-secret");
        assert!(oss_config.force_path_style);
    }

    #[tokio::test]
    async fn ucloud_provider_presigned_get_and_put_use_path_style_and_sigv4() {
        let config = sample_ucloud_provider_config();
        let oss_config = OssConfig::from_provider_config(&config);
        let client = AwsService::build_client(&oss_config)
            .await
            .expect("client should build");

        let signed_url = client
            .get_presigned_url("images/test.png", Duration::from_secs(60))
            .await
            .expect("URL should sign without network access");
        let url = url::Url::parse(&signed_url).expect("signed URL should parse");

        assert_eq!(url.host_str(), Some("s3-cn-sh2.ufileos.com"));
        assert_eq!(url.path(), "/lanningcloud/images/test.png");
        let query = url
            .query_pairs()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            query.get("X-Amz-Algorithm").map(|value| value.as_ref()),
            Some("AWS4-HMAC-SHA256")
        );
        assert!(query.contains_key("X-Amz-Signature"));

        let signed_put_url = client
            .get_presigned_put_url("images/test.png", Duration::from_secs(60))
            .await
            .expect("PUT URL should sign without network access");
        let put_url = url::Url::parse(&signed_put_url).expect("signed PUT URL should parse");

        assert_eq!(put_url.host_str(), Some("s3-cn-sh2.ufileos.com"));
        assert_eq!(put_url.path(), "/lanningcloud/images/test.png");
        assert!(
            put_url
                .query_pairs()
                .any(|(name, _)| name == "X-Amz-Signature")
        );
    }

    #[tokio::test]
    async fn signed_request_transport_errors_do_not_expose_presigned_query_parameters() {
        let signed_url = "http://127.0.0.1:1/lanningcloud/images/test.png?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=TOKEN_sensitive&X-Amz-Signature=sensitive-signature";
        let error = reqwest::Client::builder()
            .timeout(Duration::from_millis(200))
            .build()
            .expect("HTTP client should build")
            .put(signed_url)
            .send()
            .await
            .expect_err("the reserved local port should reject the request");

        let rendered = AwsService::request_error_message(
            "put_object_via_signed_url",
            &AwsService::redact_url(signed_url),
            error,
        );

        assert!(rendered.contains("http://127.0.0.1:1/lanningcloud/images/test.png"));
        assert!(!rendered.contains("X-Amz-"));
        assert!(!rendered.contains("TOKEN_sensitive"));
        assert!(!rendered.contains("sensitive-signature"));
    }
}
