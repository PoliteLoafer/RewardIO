use crate::domain::login_attempts::Admission;
use crate::domain::token::TokenHash;
use crate::domain::user::UserId;
use time::{Duration, OffsetDateTime};

/// The period [`EmailLinkPolicy::per_day`] counts over. No link lives longer, so links older
/// than this can be deleted.
pub const EMAIL_LINK_WINDOW: Duration = Duration::days(1);

/// What a link sent by email lets its holder do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkPurpose {
    /// Confirms that the user receives mail at their address.
    VerifyEmail,
    /// Sets a new password without the old one.
    ResetPassword,
}

impl LinkPurpose {
    /// How long a link works. A reset link is short-lived because it gives the account away
    /// (OWASP Forgot Password Cheat Sheet).
    #[must_use]
    pub fn lifetime(self) -> Duration {
        match self {
            Self::VerifyEmail => Duration::hours(24),
            Self::ResetPassword => Duration::hours(1),
        }
    }
}

/// A link sent by email, as stored. The token itself went out in the email; only its hash is
/// kept, so a leaked table opens no link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailLink {
    pub token_hash: TokenHash,
    pub user_id: UserId,
    pub purpose: LinkPurpose,
    /// The address the link went to. The link proves only that one, so it stops working if the
    /// user's address is no longer this.
    pub email: String,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

impl EmailLink {
    #[must_use]
    pub fn is_live(&self, now: OffsetDateTime) -> bool {
        now < self.expires_at
    }
}

/// Limits the links of one purpose sent to one user, so that nobody can use the service to
/// flood a mailbox, whatever addresses they send the requests from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmailLinkPolicy {
    /// The shortest time between two emails.
    pub min_interval: Duration,
    /// At most this many emails in [`EMAIL_LINK_WINDOW`]; at least 1.
    pub per_day: usize,
}

impl EmailLinkPolicy {
    /// One email a minute and five a day: enough for a person who lost one, too few to be a
    /// nuisance.
    pub const DEFAULT: Self = Self {
        min_interval: Duration::minutes(1),
        per_day: 5,
    };

    /// Decides whether another link may be sent at `now`, given when the earlier ones were
    /// created. Links older than [`EMAIL_LINK_WINDOW`] do not count.
    #[must_use]
    pub fn admit(&self, sent: &[OffsetDateTime], now: OffsetDateTime) -> Admission {
        let mut recent: Vec<OffsetDateTime> = sent
            .iter()
            .copied()
            .filter(|created_at| *created_at > now - EMAIL_LINK_WINDOW)
            .collect();
        recent.sort_unstable();

        let after_interval = recent
            .last()
            .map(|last| *last + self.min_interval)
            .filter(|until| *until > now);
        // With the daily limit reached, the next email may go once enough of them leave the
        // window to make room for it.
        let after_daily_limit = recent
            .len()
            .checked_sub(self.per_day)
            .and_then(|index| recent.get(index))
            .map(|created_at| *created_at + EMAIL_LINK_WINDOW);

        match after_interval.max(after_daily_limit) {
            Some(until) => Admission::Locked { until },
            None => Admission::Allowed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn ago(minutes: i64) -> OffsetDateTime {
        NOW - Duration::minutes(minutes)
    }

    #[test]
    fn the_first_email_is_allowed() {
        assert_eq!(EmailLinkPolicy::DEFAULT.admit(&[], NOW), Admission::Allowed);
    }

    #[test]
    fn a_second_email_waits_a_minute() {
        let policy = EmailLinkPolicy::DEFAULT;
        let sent = [NOW - Duration::seconds(20)];

        assert_eq!(
            policy.admit(&sent, NOW),
            Admission::Locked {
                until: NOW + Duration::seconds(40)
            }
        );
        assert_eq!(
            policy.admit(&sent, NOW + Duration::seconds(40)),
            Admission::Allowed
        );
    }

    #[test]
    fn the_sixth_email_of_a_day_waits_until_the_first_is_a_day_old() {
        let policy = EmailLinkPolicy::DEFAULT;
        let sent = [ago(600), ago(500), ago(400), ago(300), ago(200)];

        assert_eq!(
            policy.admit(&sent, NOW),
            Admission::Locked {
                until: ago(600) + Duration::days(1)
            }
        );
        // Order does not matter.
        let mut shuffled = sent;
        shuffled.reverse();
        assert_eq!(policy.admit(&shuffled, NOW), policy.admit(&sent, NOW));
    }

    #[test]
    fn emails_older_than_a_day_do_not_count() {
        let policy = EmailLinkPolicy::DEFAULT;
        let old = NOW - Duration::days(1);

        assert_eq!(policy.admit(&[old; 10], NOW), Admission::Allowed);
    }

    #[test]
    fn the_later_of_both_limits_wins() {
        let policy = EmailLinkPolicy {
            min_interval: Duration::hours(2),
            per_day: 2,
        };
        let sent = [ago(23 * 60), ago(30)];

        // The daily limit frees up in an hour, the interval in an hour and a half.
        assert_eq!(
            policy.admit(&sent, NOW),
            Admission::Locked { until: ago(-90) }
        );
    }

    #[test]
    fn no_link_outlives_the_window() {
        for purpose in [LinkPurpose::VerifyEmail, LinkPurpose::ResetPassword] {
            assert!(purpose.lifetime() <= EMAIL_LINK_WINDOW, "{purpose:?}");
        }
    }

    #[test]
    fn a_link_works_until_it_expires() {
        let link = EmailLink {
            token_hash: TokenHash([1; 32]),
            user_id: UserId(1),
            purpose: LinkPurpose::ResetPassword,
            email: "alice@example.com".to_string(),
            created_at: NOW,
            expires_at: NOW + LinkPurpose::ResetPassword.lifetime(),
        };

        assert!(link.is_live(NOW + Duration::minutes(59)));
        assert!(!link.is_live(NOW + Duration::hours(1)));
    }
}
