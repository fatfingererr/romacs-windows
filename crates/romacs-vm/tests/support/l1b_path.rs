//! A temporary path an L1b test names, removed when the test ends.

pub struct PathFixture(std::path::PathBuf);

impl PathFixture {
    pub fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("romacs-l1b-{}-{name}", std::process::id())))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }

    pub fn lisp(&self) -> String {
        serde_json::to_string(self.0.to_str().unwrap()).unwrap()
    }
}

impl Drop for PathFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
