//! Sends the emails with links over SMTP.

use async_trait::async_trait;
use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::transport::smtp::extension::ClientId;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use rewardio_core::auth::{Email, LinkPurpose, MailError, Mailer, SecretToken};
use std::fmt;
use std::time::Duration;

/// How long one delivery may take in all before it is given up. It is shorter than the first
/// retry of `DeliveryPolicy`, so an email is never sent twice at once.
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(20);

/// Where the emails go out through, who they are from, and where their links point.
pub struct MailSettings {
    /// `smtp://host:port` sends in plain text (only for a local mail catcher such as Mailpit);
    /// `smtp://user:password@host:587?tls=required` uses STARTTLS and
    /// `smtps://user:password@host:465` TLS. It holds the SMTP password.
    pub smtp_url: String,
    /// The `From` mailbox, e.g. `RewardIO <no-reply@example.com>`.
    pub from: String,
    /// The address of the site the links open, e.g. `https://rewardio.example`. It comes from
    /// the settings, never from a request, so nobody can make the links point elsewhere.
    pub public_url: String,
}

// Written by hand: the SMTP URL holds the password (M-PUBLIC-DEBUG).
impl fmt::Debug for MailSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailSettings")
            .field("smtp_url", &"<redacted>")
            .field("from", &self.from)
            .field("public_url", &self.public_url)
            .finish()
    }
}

/// Composes the emails and hands them to an SMTP server.
pub struct SmtpMailer {
    from: Mailbox,
    public_url: String,
    transport: AsyncSmtpTransport<Tokio1Executor>,
    timeout: Duration,
}

impl SmtpMailer {
    /// Checks the settings. The server is contacted only when there is an email to send.
    ///
    /// # Errors
    ///
    /// Returns a message if the SMTP URL, the sender or the public URL is malformed.
    pub fn new(settings: &MailSettings) -> Result<Self, String> {
        let from: Mailbox = settings
            .from
            .parse()
            .map_err(|error| format!("MAIL_FROM is not a valid mailbox: {error}"))?;
        let public_url = parse_public_url(&settings.public_url)?;
        if !is_encrypted(&settings.smtp_url) {
            tracing::warn!(
                "SMTP_URL sends mail without TLS: use it only with a local mail catcher"
            );
        }

        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(&settings.smtp_url)
            // The error describes what is wrong, never the URL itself.
            .map_err(|error| format!("SMTP_URL is not valid: {error}"))?
            // Introduces itself by the sender's domain; lettre would say "localhost", which some
            // mail servers refuse.
            .hello_name(ClientId::Domain(from.email.domain().to_string()))
            .build();

        Ok(Self {
            from,
            public_url,
            transport,
            timeout: DELIVERY_TIMEOUT,
        })
    }

    fn compose(
        &self,
        to: &Email,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<Message, MailError> {
        // An `Address`, not a `Mailbox`: the whole text is the address, never a display name with
        // another address behind it.
        let to: Address = to
            .as_str()
            .parse()
            .map_err(|error| MailError::Rejected(format!("recipient is not valid: {error}")))?;
        let (subject, body) = render(&self.public_url, purpose, token);
        Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body)
            .map_err(|error| MailError::Rejected(format!("email could not be built: {error}")))
    }
}

// Written by hand: the transport holds the SMTP password.
impl fmt::Debug for SmtpMailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpMailer")
            .field("from", &self.from)
            .field("public_url", &self.public_url)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send_link(
        &self,
        to: &Email,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<(), MailError> {
        let message = self.compose(to, purpose, token)?;
        // The timeout is around the whole exchange: lettre's own covers only the connection, so a
        // server that accepts it and then says nothing would hold the caller forever.
        match tokio::time::timeout(self.timeout, self.transport.send(message)).await {
            Ok(Ok(_accepted)) => Ok(()),
            Ok(Err(error)) if error.is_permanent() => Err(MailError::Rejected(error.to_string())),
            Ok(Err(error)) => Err(MailError::Unavailable(error.to_string())),
            Err(_elapsed) => Err(MailError::Unavailable(format!(
                "no answer within {} s",
                self.timeout.as_secs()
            ))),
        }
    }
}

