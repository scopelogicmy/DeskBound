use std::time::{SystemTime, UNIX_EPOCH};

pub struct TemporaryDatabase {
    admin_url: String,
    name: String,
    pub url: String,
}

impl TemporaryDatabase {
    pub fn create() -> Result<Option<Self>, String> {
        let Ok(admin_url) = std::env::var("DESKBOUND_TEST_DATABASE_URL") else {
            println!("skipped: DESKBOUND_TEST_DATABASE_URL is not set");
            return Ok(None);
        };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let name = format!("deskbound_test_{}_{nanos}", std::process::id());
        let mut client = postgres::Client::connect(&admin_url, postgres::NoTls)
            .map_err(|error| format!("test database server is unavailable: {error}"))?;
        client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .map_err(|error| format!("test database cannot be created: {error}"))?;
        let base = admin_url
            .rsplit_once('/')
            .map_or(admin_url.as_str(), |(base, _)| base);
        let url = format!("{base}/{name}");
        Ok(Some(Self {
            admin_url,
            name,
            url,
        }))
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        if let Ok(mut client) = postgres::Client::connect(&self.admin_url, postgres::NoTls) {
            let _ = client.batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                self.name
            ));
        }
    }
}
