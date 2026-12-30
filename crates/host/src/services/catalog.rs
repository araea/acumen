use super::*;

pub(crate) fn help_catalog(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let index = app.index();
    let cfg = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let mut features = Vec::new();
    for f in index.features.values().filter(|f| f.enabled) {
        let m = &f.manifest;
        features.push(json!({
            "id": f.feature, "package_id": f.package_id, "version": f.version,
            "display_name": m.display_name, "summary": m.summary, "tagline": m.tagline,
            "section": m.section, "rank": m.rank, "keywords": m.keywords,
            "help_text": m.help_text, "commands": m.commands, "permissions": m.permissions,
            "provides": m.provides, "uses": m.uses, "panels": m.panels
        }));
    }
    features.sort_by_key(|v| {
        (
            v["section"].as_str().unwrap_or("").to_string(),
            v["rank"].as_u64().unwrap_or(50),
            v["display_name"].as_str().unwrap_or("").to_string(),
        )
    });
    Ok(json!({"prefixes": cfg.command_prefix, "features": features}))
}

pub(crate) fn features_list(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let index = app.index();
    let cfg = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let rows: Vec<Value> = index
        .features
        .values()
        .map(|f| {
            json!({
                "id": f.feature, "package_id": f.package_id, "version": f.version,
                "enabled": f.enabled && cfg.plugin_enabled(&f.feature),
                "config_errors": f.config_errors,
                "config_warnings": f.config_warnings,
                "display_name": f.manifest.display_name,
                "commands": f.manifest.commands.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                "provides": f.manifest.provides, "uses": f.manifest.uses,
                "permissions": f.manifest.permissions,
                "status": app.supervisor.status_for(&f.feature)
            })
        })
        .collect();
    Ok(json!({"features": rows, "prefixes": cfg.command_prefix}))
}
