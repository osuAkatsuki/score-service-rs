use hmac::{Hmac, Mac};
use moka::sync::Cache;
use sha2::Sha256;
use std::time::Duration;

/// Counted from the check, however often the password is used in the meantime.
const REMEMBERED_FOR: Duration = Duration::from_mins(15);
const MAX_PLAYERS: u64 = 10_000;

type Fingerprint = [u8; 32];

/// Checks passwords against their bcrypt hash, which is slow by design. The game sends the password with every
/// request, so the right ones are remembered for a while.
///
/// What it remembers must stay in the memory of this process: with the key, passwords can be guessed fast.
#[derive(Clone)]
pub struct PasswordChecker {
    key: [u8; 32],
    /// One for each user id. bcrypt ignores what comes after 72 bytes, so many passwords can be right for one account,
    /// which would otherwise take the place of other players.
    right_passwords: Cache<i64, Fingerprint>,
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
                .max_capacity(MAX_PLAYERS)
                .time_to_live(duration)
                .build(),
        }
    }

    /// Whether the password is right. Passwords that aren't always take the slow check.
    pub async fn is_right(
        &self,
        user_id: i64,
        password: &str,
        password_hash: &str,
    ) -> anyhow::Result<bool> {
        let mac = self.mac(password, password_hash)?;
        if let Some(right) = self.right_passwords.get(&user_id)
            && mac.clone().verify_slice(&right).is_ok()
        {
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
            let fingerprint = mac.finalize().into_bytes().into();
            self.right_passwords.insert(user_id, fingerprint);
        }
        Ok(is_right)
    }

    /// Includes the hash, which is different after every password change, so that an old password isn't right anymore.
    fn mac(&self, password: &str, password_hash: &str) -> anyhow::Result<Hmac<Sha256>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key)?;
        mac.update(&(password_hash.len() as u64).to_le_bytes());
        mac.update(password_hash.as_bytes());
        mac.update(password.as_bytes());
        Ok(mac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER: i64 = 1001;
    const PASSWORD: &str = "5f4dcc3b5aa765d61d8327deb882cf99";

    fn hash(password: &str) -> String {
        bcrypt::hash(password, 4).unwrap()
    }

    async fn is_right(checker: &PasswordChecker, password: &str, password_hash: &str) -> bool {
        checker
            .is_right(PLAYER, password, password_hash)
            .await
            .unwrap()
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
        assert!(checker.right_passwords.get(&PLAYER).is_none());
        is_right(&checker, PASSWORD, &password_hash).await;
        assert!(checker.right_passwords.get(&PLAYER).is_some());
    }

    #[tokio::test]
    async fn doesnt_run_bcrypt_for_a_remembered_password() {
        let checker = PasswordChecker::default();
        // bcrypt refuses this hash, so only a remembered password can be right.
        let mac = checker.mac(PASSWORD, "not a hash").unwrap();
        let fingerprint = mac.finalize().into_bytes().into();
        checker.right_passwords.insert(PLAYER, fingerprint);

        assert!(is_right(&checker, PASSWORD, "not a hash").await);
        assert!(!is_right(&checker, "wrong", "not a hash").await);
        let another_player = checker.is_right(PLAYER + 1, PASSWORD, "not a hash").await;
        assert!(!another_player.unwrap());
    }

    #[tokio::test]
    async fn remembers_one_password_per_player() {
        let checker = PasswordChecker::default();
        let password_hash = hash(PASSWORD);

        let repeated = format!("{PASSWORD}\0{PASSWORD}\0{}", &PASSWORD[..6]);
        for i in 0..20 {
            assert!(is_right(&checker, &format!("{repeated}{i}"), &password_hash).await);
        }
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
        assert!(is_right(&checker, PASSWORD, &hash(PASSWORD)).await);
        assert!(checker.right_passwords.get(&PLAYER).is_some());

        for _ in 0..12 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            checker.right_passwords.get(&PLAYER);
        }
        assert!(checker.right_passwords.get(&PLAYER).is_none());
    }
}
