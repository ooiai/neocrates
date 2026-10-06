# P0 URI permission repair

Date: 2026-10-05. Scope: user-requested neocrates source repair; no publication or deployment.

## Baseline and contracts

- `src/middlewares/interceptor.rs` currently grants permission via substring matching. Lanningcloud defines `/base/users/page` and `/base/users/page_tenant_assignments` as independent actions; the longer action must not authorize the shorter one.
- Comma-separated actions are valid existing data. Preserve each explicit action, multi-role union, denial for missing/invalid-only role caches, and authorization through another valid role.
- Axum nested routers strip request URI prefixes. Authorization must use `OriginalUri.path()` when present, falling back to `request.uri().path()`. Keep ignore_urls and Basic prefix matching on their existing URI source.
- No cache/schema, HTTP-method contract, path normalization, version/dependency, or unrelated behavior changes. Current crate 0.2.1 remains unpublished by this task.

## Steps and acceptance checks

1. Add focused middleware regressions; correct the existing test that expects substring authorization. This expectation change is justified by independent action definitions and the explicitly requested security repair. Run tests against old production code to reproduce unauthorized access.
2. Change only authorization URI selection and comma-token equality. Verify flat and nested routes, query strings, cross-module isolation, longer/shorter paths, and OriginalUri fallback. Preserve anonymous 401, Basic/ignore behavior and existing role/cache tests.
3. Run the focused web-feature middleware tests and formatting/diff checks. Record source verification separately from publication, dependency update, deployment, and restricted-role live checks.

## Validation

Planned command: `cargo test --locked --offline --no-default-features --features web --lib middlewares::interceptor::tests`.

Status: local source repair and focused regression tests VERIFIED. Live defect remains open until the consuming application uses the repaired artifact and passes restricted-role verification.


### Reproduction evidence

Before the production fix, the focused command completed with 12 passed and 3 failed tests. Both substring unit checks granted unintended paths; the nested-router check returned HTTP 200 for `/base/users/page` with only `/base/users/page_tenant_assignments` permission (expected 403). Log: `/tmp/neocrates-auth-uri-red.log`. Existing role/cache, anonymous, flat router, and local ignore/Basic tests passed.


### Final source verification

- Production change: authorization uses OriginalUri.path() with request.uri().path() fallback; comma-separated actions require exact trimmed-token equality. Only the authorization check and its denial log use the full path.
- Same focused command after repair: 15 passed, 0 failed, 0 ignored; 33 unrelated tests filtered out. Nested cases also verify that an explicitly granted long path still returns 200. Log: `/tmp/neocrates-auth-uri-green.log`.
- Verified preserved behavior: comma actions, multi-role union, missing/invalid cache handling, anonymous 401, local ignore and Basic prefixes, flat routes, query strings, and absent OriginalUri fallback.
- Changed-file rustfmt check and git diff --check passed. Independent read-only review found no blocking defect.
- No commit, stage, package version change, publication, consuming-application dependency update, or deployment performed. Live restricted-role verification remains NOT_RUN; Lanningcloud defect stays open until delivery and live acceptance.
