//! Offline edits of site profiles and scheduled actions (the manager must be stopped).
use crate::args::{AutomationCommand, SiteCommand};
use crate::cli::CliError;
use crate::print_envelope;
use crate::settings::{APPLIES, APPLIES_SAVED, read_settings, save_settings, saved};
use dlcore::{
    automation::{Action, ScheduledAction},
    site::SiteRule,
};
use serde_json::json;
use std::path::Path;

pub fn site(dir: &Path, json: bool, command: SiteCommand) -> Result<(), CliError> {
    let mut settings = read_settings(dir)?;
    match command {
        SiteCommand::List => {
            if json {
                print_envelope(
                    serde_json::to_value(&settings.site_rules).map_err(|e| e.to_string())?,
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&settings.site_rules).map_err(|e| e.to_string())?
                );
            }
        }
        SiteCommand::Set {
            origin,
            username,
            concurrent,
            connections,
        } => {
            let origin = dlcore::site::origin(&origin)?;
            settings
                .site_rules
                .retain(|rule| dlcore::site::origin(&rule.host).ok().as_ref() != Some(&origin));
            settings.site_rules.push(SiteRule {
                host: origin.clone(),
                username,
                max_concurrent: concurrent,
                connections,
            });
            save_settings(dir, &settings)?;
            saved(
                json,
                APPLIES_SAVED,
                json!({"saved": true, "origin": origin, "applies": APPLIES}),
            );
        }
        SiteCommand::Remove { origin } => {
            let origin = dlcore::site::origin(&origin)?;
            settings
                .site_rules
                .retain(|rule| dlcore::site::origin(&rule.host).ok().as_ref() != Some(&origin));
            save_settings(dir, &settings)?;
            saved(
                json,
                APPLIES_SAVED,
                json!({"saved": true, "applies": APPLIES}),
            );
        }
    }
    Ok(())
}

pub fn automation(dir: &Path, json: bool, command: AutomationCommand) -> Result<(), CliError> {
    let mut settings = read_settings(dir)?;
    if matches!(command, AutomationCommand::List) {
        if json {
            print_envelope(
                serde_json::to_value(&settings.scheduled_actions).map_err(|e| e.to_string())?,
            );
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(&settings.scheduled_actions)
                    .map_err(|e| e.to_string())?
            );
        }
    } else {
        let id = settings
            .scheduled_actions
            .iter()
            .map(|action| action.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("action ID exhausted")?;
        let action = match command {
            AutomationCommand::StartAll { at } => Some((at, Action::StartAll)),
            AutomationCommand::PauseAll { at } => Some((at, Action::PauseAll)),
            AutomationCommand::Run { at, program, args } => {
                Some((at, Action::Run { program, args }))
            }
            AutomationCommand::Shutdown { at } => Some((at, Action::Shutdown)),
            AutomationCommand::Remove { id } => {
                settings.scheduled_actions.retain(|action| action.id != id);
                None
            }
            AutomationCommand::List => unreachable!(),
        };
        if let Some((at, action)) = action {
            settings.scheduled_actions.push(ScheduledAction {
                id,
                at,
                action,
                consumed: false,
            });
        }
        save_settings(dir, &settings)?;
        saved(
            json,
            APPLIES_SAVED,
            json!({"saved": true, "applies": APPLIES}),
        );
    }
    Ok(())
}
