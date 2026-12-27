use super::account::{Email, UserId};
use super::lockout::Admission;
use super::token::SecretToken;
use async_trait::async_trait;
use std::fmt;
use time::{Duration, OffsetDateTime};

/// How long the record of an email is kept: [`EmailLimits`] looks back no further, because no link
/// lives longer.
pub const EMAIL_RETENTION: Duration = Duration::days(1);

/// What a link sent by email lets its holder do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkPurpose {
    /// Confirms that the user receives mail at their address.
    VerifyEmail,
    /// Sets a new password without the old one.
    ResetPassword,
}

impl LinkPurpose {
    /// How long a link works, counted from when it is sent. A reset link is short-lived because it
    /// gives the account away (OWASP Forgot Password Cheat Sheet).
    #[must_use]
    pub fn lifetime(self) -> Duration {
        match self {
            Self::VerifyEmail => Duration::hours(24),
            Self::ResetPassword => Duration::hours(1),
        }
    }
}

/// Limits the emails sent to one user, so that nobody can use the service to flood a mailbox,
/// whatever addresses they send the requests from.
///
/// The emails of a purpose are counted over [`LinkPurpose::lifetime`]. A request over the limit
/// therefore means that a link sent earlier still works, and someone who keeps asking for resets
/// of another person's account cannot keep that person from resetting it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmailLimits {
    /// The shortest time between two emails of one purpose.
    pub min_interval: Duration,
    /// At most this many verification emails while the first of them works; at least 1.
    pub verify_email: usize,
    /// At most this many reset emails while the first of them works; at least 1.
    pub reset_password: usize,
}

impl EmailLimits {
    /// Enough for a person who lost an email, too few to be more than a nuisance.
    pub const DEFAULT: Self = Self {
        min_interval: Duration::minutes(1),
        verify_email: 5,
        reset_password: 3,
    };

    /// Decides whether another email may be sent at `now`, given when the earlier ones of the same
    /// purpose were requested. Older ones than the purpose's lifetime do not count.
    #[must_use]
    pub fn admit(
        &self,
        purpose: LinkPurpose,
        requested: &[OffsetDateTime],
        now: OffsetDateTime,
    ) -> Admission {
        let window = purpose.lifetime();
        let max = match purpose {
            LinkPurpose::VerifyEmail => self.verify_email,
            LinkPurpose::ResetPassword => self.reset_password,
        };
        let mut recent: Vec<OffsetDateTime> = requested
            .iter()
            .copied()
            .filter(|requested_at| *requested_at > now - window)
            .collect();
        recent.sort_unstable();

        let after_interval = recent
            .last()
            .map(|last| *last + self.min_interval)
            .filter(|until| *until > now);
        // With the limit reached, the next email may go once enough of them leave the window to
        // make room for it.
        let after_window = recent
            .len()
            .checked_sub(max)
            .and_then(|index| recent.get(index))
            .map(|requested_at| *requested_at + window);

        match after_interval.max(after_window) {
            Some(until) => Admission::Locked { until },
            None => Admission::Allowed,
        }
    }
}

/// When an email that could not be delivered is tried again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliveryPolicy {
    /// The wait after the first attempt; it doubles after each further one. It must be longer than
    /// a [`Mailer`] may take, because an attempt still running then would be repeated.
    pub first_retry: Duration,
    pub max_attempts: u32,
}

impl DeliveryPolicy {
    /// Attempts at 0, 1, 3, 7, 15 and 31 minutes: past a restart of the mail server, not past the
    /// patience of the person waiting.
    pub const DEFAULT: Self = Self {
        first_retry: Duration::minutes(1),
        max_attempts: 6,
    };

