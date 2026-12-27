//! Work that runs next to the requests, until the server shuts down.

use rewardio_core::auth::AuthService;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Expired sessions and links, old emails and stale sign-in attempts are deleted this often.
const PURGE_INTERVAL: Duration = Duration::from_mins(10);

/// How often the queue is checked for emails to send, which is how long one may wait there.
const EMAIL_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How long a shutdown waits for work under way. An email that is cut off is sent again by the next
/// start, so nothing is lost by not waiting longer. `docker stop` allows 10 seconds in all.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// The running background work.
#[derive(Debug, Default)]
pub struct Background {
    tasks: TaskTracker,
    stop: CancellationToken,
}

impl Background {
    /// The tracker for work that a request leaves behind.
    #[must_use]
    pub fn tasks(&self) -> TaskTracker {
        self.tasks.clone()
    }

    /// Starts deleting expired auth records and sending queued emails.
    pub fn start(&self, auth: &Arc<AuthService>) {
        self.tasks.spawn(purge(Arc::clone(auth), self.stop.clone()));
        self.tasks
            .spawn(deliver_emails(Arc::clone(auth), self.stop.clone()));
    }

    /// Lets the work under way finish, for a few seconds at most.
    pub async fn shut_down(self) {
        self.stop.cancel();
        self.tasks.close();
        if tokio::time::timeout(SHUTDOWN_GRACE, self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("background work did not finish in time");
        }
    }
}

async fn purge(auth: Arc<AuthService>, stop: CancellationToken) {
    let mut interval = interval(PURGE_INTERVAL);
    while tick(&mut interval, &stop).await {
        if let Err(error) = auth.purge_expired().await {
            tracing::warn!(error = %error, "could not purge expired auth records");
        }
    }
}

async fn deliver_emails(auth: Arc<AuthService>, stop: CancellationToken) {
    let mut interval = interval(EMAIL_POLL_INTERVAL);
    while tick(&mut interval, &stop).await {
        // Goes on without a pause while there are emails to send.
        while !stop.is_cancelled() {
            match auth.deliver_next_email().await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    tracing::warn!(error = %error, "could not work off the email queue");
                    break;
                }
            }
        }
    }
}

fn interval(period: Duration) -> tokio::time::Interval {
    let mut interval = tokio::time::interval(period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

/// Waits for the next tick. Returns `false` when it is time to stop.
async fn tick(interval: &mut tokio::time::Interval, stop: &CancellationToken) -> bool {
    tokio::select! {
        () = stop.cancelled() => false,
        _ = interval.tick() => true,
    }
}
