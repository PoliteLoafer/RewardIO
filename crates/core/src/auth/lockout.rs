use time::{Duration, OffsetDateTime};

/// Sign-in attempts for one login since its last success.
///
/// Attempts are counted for every login typed, whether or not an account has it, so a lockout
/// does not reveal which logins exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoginAttempts {
    pub failures: u32,
    pub locked_until: Option<OffsetDateTime>,
}

impl LoginAttempts {
    /// The attempts as if the last one had not been made, for one that ended before the password
    /// was checked (the server was busy).
    ///
    /// The lock goes too. Once a login has been locked, attempts are let in one at a time, so the
    /// lock is the withdrawn attempt's own; before that, fewer attempts are left than a lock needs.
    #[must_use]
    pub fn withdraw_one(self) -> Self {
        Self {
            failures: self.failures.saturating_sub(1),
            locked_until: None,
        }
    }
}

/// Whether something that is limited may happen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Allowed,
    Locked { until: OffsetDateTime },
}

/// Throttles password guessing per login.
///
/// Every attempt is counted before the password is checked, and a success resets the count. From
/// the `free_attempts`-th attempt on, each attempt locks the login for `base_lockout`, doubling
/// each time up to `max_lockout`. The lock is temporary, so an attacker cannot block an account
/// for good (OWASP Authentication Cheat Sheet, "Account Lockout").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockoutPolicy {
    pub free_attempts: u32,
    pub base_lockout: Duration,
    pub max_lockout: Duration,
}

impl LockoutPolicy {
    /// 5 attempts, then 30 seconds doubling up to 15 minutes: about a hundred guesses a day.
    pub const DEFAULT: Self = Self {
        free_attempts: 5,
        base_lockout: Duration::seconds(30),
        max_lockout: Duration::minutes(15),
    };

    /// Decides on a new attempt and returns the attempts to store.
    #[must_use]
    pub fn admit(&self, current: LoginAttempts, now: OffsetDateTime) -> (Admission, LoginAttempts) {
        if let Some(until) = current.locked_until
            && until > now
        {
            return (Admission::Locked { until }, current);
        }

        let failures = current.failures.saturating_add(1);
        let attempts = LoginAttempts {
            failures,
            locked_until: self.lockout(failures).map(|lockout| now + lockout),
        };
        (Admission::Allowed, attempts)
    }

    fn lockout(&self, failures: u32) -> Option<Duration> {
        let doublings = failures.checked_sub(self.free_attempts)?;
        // 2^16 times the base lockout is far beyond any sensible maximum, so it stops there.
        let factor = 1_i32 << doublings.min(16);
        Some(
            self.base_lockout
                .saturating_mul(factor)
                .min(self.max_lockout),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn attempts(failures: u32) -> LoginAttempts {
        LoginAttempts {
            failures,
            locked_until: None,
        }
    }

    #[test]
    fn first_attempts_are_free() {
        let policy = LockoutPolicy::DEFAULT;

        let (admission, stored) = policy.admit(attempts(3), NOW);

        assert_eq!(admission, Admission::Allowed);
        assert_eq!(stored, attempts(4));
    }

    #[test]
    fn fifth_attempt_is_allowed_and_locks_for_30_seconds() {
        let policy = LockoutPolicy::DEFAULT;

        let (admission, stored) = policy.admit(attempts(4), NOW);

        assert_eq!(admission, Admission::Allowed);
        assert_eq!(stored.failures, 5);
        assert_eq!(stored.locked_until, Some(NOW + Duration::seconds(30)));
    }

    #[test]
    fn locked_login_is_refused_and_not_counted() {
        let policy = LockoutPolicy::DEFAULT;
        let locked = LoginAttempts {
            failures: 5,
            locked_until: Some(NOW + Duration::seconds(30)),
        };

        let (admission, stored) = policy.admit(locked, NOW + Duration::seconds(29));

        assert_eq!(
            admission,
            Admission::Locked {
                until: NOW + Duration::seconds(30)
            }
        );
        assert_eq!(stored, locked);
    }

    #[test]
    fn a_withdrawn_attempt_leaves_no_trace() {
        let policy = LockoutPolicy::DEFAULT;

        let (_, locked) = policy.admit(attempts(4), NOW);

        assert!(locked.locked_until.is_some());
        assert_eq!(locked.withdraw_one(), attempts(4));
        assert_eq!(attempts(0).withdraw_one(), attempts(0));
    }

    #[test]
    fn lockout_doubles_up_to_the_maximum() {
        let policy = LockoutPolicy::DEFAULT;
        let lock_after = |failures| policy.admit(attempts(failures), NOW).1.locked_until;

        assert_eq!(lock_after(5), Some(NOW + Duration::seconds(60)));
        assert_eq!(lock_after(6), Some(NOW + Duration::seconds(120)));
        assert_eq!(lock_after(9), Some(NOW + Duration::minutes(15)));
        assert_eq!(lock_after(u32::MAX), Some(NOW + Duration::minutes(15)));
    }
}