/// The subject and plain-text body of an email. The token goes after `#`, which browsers never
/// send to a server, so it stays out of access logs and `Referer` headers; the page reads it.
fn render(public_url: &str, purpose: LinkPurpose, token: &SecretToken) -> (String, String) {
    let lifetime = describe(purpose.lifetime());
    let token = token.encode();
    match purpose {
        LinkPurpose::VerifyEmail => (
            "Confirm your email address".to_string(),
            format!(
                "Hello,\n\n\
                 Please confirm that this is your email address for RewardIO by opening this \
                 link:\n\n\
                 {public_url}/verify-email#token={token}\n\n\
                 The link works for {lifetime}. If you did not create a RewardIO account, you \
                 can ignore this email.\n"
            ),
        ),
        LinkPurpose::ResetPassword => (
            "Reset your password".to_string(),
            format!(
                "Hello,\n\n\
                 Someone asked to reset the password of the RewardIO account with this email \
                 address. To choose a new password, open this link:\n\n\
                 {public_url}/reset-password#token={token}\n\n\
                 The link works once, for {lifetime}. If it was not you, ignore this email: \
                 your password stays as it is.\n"
            ),
        ),
    }
}

/// "1 hour", "24 hours" or "30 minutes".
fn describe(duration: time::Duration) -> String {
    let minutes = duration.whole_minutes();
    match (minutes % 60, minutes / 60) {
        (0, 1) => "1 hour".to_string(),
        (0, hours) => format!("{hours} hours"),
        _ => format!("{minutes} minutes"),
    }
}

/// Checks the site's address and drops a trailing `/`.
fn parse_public_url(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    match host {
        Some(host)
            if !host.is_empty()
                && !host.contains(['?', '#'])
                && !host.chars().any(|c| c.is_whitespace() || c.is_control()) =>
        {
            Ok(url.to_string())
        }
        _ => Err(
            "PUBLIC_URL must be an http:// or https:// address without a query or fragment"
                .to_string(),
        ),
    }
}

