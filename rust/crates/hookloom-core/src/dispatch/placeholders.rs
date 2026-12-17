//! Command placeholder substitution (`${HOOKLOOM_ROOT}`, `${HOOKLOOM_NODE}`, `${HOOKLOOM_BIN}`).

use crate::paths::EnvMap;
use crate::registry::schema::Handler;
use std::path::Path;

fn exe_forward() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| "hookloom".to_owned())
}

fn replace_vars(text: &str, root: &str, bin: &str, node: &str) -> String {
    text.replace("${HOOKLOOM_ROOT}", root)
        .replace("${HOOKLOOM_BIN}", bin)
        .replace("${HOOKLOOM_NODE}", node)
}

/// Expands `${HOOKLOOM_ROOT}`, `${HOOKLOOM_BIN}`, and `${HOOKLOOM_NODE}` in command handler invocations.
#[must_use]
pub fn with_placeholders(handler: &Handler, env: &EnvMap, package_root: Option<&Path>) -> Handler {
    let Handler::Command(cmd) = handler else {
        return handler.clone();
    };
    let exe = exe_forward();
    let root = package_root
        .map(|p| {
            p.to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_owned()
        })
        .or_else(|| {
            env.get("HOOKLOOM_ROOT")
                .map(|s| s.replace('\\', "/").trim_end_matches('/').to_owned())
        })
        .unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_string_lossy().replace('\\', "/")))
                .unwrap_or_else(|| ".".to_owned())
        });
    let node = env
        .get("HOOKLOOM_NODE")
        .map(|s| s.replace('\\', "/"))
        .unwrap_or_else(|| exe.clone());

    let mut out = cmd.clone();
    out.command = replace_vars(&out.command, &root, &exe, &node);
    if let Some(ref cw) = out.command_windows {
        out.command_windows = Some(replace_vars(cw, &root, &exe, &node));
    }
    if let Some(ref args) = out.args {
        out.args = Some(
            args.iter()
                .map(|a| replace_vars(a, &root, &exe, &node))
                .collect(),
        );
    }
    Handler::Command(out)
}
