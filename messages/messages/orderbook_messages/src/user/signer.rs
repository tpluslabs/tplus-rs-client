use crate::user::identifier::UserPublicKey;
use ed25519_dalek::SignatureError as Error;
use ed25519_dalek::Signer;
use ed25519_dalek::SigningKey;
use rand_core::OsRng;

// Note: At some point, we may need not need the User struct to be in the prod build.

#[derive(Debug, Clone)]
pub struct User {
    pub inner: UserPublicKey,
    pub signing_key: SigningKey,
}

impl User {
    pub fn random() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self {
            inner: UserPublicKey::from(signing_key.verifying_key()),
            signing_key,
        }
    }

    pub fn new(sk: SigningKey) -> Self {
        Self {
            inner: UserPublicKey::from(sk.verifying_key()),
            signing_key: sk,
        }
    }
}

impl Signer<Vec<u8>> for User {
    fn sign(&self, msg: &[u8]) -> Vec<u8> {
        let signature = self.signing_key.sign(msg);
        signature.to_bytes().to_vec()
    }

    fn try_sign(&self, msg: &[u8]) -> Result<Vec<u8>, Error> {
        Ok(self.sign(msg))
    }
}