/// Whether the URL makes lettre use TLS for the whole session. `tls=opportunistic` does not
/// count: a man in the middle can turn it off.
fn is_encrypted(smtp_url: &str) -> bool {
    smtp_url.starts_with("smtps://") || smtp_url.ends_with("?tls=required")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    const SITE: &str = "https://rewardio.example";

    fn email(address: &str) -> Email {
        Email::parse(address).unwrap()
    }

    fn mailer(smtp_url: &str) -> SmtpMailer {
        SmtpMailer::new(&settings(
            smtp_url,
            "RewardIO <no-reply@rewardio.example>",
            SITE,
        ))
        .unwrap()
    }

    fn settings(smtp_url: &str, from: &str, public_url: &str) -> MailSettings {
        MailSettings {
            smtp_url: smtp_url.to_string(),
            from: from.to_string(),
            public_url: public_url.to_string(),
        }
    }

    #[test]
    fn verification_email_links_to_the_verify_page() {
        let token = SecretToken::generate().unwrap();

        let (subject, body) = render(SITE, LinkPurpose::VerifyEmail, &token);

        assert_eq!(subject, "Confirm your email address");
        let link = format!(
            "https://rewardio.example/verify-email#token={}",
            token.encode()
        );
        assert!(body.contains(&link), "{body}");
        assert!(body.contains("works for 24 hours"), "{body}");
    }

    #[test]
    fn reset_email_links_to_the_reset_page() {
        let token = SecretToken::generate().unwrap();

        let (subject, body) = render(SITE, LinkPurpose::ResetPassword, &token);

        assert_eq!(subject, "Reset your password");
        let link = format!(
            "https://rewardio.example/reset-password#token={}",
            token.encode()
        );
        assert!(body.contains(&link), "{body}");
        assert!(body.contains("works once, for 1 hour"), "{body}");
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(describe(time::Duration::hours(1)), "1 hour");
        assert_eq!(describe(time::Duration::hours(24)), "24 hours");
        assert_eq!(describe(time::Duration::minutes(30)), "30 minutes");
    }

    #[test]
    fn public_url_rules() {
        assert_eq!(
            parse_public_url("https://rewardio.example/").unwrap(),
            "https://rewardio.example"
        );
        assert_eq!(
            parse_public_url("http://localhost:5173").unwrap(),
            "http://localhost:5173"
        );
        for invalid in [
            "",
            "rewardio.example",
            "ftp://rewardio.example",
            "https://",
            "https://rewardio.example/?a=b",
            "https://rewardio.example/#x",
            "https://rewardio .example",
        ] {
            parse_public_url(invalid).unwrap_err();
        }
    }

    #[test]
    fn tls_is_recognised() {
        assert!(is_encrypted("smtps://user:pw@mail.example:465"));
        assert!(is_encrypted("smtp://user:pw@mail.example:587?tls=required"));
        assert!(!is_encrypted("smtp://mailpit:1025"));
        assert!(!is_encrypted("smtp://mail.example:587?tls=opportunistic"));
    }

    #[test]
    fn malformed_settings_are_refused() {
        let from = "RewardIO <no-reply@rewardio.example>";

        let bad_from = SmtpMailer::new(&settings("smtp://localhost:1025", "nobody", SITE));
        let bad_site = SmtpMailer::new(&settings("smtp://localhost:1025", from, "rewardio"));
        let bad_smtp = SmtpMailer::new(&settings("ftp://localhost", from, SITE));

        assert!(bad_from.unwrap_err().starts_with("MAIL_FROM"));
        assert!(bad_site.unwrap_err().starts_with("PUBLIC_URL"));
        assert!(bad_smtp.unwrap_err().starts_with("SMTP_URL"));
    }

    #[test]
    fn composed_email_has_the_addresses_and_subject() {
        let token = SecretToken::generate().unwrap();

        let message = mailer("smtp://localhost:1025")
            .compose(
                &email("alice@example.com"),
                LinkPurpose::VerifyEmail,
                &token,
            )
            .unwrap();
        let text = String::from_utf8(message.formatted()).unwrap();

        assert!(text.contains("To: alice@example.com\r\n"), "{text}");
        assert!(
            text.contains("From: RewardIO <no-reply@rewardio.example>\r\n"),
            "{text}"
        );
        assert!(
            text.contains("Subject: Confirm your email address\r\n"),
            "{text}"
        );
        // The link line is longer than 76 characters, so the body is quoted-printable, which
        // mail clients decode; `render` is tested for the text itself.
        assert!(
            text.contains("Content-Transfer-Encoding: quoted-printable\r\n"),
            "{text}"
        );
    }

    #[test]
    fn the_recipient_is_exactly_the_address_of_the_account() {
        let mailer = mailer("smtp://localhost:1025");
        let token = SecretToken::generate().unwrap();

        // Every address the domain accepts, the mail library accepts too, and reads the same way.
        for address in [
            "alice@example.com",
            "first.last+tag@mail.example.co.uk",
            "o'brien@example.com",
            "!#$%&'*+-/=?^_`{|}~@example.com",
            "a@xn--e1afmkfd.example",
        ] {
            let message = mailer
                .compose(&email(address), LinkPurpose::VerifyEmail, &token)
                .unwrap();

            let recipients: Vec<String> = message
                .envelope()
                .to()
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(recipients, [address]);
        }
    }

    /// Runs a mail server that greets each connection with `greeting`, if any, and then says
    /// nothing. Returns its URL.
    async fn silent_server(greeting: Option<&'static str>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut stream, _)) = listener.accept().await {
                if let Some(greeting) = greeting {
                    stream.write_all(greeting.as_bytes()).await.unwrap();
                }
                open.push(stream);
            }
        });
        format!("smtp://{address}")
    }

    async fn send(mailer: &SmtpMailer) -> Result<(), MailError> {
        let token = SecretToken::generate().unwrap();
        mailer
            .send_link(
                &email("alice@example.com"),
                LinkPurpose::VerifyEmail,
                &token,
            )
            .await
    }

    #[tokio::test]
    async fn a_server_that_never_answers_does_not_hold_the_sender() {
        let mut mailer = mailer(&silent_server(None).await);
        mailer.timeout = Duration::from_millis(50);

        let result = send(&mailer).await;

        assert!(
            matches!(result, Err(MailError::Unavailable(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn a_refusal_is_final_and_a_temporary_failure_is_not() {
        let refusing = mailer(&silent_server(Some("554 No service here\r\n")).await);
        let busy = mailer(&silent_server(Some("421 Try again later\r\n")).await);

        let refused = send(&refusing).await;
        let postponed = send(&busy).await;

        assert!(
            matches!(refused, Err(MailError::Rejected(_))),
            "{refused:?}"
        );
        assert!(
            matches!(postponed, Err(MailError::Unavailable(_))),
            "{postponed:?}"
        );
    }

    #[test]
    fn debug_hides_the_smtp_password() {
        let settings = settings("smtps://user:smtp-secret@mail.example", "a@b.example", SITE);

        let debug = format!("{settings:?}");

        assert!(!debug.contains("smtp-secret"), "leaked: {debug}");
    }
}
