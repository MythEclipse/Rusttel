use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::hash::PasswordHash;
use laravel::inertia::{self, Inertia, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::config::services::Auth as AuthConfig;
use crate::http::handlers::ui;
use crate::models::User;

/// Whether Google OAuth credentials are configured for dashboard sign-in.
pub fn google_enabled() -> bool {
    laravel::config().social.client("google").is_some()
}

/// Checks a Google account against the `GOOGLE_ALLOWED_EMAILS` allowlist. Matching is
/// case-insensitive; entries of the form `*@domain` allow every account in that domain.
/// An unset or empty allowlist denies everyone.
pub fn is_allowed_email(email: &str) -> bool {
    let email = email.trim().to_ascii_lowercase();
    let Some(entries) = laravel::config().section::<AuthConfig>().google_allowed_emails.clone() else {
        return false;
    };

    entries
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            let entry = entry.to_ascii_lowercase();
            if entry == email {
                return true;
            }
            entry
                .strip_prefix("*@")
                .is_some_and(|domain| email.rsplit_once('@').is_some_and(|(_, host)| host == domain))
        })
}

#[laravel::auth::page(login)]
pub async fn show_login() -> Page {
    inertia::render(
        "auth/Login",
        props! {
            googleEnabled => google_enabled(),
            version => env!("CARGO_PKG_VERSION"),
            storageMode => super::tiering::storage_mode(),
        },
    )
}

pub async fn redirect() -> laravel::Result<Redirect> {
    social::redirect(Provider::GOOGLE)
}

pub async fn callback(auth: Auth<User>) -> laravel::Result<Redirect> {
    let profile = match social::user(Provider::GOOGLE).await {
        Ok(profile) => profile,
        Err(social::Error::Denied) => {
            return Ok(Redirect::to("/login").with("status", "Google sign-in was cancelled."));
        }
        Err(social::Error::NotConfigured(_)) => {
            return Ok(Redirect::to("/login").with("status", "Google sign-in is not configured."));
        }
        Err(error) => return Err(error.into()),
    };

    let Some(email) = profile.verified_email().map(str::to_ascii_lowercase) else {
        return Ok(Redirect::to("/login").with("status", "Google did not return a verified email address."));
    };

    if !is_allowed_email(&email) {
        return Ok(Redirect::to("/login").with("status", "This Google account is not on the allowlist."));
    }

    let user = find_or_create_user(&profile, &email).await?;
    auth.login(&user).remember(true).await?;

    Ok(Redirect::intended(ui::overview, ()))
}

pub async fn logout(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;
    inertia.clear_history();

    Ok(Redirect::to("/login"))
}

async fn find_or_create_user(profile: &social::User, email: &str) -> laravel::Result<User> {
    let linked = User::first_where(User::provider.eq(Provider::GOOGLE) & User::provider_id.eq(&profile.id)).await?;

    if let Some(mut user) = linked {
        let name = profile.name.clone().unwrap_or_else(|| user.name.clone());
        let avatar = profile.avatar.clone();
        update!(user { name, avatar }).await?;
        if let Some(fresh) = User::find(user.id).await? {
            return Ok(fresh);
        }
        return Ok(user);
    }

    if let Some(mut user) = User::first_where(User::email.eq(email)).await? {
        let name = profile.name.clone().unwrap_or_else(|| user.name.clone());
        let avatar = profile.avatar.clone();
        if user.email_verified_at.is_none() {
            update!(user {
                password: None::<PasswordHash>,
                email_verified_at: laravel::now(),
                provider: Some(Provider::GOOGLE),
                provider_id: Some(profile.id.clone()),
                name,
                avatar
            })
            .await?;
        } else if user.provider.is_none() {
            update!(user {
                provider: Some(Provider::GOOGLE),
                provider_id: Some(profile.id.clone()),
                name,
                avatar
            })
            .await?;
        } else {
            update!(user { name, avatar }).await?;
        }
        if let Some(fresh) = User::find(user.id).await? {
            return Ok(fresh);
        }
        return Ok(user);
    }

    let name = profile.name.clone().unwrap_or_else(|| email.to_string());
    let avatar = profile.avatar.clone();
    create!(User {
        name,
        email,
        email_verified_at: laravel::now(),
        provider: Some(Provider::GOOGLE),
        provider_id: Some(profile.id.clone()),
        avatar,
    })
    .await
}