    /// How long after attempt number `attempt` (from 1) the next one may start.
    #[must_use]
    pub fn retry_after(&self, attempt: u32) -> Duration {
        // 2^16 minutes is over a month, far beyond any sensible retry, so it stops there.
        self.first_retry
            .saturating_mul(1_i32 << attempt.saturating_sub(1).min(16))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EmailId(pub i64);

/// An email whose turn it is to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueEmail {
    pub id: EmailId,
    pub user_id: UserId,
    pub to: Email,
    pub purpose: LinkPurpose,
    /// Which attempt this is, from 1.
    pub attempt: u32,
}

/// How the sending of an email ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    /// Given up. The email does not count toward [`EmailLimits`], so the user can ask again.
    Failed,
}

/// Failures of a [`Mailer`]. The messages may name the mail server, never the token.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MailError {
    /// The mail server refused this email for good; sending it again would not help.
    #[error("email rejected: {0}")]
    Rejected(String),
    /// The mail server could not be reached or asked to try later.
    #[error("mail server unavailable: {0}")]
    Unavailable(String),
}

/// Sends the emails with links. The wording, the site's address and the mail server are the
/// implementation's business.
#[async_trait]
pub trait Mailer: Send + Sync + fmt::Debug {
    /// Sends `to` an email with a link for `purpose` that carries `token`, and returns once the
    /// mail server has taken it. It gives up in less than [`DeliveryPolicy::first_retry`].
    async fn send_link(
        &self,
        to: &Email,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<(), MailError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;
    const LIMITS: EmailLimits = EmailLimits::DEFAULT;

    fn ago(minutes: i64) -> OffsetDateTime {
        NOW - Duration::minutes(minutes)
    }

    #[test]
    fn the_first_email_is_allowed() {
        assert_eq!(
            LIMITS.admit(LinkPurpose::VerifyEmail, &[], NOW),
            Admission::Allowed
        );
    }

    #[test]
    fn a_second_email_waits_a_minute() {
        let sent = [NOW - Duration::seconds(20)];

        assert_eq!(
            LIMITS.admit(LinkPurpose::ResetPassword, &sent, NOW),
            Admission::Locked {
                until: NOW + Duration::seconds(40)
            }
        );
        assert_eq!(
            LIMITS.admit(
                LinkPurpose::ResetPassword,
                &sent,
                NOW + Duration::seconds(40)
            ),
            Admission::Allowed
        );
    }

    #[test]
    fn a_fourth_reset_email_waits_until_the_first_link_expires() {
        // In no particular order; the one from two hours ago is out of the window.
        let sent = [ago(10), ago(120), ago(50), ago(30)];

        assert_eq!(
            LIMITS.admit(LinkPurpose::ResetPassword, &sent, NOW),
            Admission::Locked {
                until: NOW + Duration::minutes(10)
            }
        );
        assert_eq!(
            LIMITS.admit(
                LinkPurpose::ResetPassword,
                &sent,
                NOW + Duration::minutes(10)
            ),
            Admission::Allowed
        );
    }

    #[test]
    fn verification_emails_are_counted_over_a_day() {
        let sent = [ago(60), ago(120), ago(180), ago(240), ago(300)];

        assert_eq!(
            LIMITS.admit(LinkPurpose::VerifyEmail, &sent, NOW),
            Admission::Locked {
                until: ago(300) + Duration::days(1)
            }
        );
        assert_eq!(
            LIMITS.admit(LinkPurpose::VerifyEmail, &sent[..4], NOW),
            Admission::Allowed
        );
    }

    #[test]
    fn records_are_kept_for_as_long_as_they_count() {
        for purpose in [LinkPurpose::VerifyEmail, LinkPurpose::ResetPassword] {
            assert!(purpose.lifetime() <= EMAIL_RETENTION, "{purpose:?}");
        }
    }

    #[test]
    fn retries_wait_twice_as_long_each_time() {
        let policy = DeliveryPolicy::DEFAULT;

        assert_eq!(policy.retry_after(1), Duration::minutes(1));
        assert_eq!(policy.retry_after(2), Duration::minutes(2));
        assert_eq!(policy.retry_after(5), Duration::minutes(16));
        assert_eq!(policy.retry_after(u32::MAX), Duration::minutes(65_536));
    }
}
