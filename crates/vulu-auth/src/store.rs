//! Gizli depo: yenileme token'ı. Gerçekte işletim sisteminin keyring'i (Linux Secret Service, Windows Credential
//! Manager); testlerde bellek. Düz dosyaya yedek yazılmaz.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::{Error, Result};

pub trait SecretStore {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    /// Kayıt yoksa hata değil.
    fn delete(&self, key: &str) -> Result<()>;
}

impl<S: SecretStore + ?Sized> SecretStore for std::sync::Arc<S> {
    fn get(&self, key: &str) -> Result<Option<String>> {
        (**self).get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        (**self).set(key, value)
    }
    fn delete(&self, key: &str) -> Result<()> {
        (**self).delete(key)
    }
}

/// `vulu` servisi altında, hesap adına göre kayıtlar.
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: &str) -> Self {
        Self { service: service.to_string() }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, key).map_err(keyring_err)
    }

    /// keyring'in Secret Service arka ucu kendi tokio çalışma zamanını kurar; çalışan bir runtime içinden
    /// çağrılırsa ayrı bir iş parçacığında koşturulur.
    fn run<T: Send>(&self, f: impl FnOnce() -> Result<T> + Send) -> Result<T> {
        if tokio::runtime::Handle::try_current().is_ok() {
            std::thread::scope(|s| s.spawn(f).join().unwrap_or_else(|_| Err(Error::Keyring("keyring çöktü".into()))))
        } else {
            f()
        }
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new("vulu")
    }
}

fn keyring_err(e: keyring::Error) -> Error {
    Error::Keyring(e.to_string())
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        self.run(|| match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keyring_err(e)),
        })
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.run(|| self.entry(key)?.set_password(value).map_err(keyring_err))
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.run(|| match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keyring_err(e)),
        })
    }
}

/// Testler (ve keyring'siz denemeler) için bellek deposu.
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, String>>,
    broken: bool,
    /// Yalnız bu kayda yazarken hata (yarım kalan giriş testi).
    fail_key: Option<String>,
}

impl MemoryStore {
    /// Her işlemde hata veren depo (keyring yok durumu).
    pub fn broken() -> Self {
        Self { map: Default::default(), broken: true, fail_key: None }
    }

    /// Yalnız `key` kaydına yazarken hata veren depo.
    pub fn failing_on(key: &str) -> Self {
        Self { fail_key: Some(key.to_string()), ..Default::default() }
    }

    #[cfg(test)]
    pub(crate) fn dump(&self) -> String {
        format!("{:?}", self.map.lock().unwrap())
    }

    fn check(&self) -> Result<()> {
        if self.broken { Err(Error::Keyring("Secret Service bulunamadı".into())) } else { Ok(()) }
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        self.check()?;
        Ok(self.map.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.check()?;
        if self.fail_key.as_deref() == Some(key) {
            return Err(Error::Keyring("yazılamadı".into()));
        }
        self.map.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.check()?;
        self.map.lock().unwrap().remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gerçek keyring (masaüstü oturumu gerekir): `cargo test -p vulu-auth -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn real_keyring_roundtrip_inside_runtime() {
        let s = KeyringStore::new("vulu-test");
        s.set("deneme", "deger-1").unwrap();
        assert_eq!(s.get("deneme").unwrap().as_deref(), Some("deger-1"));
        s.delete("deneme").unwrap();
        assert_eq!(s.get("deneme").unwrap(), None);
        s.delete("deneme").unwrap();
    }
}
