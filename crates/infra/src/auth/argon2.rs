//! Argon2id password hashing with a pepper, computed on tokio's blocking thread pool.

use argon2::password_hash::phc::PasswordHash as PhcHash;
use argon2::password_hash::{Error as PhcError, PasswordHasher as _, PasswordVerifier as _};
use argon2::{Algorithm, Argon2, KeyId, Params, ParamsBuilder, Version};
use async_trait::async_trait;
use base64ct::{Base64, Encoding};
use rewardio_core::auth::{HashError, Password, PasswordHash, PasswordHasher, Verification};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

/// How long a request waits for a free hashing slot before the server answers "busy".
const SLOT_WAIT: Duration = Duration::from_secs(5);

/// The password of the dummy hash. It matches no account, because accounts have hashes of their
/// own; knowing it gains nothing.
const DUMMY_PASSWORD: &[u8] = b"rewardio-dummy-password";

/// The cost of one Argon2id hash. Higher costs make stolen hashes slower to crack, and every
/// sign-in slower and hungrier for memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashCost {
    pub memory_kib: u32,
    pub iterations: u32,
}

impl HashCost {
    /// 64 MiB and 3 passes: the second recommended option of RFC 9106 (section 4), with one lane.
    /// It is above OWASP's minimum of 19 MiB and 2 passes.
    pub const RECOMMENDED: Self = Self {
        memory_kib: 64 * 1024,
        iterations: 3,
    };
}

/// A secret mixed into every password hash and kept out of the database.
///
/// With it, a copy of the users table alone (a leaked backup, an SQL injection) does not allow
/// guessing passwords offline: the attacker also needs this value. Its `id` is written into each
/// hash, so the pepper can be rotated: hashes made with the previous one stay valid and are
/// replaced at the user's next sign-in.
pub struct Pepper {
    id: KeyId,
    secret: Zeroizing<Vec<u8>>,
}

impl Pepper {
    /// 256 bits, the size of the Argon2 output.
    pub const MIN_SECRET_BYTES: usize = 32;

    /// Parses `<id>:<secret>`: an id of 1 to 8 letters or digits, then the secret in standard
    /// base64 (`openssl rand -base64 32` makes one).
    ///
    /// # Errors
    ///
    /// Returns a message that names what is wrong, never the secret.
    pub fn parse(value: &str) -> Result<Self, String> {
        let (id, secret) = value
            .trim()
            .split_once(':')
            .ok_or("a pepper is written as <id>:<base64 secret>")?;

        let id_ok = (1..=Params::MAX_KEYID_LEN).contains(&id.len())
            && id.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !id_ok {
            return Err(format!(
                "a pepper id is 1 to {} letters or digits",
                Params::MAX_KEYID_LEN
            ));
        }
        let id = KeyId::new(id.as_bytes()).map_err(|error| error.to_string())?;

        let secret = Zeroizing::new(
            Base64::decode_vec(secret)
                .map_err(|_invalid| "a pepper secret must be base64".to_string())?,
        );
        if secret.len() < Self::MIN_SECRET_BYTES {
            return Err(format!(
                "a pepper secret must be at least {} bytes",
                Self::MIN_SECRET_BYTES
            ));
        }

        Ok(Self { id, secret })
    }
}

// Written by hand so the secret never reaches logs (M-PUBLIC-DEBUG).
impl fmt::Debug for Pepper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pepper")
            .field("id", &String::from_utf8_lossy(self.id.as_bytes()))
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// Hashes and checks passwords with Argon2id, keyed with a pepper.
///
/// At most `max_concurrent` hashes run at once, on the blocking thread pool, so sign-ins can
/// neither stall the async runtime nor use more than `max_concurrent × memory_kib` of memory.
/// A request that waits longer than [`SLOT_WAIT`] for a slot gets [`HashError::Busy`].
#[derive(Debug)]
pub struct Argon2Hasher {
    inner: Arc<Inner>,
    slots: Arc<Semaphore>,
}

#[derive(Debug)]
struct Inner {
    current: Pepper,
    previous: Option<Pepper>,
    params: Params,
    dummy_hash: String,
}

impl Argon2Hasher {
    /// Builds the hasher. It computes one hash for [`PasswordHasher::verify_dummy`], so call it
    /// at startup, not while serving requests.
    ///
    /// # Errors
    ///
    /// Returns an error if the cost is out of Argon2's range, or both peppers have the same id.
    pub fn new(
        current: Pepper,
        previous: Option<Pepper>,
        cost: HashCost,
        max_concurrent: usize,
    ) -> Result<Self, HashError> {
        if previous
            .as_ref()
            .is_some_and(|previous| previous.id.as_bytes() == current.id.as_bytes())
        {
            // Hashes name their pepper by id: two secrets under one id would make every hash
            // of one of them fail to verify.
            return Err(HashError::Failed(
                "the previous pepper needs an id of its own".to_string(),
            ));
        }
        let params = ParamsBuilder::new()
            .m_cost(cost.memory_kib)
            .t_cost(cost.iterations)
            .p_cost(1)
            .keyid(current.id)
            .build()
            .map_err(failed)?;
        let mut inner = Inner {
            current,
            previous,
            params,
            dummy_hash: String::new(),
        };
        inner.dummy_hash = inner.hash(DUMMY_PASSWORD)?.as_str().to_string();

        Ok(Self {
            inner: Arc::new(inner),
            slots: Arc::new(Semaphore::new(max_concurrent.max(1))),
        })
    }

