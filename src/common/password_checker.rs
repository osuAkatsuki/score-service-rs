use hmac::{Hmac, Mac};
use moka::sync::Cache;
use sha2::Sha256;
use std::time::Duration;

/// Counted from the check, however often the password is used in the meantime.
const REMEMBERED_FOR: Duration = Duration::from_mins(15);
const MAX_REMEMBERED: u64 = 10_000;

type Fingerprint = [u8; 32];

/// Checks passwords against their bcrypt hash, which is slow by design. The game sends the password with every
/// request, so the right ones are remembered for a while.
///
/// What it remembers must stay in the memory of this process: with the key, passwords can be guessed fast.
#[derive(Clone)]
pub struct PasswordChecker {
    key: Fingerprint,
    right_passwords: Cache<Fingerprint, ()>,
}

impl Default for PasswordChecker {
    fn default() -> Self {
        Self::remembering_for(REMEMBERED_FOR)
    }
}

impl PasswordChecker {
    fn remembering_for(duration: Duration) -> Self {
        Self {
            key: rand::random(),
            right_passwords: Cache::builder()
                .max_capacity(MAX_REMEMBERED)
                .time_to_live(duration)
                .build(),
        }
    }

    /// Whether the password is right. Passwords that aren't always take the slow check.
    pub async fn is_right(&self, password: &str, password_hash: &str) -> anyhow::Result<bool> {
        let fingerprint = self.fingerprint(password, password_hash)?;
        if self.right_passwords.contains_key(&fingerprint) {
            return Ok(true);
        }

        let task_password = password.to_owned();
        let task_password_hash = password_hash.to_owned();
        // Off the threads that serve requests, so that it doesn't hold up the others.
        let is_right = tokio::task::spawn_blocking(move || {
            bcrypt::verify(&task_password, &task_password_hash).unwrap_or(false)
        })
        .await?;
        if is_right {
            self.right_passwords.insert(fingerprint, ());
        }
        Ok(is_right)
    }

    /// Includes the hash, which is different after every password change, so that an old password isn't right anymore.
    fn fingerprint(&self, password: &str, password_hash: &str) -> anyhow::Result<Fingerprint> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key)?;
        mac.update(&(password_hash.len() as u64).to_le_bytes());
        mac.update(password_hash.as_bytes());
        mac.update(password.as_bytes());
        Ok(mac.finalize().into_bytes().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "5f4dcc3b5aa765d61d8327deb882cf99";

    fn hash(password: &str) -> String {
        bcrypt::hash(password, 4).unwrap()
    }

    async fn is_right(checker: &PasswordChecker, password: &str, password_hash: &str) -> bool {
        checker.is_right(password, password_hash).await.unwrap()
    }

    #[tokio::test]
    async fn tells_right_passwords_from_wrong_ones() {
        let checker = PasswordChecker::default();
        let password_hash = hash(PASSWORD);

        for _ in 0..2 {
            assert!(!is_right(&checker, "wrong", &password_hash).await);
            assert!(is_right(&checker, PASSWORD, &password_hash).await);
        }
        assert!(!is_right(&checker, PASSWORD, "not a hash").await);
    }

    #[tokio::test]
    async fn remembers_only_right_passwords() {
        let checker = PasswordChecker::default();
        let password_hash = hash(PASSWORD);

        is_right(&checker, "wrong", &password_hash).await;
        checker.right_passwords.run_pending_tasks();
        assert_eq!(checker.right_passwords.entry_count(), 0);

        is_right(&checker, PASSWORD, &password_hash).await;
        is_right(&checker, PASSWORD, &password_hash).await;
        checker.right_passwords.run_pending_tasks();
        assert_eq!(checker.right_passwords.entry_count(), 1);
    }

    #[tokio::test]
    async fn refuses_the_old_password_right_after_a_change() {
        let checker = PasswordChecker::default();
        assert!(is_right(&checker, PASSWORD, &hash(PASSWORD)).await);

        let new_hash = hash("another password");
        assert!(!is_right(&checker, PASSWORD, &new_hash).await);
        assert!(is_right(&checker, "another password", &new_hash).await);
    }

    #[tokio::test]
    async fn forgets_passwords_even_while_they_are_used() {
        let checker = PasswordChecker::remembering_for(Duration::from_secs(1));
        let password_hash = hash(PASSWORD);
        let fingerprint = checker.fingerprint(PASSWORD, &password_hash).unwrap();

        assert!(is_right(&checker, PASSWORD, &password_hash).await);
        assert!(checker.right_passwords.get(&fingerprint).is_some());
        for _ in 0..12 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            checker.right_passwords.get(&fingerprint);
        }
        assert!(checker.right_passwords.get(&fingerprint).is_none());
    }
}
