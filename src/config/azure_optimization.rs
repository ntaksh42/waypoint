//! Azure の自動最適化では、現在の設定から変更した項目だけを保存する。

use std::io;
use std::path::Path;

use serde_json::Value;

use super::{
    AzureDevOpsProject, AzureDevOpsSettings, Config, Settings, config_path, parse_json,
    write_atomic, write_lock::ConfigWriteLock,
};

pub(crate) fn save_azure_optimization(
    optimize: impl FnOnce(&mut AzureDevOpsSettings) -> usize,
) -> io::Result<usize> {
    let path = config_path().ok_or_else(|| io::Error::other("APPDATA is not available"))?;
    save_at(&path, optimize)
}

fn save_at(
    path: &Path,
    optimize: impl FnOnce(&mut AzureDevOpsSettings) -> usize,
) -> io::Result<usize> {
    let _write = ConfigWriteLock::acquire(path)?;
    let original = match std::fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::read_to_string(path.with_extension("bak.json"))?
        }
        result => result?,
    };
    let mut config: Value = parse_json(&original).map_err(io::Error::other)?;
    let typed: Config = parse_json(&original).map_err(io::Error::other)?;
    let shared_path = path.with_file_name("shared.json");
    let shared = std::fs::read_to_string(&shared_path).ok().and_then(|text| {
        let settings: Settings = parse_json(&text).ok()?;
        let value: Value = parse_json(&text).ok()?;
        value
            .is_object()
            .then_some((settings.quick_launch.azure_devops, value))
    });
    let before = shared
        .as_ref()
        .map_or(&typed.settings.quick_launch.azure_devops, |(azure, _)| {
            azure
        })
        .clone();
    let mut after = before.clone();
    let count = optimize(&mut after);
    if count == 0 {
        return Ok(0);
    }
    let changed: Vec<_> = before
        .projects
        .iter()
        .zip(&after.projects)
        .enumerate()
        .filter(|(_, (old, new))| {
            old.priority != new.priority || old.interest_iterations != new.interest_iterations
        })
        .collect();
    if changed.is_empty() {
        return Ok(0);
    }

    // 共有設定と並びが異なる場合は、別のプロジェクトに適用しない。
    let project_key = |project: &AzureDevOpsProject| {
        (
            project.organization.trim().to_lowercase(),
            project.project.trim().to_lowercase(),
        )
    };
    let same_projects = typed
        .settings
        .quick_launch
        .azure_devops
        .projects
        .iter()
        .map(project_key)
        .eq(before.projects.iter().map(project_key));
    let mirrored = same_projects
        && config
            .get_mut("settings")
            .is_some_and(|settings| patch_projects(settings, &changed));
    if let Some((_, mut settings)) = shared {
        patch_projects(&mut settings, &changed);
        write_json(&shared_path, &settings)?;
        if mirrored && let Err(error) = write_json(path, &config) {
            crate::panic_log::record(&format!(
                "failed to mirror Azure optimization to config.json: {error}"
            ));
        }
    } else if mirrored {
        write_json(path, &config)?;
        if !shared_path.exists()
            && let Err(error) = write_json(&shared_path, &config["settings"])
        {
            crate::panic_log::record(&format!(
                "failed to mirror Azure optimization to shared.json: {error}"
            ));
        }
    }
    Ok(count)
}

type ProjectChange<'a> = (usize, (&'a AzureDevOpsProject, &'a AzureDevOpsProject));

fn patch_projects(settings: &mut Value, changes: &[ProjectChange<'_>]) -> bool {
    let Some(projects) = settings
        .pointer_mut("/quickLaunch/azureDevops/projects")
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    for &(index, (old, new)) in changes {
        let item = &mut projects[index];
        if old.priority != new.priority {
            item["priority"] = Value::from(new.priority);
        }
        if old.interest_iterations != new.interest_iterations {
            item["interestIterations"] = Value::from(new.interest_iterations.clone());
        }
    }
    true
}

fn write_json(path: &Path, document: &Value) -> io::Result<()> {
    let text = serde_json::to_string_pretty(document).map_err(io::Error::other)?;
    write_atomic(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optimization_preserves_unrelated_fields_in_each_configuration_file() {
        for with_shared in [false, true] {
            check_optimization(with_shared);
        }
    }

    fn check_optimization(with_shared: bool) {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-optimize-{id:x}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let shared = root.join("shared.json");
        let settings = json!({
            "quickLaunch": {"hotkey": "Win+G", "azureDevops": {
                "projects": [{"organization":"org","project":"proj","priority":10,"future":42}]
            }},
            "extraSetting": [1, 2]
        });
        let config = json!({"settings":settings, "futureRoot": true});
        write_json(&path, &config).unwrap();
        if with_shared {
            write_json(&shared, &settings).unwrap();
        }

        let count = save_at(&path, |azure| {
            azure.projects[0].priority = 1;
            azure.projects[0].interest_iterations = vec!["Current".into()];
            1
        })
        .unwrap();
        let result: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let shared: Value =
            serde_json::from_str(&std::fs::read_to_string(shared).unwrap()).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let mut expected = config;
        let project = &mut expected["settings"]["quickLaunch"]["azureDevops"]["projects"][0];
        project["priority"] = json!(1);
        project["interestIterations"] = json!(["Current"]);
        assert_eq!(count, 1);
        assert_eq!(result, expected);
        assert_eq!(shared, expected["settings"]);
    }

    #[test]
    fn noop_optimization_returns_zero() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-optimize-noop-{id:x}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let config = json!({
            "settings": {
                "quickLaunch": {
                    "azureDevops": {
                        "projects": [{"organization":"org","project":"proj","priority":5}]
                    }
                }
            }
        });
        write_json(&path, &config).unwrap();
        let count = save_at(&path, |_| 3).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn mirrors_to_config_when_project_names_differ_only_in_case_and_whitespace() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-optimize-case-{id:x}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let shared = root.join("shared.json");
        let config = json!({
            "settings": {
                "quickLaunch": {
                    "azureDevops": {
                        "projects": [{"organization":"Org","project":"Proj","priority":10}]
                    }
                }
            }
        });
        let shared_settings = json!({
            "quickLaunch": {
                "azureDevops": {
                    "projects": [{"organization":" org ","project":" proj ","priority":10}]
                }
            }
        });
        write_json(&path, &config).unwrap();
        write_json(&shared, &shared_settings).unwrap();

        let count = save_at(&path, |azure| {
            azure.projects[0].priority = 2;
            1
        })
        .unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_dir_all(root).unwrap();

        assert_eq!(count, 1);
        assert_eq!(
            saved["settings"]["quickLaunch"]["azureDevops"]["projects"][0]["priority"],
            json!(2)
        );
    }
}
