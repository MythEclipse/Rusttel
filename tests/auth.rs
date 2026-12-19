use laravel::auth::social::{self, Provider};
use laravel::testing::prelude::*;

use app::testing::with_google;

#[laravel::test(app = with_google)]
async fn guest_is_redirected_to_login(app: Application) {
    app.get("/").await.assert_redirect_to("/login");
    app.get("/login").await.assert_ok();
}

#[laravel::test(app = with_google)]
async fn allowlisted_google_account_signs_in(app: Application) {
    let social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-allowed")
            .name("Allowed User")
            .verified_email("allowed@example.com"),
    );

    app.get("/auth/google/redirect").await.assert_redirect();
    social.assert_redirected(Provider::GOOGLE);

    let response = app.get("/auth/google/callback").await;
    response.assert_redirect_to("/");
    response.assert_authenticated();

    app.get("/").with_cookies_from(&response).await.assert_ok();
    app.assert_database_has(
        "users",
        json!({
            "email": "allowed@example.com",
            "provider": "google",
            "provider_id": "google-allowed",
        }),
    )
    .await;
}

#[laravel::test(app = with_google)]
async fn domain_allowlist_matches_any_verified_account_in_domain(app: Application) {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-member")
            .name("Team Member")
            .verified_email("member@team.example"),
    );

    let response = app.get("/auth/google/callback").await;
    response.assert_redirect_to("/");
    response.assert_authenticated();
}

#[laravel::test(app = with_google)]
async fn unlisted_google_account_is_rejected(app: Application) {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-intruder")
            .name("Intruder")
            .verified_email("intruder@example.com"),
    );

    let response = app.get("/auth/google/callback").await;
    response.assert_redirect_to("/login");
    response.assert_guest();
    app.assert_database_missing("users", json!({ "email": "intruder@example.com" }))
        .await;
}

#[laravel::test(app = with_google)]
async fn unverified_google_email_is_rejected(app: Application) {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-unverified").unverified_email("allowed@example.com"),
    );

    let response = app.get("/auth/google/callback").await;
    response.assert_redirect_to("/login");
    response.assert_guest();
}

#[laravel::test(app = with_google)]
async fn logout_ends_the_session(app: Application) {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-logout")
            .name("Allowed User")
            .verified_email("allowed@example.com"),
    );

    let login = app.get("/auth/google/callback").await;
    let logout = app.post("/logout").with_cookies_from(&login).await;
    logout.assert_redirect_to("/login");
    logout.assert_guest();
}

#[laravel::test]
async fn dashboard_stays_open_without_google_credentials(app: Application) {
    app.get("/").await.assert_ok();
}