    /// Runs `job` on the blocking pool once a slot is free.
    async fn run<T, F>(&self, job: F) -> Result<T, HashError>
    where
        F: FnOnce(&Inner) -> Result<T, HashError> + Send + 'static,
        T: Send + 'static,
    {
        let slot = tokio::time::timeout(SLOT_WAIT, Arc::clone(&self.slots).acquire_owned())
            .await
            .map_err(|_elapsed| HashError::Busy)?
            .map_err(|_closed| HashError::Failed("hashing slots are closed".to_string()))?;
        let inner = Arc::clone(&self.inner);

        tokio::task::spawn_blocking(move || {
            // Held until the hash is done, even if the request that asked for it is gone.
            let _slot = slot;
            job(&inner)
        })
        .await
        .map_err(|error| HashError::Failed(format!("hashing task failed: {error}")))?
    }
}

#[async_trait]
impl PasswordHasher for Argon2Hasher {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError> {
        let password = password.clone();
        self.run(move |inner| inner.hash(password.expose().as_bytes()))
            .await
    }

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError> {
        let password = password.clone();
        let hash = hash.clone();
        self.run(move |inner| inner.verify(password.expose().as_bytes(), hash.as_str()))
            .await
    }

    async fn verify_dummy(&self, password: &Password) -> Result<(), HashError> {
        let password = password.clone();
        self.run(move |inner| {
            inner
                .verify(password.expose().as_bytes(), &inner.dummy_hash)
                .map(|_verification| ())
        })
        .await
    }
}

impl Inner {
    fn hash(&self, password: &[u8]) -> Result<PasswordHash, HashError> {
        let hash = argon2id(&self.current, self.params.clone())?
            .hash_password(password)
            .map_err(failed)?;
        Ok(PasswordHash::new(hash.to_string()))
    }

    fn verify(&self, password: &[u8], stored: &str) -> Result<Verification, HashError> {
        let hash = PhcHash::new(stored).map_err(failed)?;
        let params = Params::try_from(&hash).map_err(failed)?;
        let pepper = self
            .pepper(params.keyid())
            .ok_or_else(|| HashError::Failed("the hash names an unknown pepper".to_string()))?;

        // The algorithm, version and cost come from the stored hash; the context adds the pepper.
        match argon2id(pepper, Params::default())?.verify_password(password, &hash) {
            Ok(()) => Ok(Verification::Valid {
                needs_rehash: self.is_outdated(&hash, &params),
            }),
            Err(PhcError::PasswordInvalid) => Ok(Verification::Invalid),
            Err(error) => Err(failed(error)),
        }
    }

    fn pepper(&self, id: &[u8]) -> Option<&Pepper> {
        [Some(&self.current), self.previous.as_ref()]
            .into_iter()
            .flatten()
            .find(|pepper| pepper.id.as_bytes() == id)
    }

    fn is_outdated(&self, hash: &PhcHash, params: &Params) -> bool {
        hash.algorithm.as_str() != Algorithm::Argon2id.as_str()
            || hash.version != Some(Version::V0x13.into())
            || params.m_cost() != self.params.m_cost()
            || params.t_cost() != self.params.t_cost()
            || params.p_cost() != self.params.p_cost()
            || params.keyid() != self.params.keyid()
    }
}

fn argon2id(pepper: &Pepper, params: Params) -> Result<Argon2<'_>, HashError> {
    Argon2::new_with_secret(&pepper.secret, Algorithm::Argon2id, Version::V0x13, params)
        .map_err(failed)
}

