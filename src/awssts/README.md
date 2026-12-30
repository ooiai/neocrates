# AWS STS Providers Module

The `awssts` module contains the low-level temporary-credential clients for Aliyun, Tencent Cloud, and UCloud. It is the provider-facing STS layer beneath the higher-level `aws::sts_service::CosService`.

See also: [root README](../../README.md), [high-level aws guide](../aws/README.md)

---

## Feature

Enable with:

```toml
neocrates = { version = "0.3", default-features = false, features = ["awssts"] }
```

You also get this module through the broader `aws` feature.

---

## What this module exposes

### Aliyun client

- `aliyun::StsClient::new(access_key_id, access_key_secret, role_arn, session_name)`
- `aliyun::StsClient::assume_role(duration_seconds)`
- response types such as `Credentials`, `AssumedRoleUser`, and `Response`

### Tencent client

- `tencent::StsClient::new(secret_id, secret_key, region)`
- `tencent::StsClient::get_temp_credentials(name, policy, duration_seconds)`
- response types such as `StsCredential`, `StsResponse`, and `Credentials`

### UCloud client

- `ucloud::StsClient::new(UcloudStsConfig)`
- `ucloud::StsClient::assume_role()`
- `ucloud::build_signed_url(...)` and `ucloud::sign_parameters(...)` for deterministic signing tests

---

## Quick start

### Aliyun

```rust
use neocrates::awssts::aliyun::StsClient;

async fn aliyun_demo() -> neocrates::anyhow::Result<()> {
    let client = StsClient::new(
        "access-key-id",
        "access-key-secret",
        "acs:ram::123456789012:role/demo",
        "demo-session",
    );

    let resp = client.assume_role(3600).await?;
    println!("{}", resp.credentials.access_key_id);
    Ok(())
}
```

### Tencent

```rust
use neocrates::awssts::tencent::StsClient;

async fn tencent_demo() -> neocrates::anyhow::Result<()> {
    let client = StsClient::new("secret-id", "secret-key", "ap-guangzhou");
    let creds = client.get_temp_credentials("demo-session", None, Some(3600)).await?;
    println!("{}", creds.tmp_secret_id);
    Ok(())
}
```

### UCloud

```rust
use neocrates::awssts::ucloud::{StsClient, UcloudStsConfig};

async fn ucloud_demo() -> neocrates::anyhow::Result<()> {
    let client = StsClient::new(UcloudStsConfig {
        endpoint: "https://api.ucloud.cn".into(),
        public_key: "iam-public-key".into(),
        private_key: "iam-private-key".into(),
        role_urn: "ucs:iam::123456789:role/uploads".into(),
        role_session_name: "neocrates".into(),
        duration_seconds: 3600,
        policy: None,
    })?;

    let response = client.assume_role().await?;
    println!("expires at {}", response.credentials.expiration);
    Ok(())
}
```

---

## Step-by-step tutorial

## 1. Use Aliyun `AssumeRole`

The Aliyun implementation:

1. builds the canonical query string
2. signs it with HMAC-SHA1
3. sends a GET request to `https://sts.aliyuncs.com/`
4. parses the JSON response into the public response structs

Example:

```rust
let client = neocrates::awssts::aliyun::StsClient::new(
    ak,
    sk,
    role_arn,
    "neocrates-session",
);

let resp = client.assume_role(1800).await?;
println!("{}", resp.credentials.expiration);
```

## 2. Use Tencent `GetFederationToken`

The Tencent implementation:

1. builds a signed POST request using the TC3-HMAC-SHA256 flow
2. optionally includes a policy JSON document
3. converts the returned expiration timestamp into `DateTime<Utc>`

Example:

```rust
let client = neocrates::awssts::tencent::StsClient::new(secret_id, secret_key, "ap-beijing");
let creds = client
    .get_temp_credentials(
        "frontend-upload",
        Some(r#"{"version":"2.0","statement":[]}"#),
        Some(7200),
    )
    .await?;

println!("{}", creds.expiration);
```

## 3. Use UCloud `AssumeRole`

The UCloud implementation:

1. validates the HTTPS API origin, role URN, session name, and duration
2. sorts parameters by name, concatenates each name and value plus the PrivateKey, and hashes the result with SHA1
3. sends `AssumeRole` to the configured UCloud API origin with a 30-second request timeout
4. validates `RetCode`, required credential fields, and the RFC 3339 expiration

The PrivateKey is used only as signing input and is never added to the request URL.

## 4. Use the higher-level wrapper when you want caching and provider dispatch

If you want provider dispatch and Redis caching for Aliyun or UCloud credentials, move up to `aws::sts_service::CosService`.

---

## Key points and gotchas

- Aliyun, Tencent, and UCloud use different request-signing schemes and response shapes.
- UCloud's IAM API PublicKey/PrivateKey is separate from the US3 Token used by an S3 client.
- Never log the signed URL, PrivateKey, or returned temporary credentials.
- The current Aliyun client builds a reqwest client with `danger_accept_invalid_certs(true)`, which is a security-sensitive implementation detail you should review before production use.
- The module is low-level: it gives you credentials and provider responses, not a full policy-management or upload-flow abstraction.

---

## Roadmap

Useful next improvements:

1. Make HTTP client configuration injectable.
2. Remove or gate insecure certificate-acceptance behavior in the Aliyun client.
3. Add typed policy builders instead of raw JSON strings.
4. Add more docs.rs examples for end-to-end browser/mobile upload flows.
