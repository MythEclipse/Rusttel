use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

/// Dashboard authentication settings. Google OAuth client credentials are read by the
/// framework's `social` section from `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`; this
/// section holds the account allowlist.
#[derive(Debug, Clone, Section)]
pub struct Auth {
    /// Comma-separated Google accounts allowed to sign in, e.g. `alice@example.com,bob@example.com`.
    /// Entries of the form `*@domain` allow every account in that domain. When empty, nobody
    /// can sign in.
    #[env("GOOGLE_ALLOWED_EMAILS")]
    pub google_allowed_emails: Option<String>,
}
