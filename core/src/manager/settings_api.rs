//! Settings, modules, credentials and the shared clients.
use super::{Manager, Registry, Settings, write_atomic};
use crate::modules::ModuleInfo;

impl Manager {
    pub fn settings(&self) -> Settings {
        self.inner.settings.lock().unwrap().clone()
    }

    /// Approvals are never taken from `s`: only `approve_module` / `revoke_module` change them.
    pub fn set_settings(&self, mut s: Settings) -> Result<(), String> {
        s.modules = self.synced_modules(Some(s.modules.enabled));
        self.apply_settings(s)
    }

    /// The module settings to build on: what is in memory, minus whatever a CLI (dlxctl) revoked or
    /// disabled in settings.json since the last save. Revocation on disk always wins.
    /// `enabled` is the caller's wish for the master switch (None: keep the current one).
    pub(super) fn synced_modules(&self, enabled: Option<bool>) -> crate::modules::ModuleSettings {
        let mut m = self.settings().modules;
        let on_disk = std::fs::read(self.inner.dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(&b).ok());
        let wish = enabled.unwrap_or(m.enabled);
        if let Some(disk) = on_disk {
            m.approved
                .retain(|id, hash| disk.modules.approved.get(id) == Some(hash));
            // The app writes settings.json itself, so a difference means an outside change.
            m.enabled = if disk.modules.enabled != m.enabled && !disk.modules.enabled {
                false
            } else {
                wish
            };
        } else {
            m.enabled = wish;
        }
        m
    }

    pub(super) fn apply_settings(&self, mut s: Settings) -> Result<(), String> {
        s.validate()?;
        for rule in &mut s.site_rules {
            rule.host = crate::site::origin(&rule.host)?;
        }
        let client = s.build_client()?;
        let protocol_client = s.build_protocol_client()?;
        std::fs::create_dir_all(&self.inner.dir).map_err(|e| e.to_string())?;
        {
            // Serialize settings changes with dispatch. A timer tick must not
            // start queued jobs using a limit captured before this update.
            let _dispatch = self.inner.entries.lock().unwrap();
            let mut current = self.inner.settings.lock().unwrap();
            // Applying an old open settings form must not re-arm a consumed one-shot.
            for action in &mut s.scheduled_actions {
                if current
                    .scheduled_actions
                    .iter()
                    .any(|old| old.id == action.id && old.consumed)
                {
                    action.consumed = true;
                }
            }
            let json = serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?;
            write_atomic(&self.inner.dir.join("settings.json"), &json)
                .map_err(|e| e.to_string())?;
            *self.inner.modules.lock().unwrap() =
                Registry::load(&s.modules, &self.inner.dir.join("modules"));
            *self.inner.client.lock().unwrap() = client;
            *self.inner.protocol_client.lock().unwrap() = protocol_client;
            self.inner.global.set_rate(s.effective_global_limit());
            *current = s;
        }
        self.inner.dispatch();
        Ok(())
    }

    /// Modules found on disk and whether each is approved.
    pub fn modules(&self) -> Vec<ModuleInfo> {
        self.inner.modules.lock().unwrap().list()
    }

    /// Trust the module's current `module.json`. Editing it later revokes the approval.
    pub fn approve_module(&self, id: &str) -> Result<(), String> {
        // Validates the manifest and caps its size, like the loader does.
        let hash = crate::modules::manifest_hash(&self.inner.dir.join("modules"), id)?;
        let mut s = self.settings();
        s.modules = self.synced_modules(None);
        s.modules.approved.insert(id.to_string(), hash);
        self.apply_settings(s)
    }

    pub fn revoke_module(&self, id: &str) -> Result<(), String> {
        let mut s = self.settings();
        s.modules = self.synced_modules(None);
        s.modules.approved.remove(id);
        self.apply_settings(s)
    }

    pub fn set_traffic_mode(&self, mode: crate::settings::TrafficMode) -> Result<(), String> {
        let mut settings = self.settings();
        settings.traffic_mode = mode;
        self.set_settings(settings)
    }

    pub fn global_limit(&self) -> u64 {
        self.inner.global.rate()
    }

    /// Bare host names mean HTTPS; use a complete origin for HTTP or non-default ports.
    pub fn set_site_credentials(
        &self,
        host: &str,
        username: &str,
        password: &str,
    ) -> Result<(), String> {
        use base64::Engine;
        let origin = crate::site::origin(host)?;
        if username.contains(':')
            || username
                .chars()
                .chain(password.chars())
                .any(char::is_control)
        {
            return Err("invalid Basic-auth username or password".into());
        }
        let authorization = if username.is_empty() && password.is_empty() {
            None
        } else {
            Some(format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"))
            ))
        };
        {
            let mut credentials = self.inner.credentials.lock().unwrap();
            if let Some(value) = &authorization {
                credentials.insert(origin.clone(), value.clone());
            } else {
                credentials.remove(&origin);
            }
        }
        for entry in self.inner.entries.lock().unwrap().iter_mut() {
            let mut task = entry.task.lock().unwrap();
            if crate::site::url_origin(&task.url).as_ref() == Some(&origin) {
                task.authorization = authorization.clone();
            }
        }
        if !username.is_empty() {
            let mut settings = self.settings();
            if let Some(rule) = settings
                .site_rules
                .iter_mut()
                .find(|rule| rule.host == origin)
            {
                rule.username = username.into();
            } else {
                settings.site_rules.push(crate::site::SiteRule {
                    host: origin,
                    username: username.into(),
                    ..Default::default()
                });
            }
            self.set_settings(settings)?;
        }
        Ok(())
    }

    pub fn automation_log(&self) -> Vec<String> {
        self.inner.automation_log.lock().unwrap().clone()
    }

    pub fn client(&self) -> reqwest::Client {
        self.inner.client.lock().unwrap().clone()
    }

    pub fn crawl_client(&self) -> Result<crate::grabber::CrawlClient, String> {
        self.settings().build_crawl_client()
    }
}
