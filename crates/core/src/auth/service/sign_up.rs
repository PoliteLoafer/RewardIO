use super::{AUDIT, AuthService};
use crate::auth::account::{NewAccount, SignUp, User, UserRole};
use crate::auth::error::AuthError;
use crate::error::StoreError;

impl AuthService {
    /// Creates an account and queues an email with a link to verify the address. It does not sign
    /// the user in.
    ///
    /// # Errors
    ///
    /// [`AuthError::AlreadyExists`] for a taken login or email, [`AuthError::Busy`] when hashing is
    /// at capacity.
    pub async fn sign_up(&self, request: SignUp) -> Result<User, AuthError> {
        // Hashing comes before the uniqueness check (done by the storage on insert), so a taken
        // login does not answer faster than a free one.
        let password_hash = self.hasher.hash(request.password.as_password()).await?;
        // Sign-up only ever creates plain users; admins are made by hand in the database.
        let account = NewAccount {
            login: request.login,
            name: request.name,
            email: request.email,
            role: UserRole::User,
            password_hash,
        };

        match self.store.create_account(&account, self.clock.now()).await {
            Ok(user) => {
                tracing::info!(target: AUDIT, user_id = user.id.0, "account created");
                Ok(user)
            }
            Err(StoreError::Conflict(_)) => Err(AuthError::AlreadyExists),
            Err(error) => Err(error.into()),
        }
    }
}