fn failed(error: impl fmt::Display) -> HashError {
    HashError::Failed(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap enough for tests; production uses [`HashCost::RECOMMENDED`].
    const TEST_COST: HashCost = HashCost {
        memory_kib: 64,
        iterations: 1,
    };
    /// 32 bytes of 0x01 and of 0x02, in base64.
    const SECRET_A: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const SECRET_B: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

    fn pepper(id: &str, secret: &str) -> Pepper {
        Pepper::parse(&format!("{id}:{secret}")).unwrap()
    }

    fn hasher(current: Pepper, previous: Option<Pepper>, cost: HashCost) -> Argon2Hasher {
        Argon2Hasher::new(current, previous, cost, 2).unwrap()
    }

    fn password(text: &str) -> Password {
        Password::new(text.to_string())
    }

    #[tokio::test]
    async fn hash_is_argon2id_with_the_pepper_id_and_verifies() {
        let hasher = hasher(pepper("v1", SECRET_A), None, TEST_COST);

        let hash = hasher.hash(&password("correct horse")).await.unwrap();

        // "djE" is "v1" in unpadded base64.
        assert!(
            hash.as_str()
                .starts_with("$argon2id$v=19$m=64,t=1,p=1,keyid=djE$"),
            "{}",
            hash.as_str()
        );
        assert_eq!(
            hasher.verify(&password("correct horse"), &hash).await,
            Ok(Verification::Valid {
                needs_rehash: false
            })
        );
        assert_eq!(
            hasher.verify(&password("wrong horse"), &hash).await,
            Ok(Verification::Invalid)
        );
    }

    #[tokio::test]
    async fn the_same_password_hashes_differently_each_time() {
        let hasher = hasher(pepper("v1", SECRET_A), None, TEST_COST);

        let first = hasher.hash(&password("correct horse")).await.unwrap();
        let second = hasher.hash(&password("correct horse")).await.unwrap();

        assert_ne!(first, second);
    }

    #[tokio::test]
    async fn without_the_pepper_the_password_does_not_verify() {
        let hash = hasher(pepper("v1", SECRET_A), None, TEST_COST)
            .hash(&password("correct horse"))
            .await
            .unwrap();
        let other_secret_same_id = hasher(pepper("v1", SECRET_B), None, TEST_COST);

        assert_eq!(
            other_secret_same_id
                .verify(&password("correct horse"), &hash)
                .await,
            Ok(Verification::Invalid)
        );
    }

    #[tokio::test]
    async fn a_hash_with_an_unknown_pepper_is_an_error_not_a_mismatch() {
        let hash = hasher(pepper("v1", SECRET_A), None, TEST_COST)
            .hash(&password("correct horse"))
            .await
            .unwrap();
        let rotated_without_previous = hasher(pepper("v2", SECRET_B), None, TEST_COST);

        let result = rotated_without_previous
            .verify(&password("correct horse"), &hash)
            .await;

        assert!(matches!(result, Err(HashError::Failed(_))), "{result:?}");
    }

    #[tokio::test]
    async fn the_previous_pepper_still_verifies_and_asks_for_a_rehash() {
        let hash = hasher(pepper("v1", SECRET_A), None, TEST_COST)
            .hash(&password("correct horse"))
            .await
            .unwrap();
        let rotated = hasher(
            pepper("v2", SECRET_B),
            Some(pepper("v1", SECRET_A)),
            TEST_COST,
        );

        assert_eq!(
            rotated.verify(&password("correct horse"), &hash).await,
            Ok(Verification::Valid { needs_rehash: true })
        );
    }

    #[tokio::test]
    async fn a_new_cost_asks_for_a_rehash() {
        let hash = hasher(pepper("v1", SECRET_A), None, TEST_COST)
            .hash(&password("correct horse"))
            .await
            .unwrap();
        let costlier = hasher(
            pepper("v1", SECRET_A),
            None,
            HashCost {
                memory_kib: 128,
                iterations: 2,
            },
        );

        assert_eq!(
            costlier.verify(&password("correct horse"), &hash).await,
            Ok(Verification::Valid { needs_rehash: true })
        );
    }

    #[tokio::test]
    async fn a_stored_value_that_is_not_an_argon2_hash_is_an_error_not_a_mismatch() {
        let hasher = hasher(pepper("v1", SECRET_A), None, TEST_COST);

        for stored in ["", "plain text", "$2b$04$abcdefghijklmnopqrstuu"] {
            let result = hasher
                .verify(
                    &password("plain text"),
                    &PasswordHash::new(stored.to_string()),
                )
                .await;

            assert!(
                matches!(result, Err(HashError::Failed(_))),
                "{stored}: {result:?}"
            );
        }
    }

    #[tokio::test]
    async fn dummy_verification_succeeds_for_any_password() {
        let hasher = hasher(pepper("v1", SECRET_A), None, TEST_COST);

        assert_eq!(hasher.verify_dummy(&password("anything")).await, Ok(()));
    }

    #[test]
    fn pepper_parsing() {
        Pepper::parse(&format!(" v1:{SECRET_A} ")).unwrap();
        for (value, expected) in [
            ("v1", "a pepper is written as <id>:<base64 secret>"),
            (":AAAA", "a pepper id is 1 to 8 letters or digits"),
            (
                "way-too-long:AAAA",
                "a pepper id is 1 to 8 letters or digits",
            ),
            ("v1:not base64!", "a pepper secret must be base64"),
            ("v1:AQEBAQ==", "a pepper secret must be at least 32 bytes"),
        ] {
            assert_eq!(Pepper::parse(value).unwrap_err(), expected, "{value}");
        }
    }

    #[test]
    fn debug_hides_the_pepper_secret() {
        let hasher = hasher(pepper("v1", SECRET_A), None, TEST_COST);

        for debug in [
            format!("{:?}", pepper("v1", SECRET_A)),
            format!("{hasher:?}"),
        ] {
            // The secret bytes are all 0x01; their debug form would list them.
            assert!(!debug.contains("1, 1, 1"), "leaked: {debug}");
            assert!(!debug.contains(SECRET_A), "leaked: {debug}");
        }
    }
}
