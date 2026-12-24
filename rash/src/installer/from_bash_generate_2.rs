/// `text` as a TOML string, with its quotes
fn quoted(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

/// One step for each text, which is not changed
fn generate_installer_toml(steps: &[&str], interpreter: &str, name: &str) -> String {
    let mut toml = format!(
        r#"# A draft by `bashrs installer from-bash`. Check it before you run it.

[installer]
name = {}
version = "1.0.0"
description = "Converted from a bash script"
"#,
        quoted(name)
    );
    for (index, step) in steps.iter().enumerate() {
        let name = if step.contains('\n') {
            "The whole script"
        } else {
            step
        };
        toml.push_str(&format!(
            r#"
[[step]]
id = "step-{}"
name = {}
action = "script"

[step.script]
interpreter = "{interpreter}"
content = {}
"#,
            index + 1,
            quoted(name),
            quoted(step)
        ));
    }
    toml
}

include!("from_bash_generate.rs");
