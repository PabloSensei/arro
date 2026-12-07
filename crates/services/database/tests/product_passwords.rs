//! The product name is set once per process, so this test has a process of its own. The
//! store of the test keeps the passwords in memory: no test writes the store of the system.

use std::collections::HashMap;
use std::sync::Mutex;

use database::{PasswordStore, Secret, SourceId, service_of};

#[derive(Default)]
struct MemoryStore(Mutex<HashMap<(String, String), String>>);

impl MemoryStore {
    fn key(service: &str, account: &str) -> (String, String) {
        (service.to_owned(), account.to_owned())
    }
}

impl PasswordStore for MemoryStore {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn store(&self, service: &str, account: &str, password: &Secret) -> Result<(), String> {
        let value = password.expose().to_owned();
        self.0
            .lock()
            .unwrap()
            .insert(Self::key(service, account), value);
        Ok(())
    }

    fn load(&self, service: &str, account: &str) -> Option<Secret> {
        self.0
            .lock()
            .unwrap()
            .get(&Self::key(service, account))
            .map(|value| Secret::new(value.clone()))
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(&Self::key(service, account));
        Ok(())
    }
}

#[test]
fn a_password_of_the_product_is_not_seen_under_the_name_of_the_ide() {
    base::app::set_product("Arro Data", "Arro Data");
    let service = service_of(&SourceId::new("owners"));
    assert_eq!(service, "Arro Data/database/owners");
    assert_ne!(service, "Arro/database/owners");

    let store = MemoryStore::default();
    store
        .store(&service, "sa", &Secret::new("hunter2"))
        .unwrap();

    assert_eq!(
        store.load(&service, "sa").as_ref().map(Secret::expose),
        Some("hunter2")
    );
    assert!(store.load("Arro/database/owners", "sa").is_none());
}
