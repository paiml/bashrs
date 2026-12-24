/// One step, which runs `script.sh` with the interpreter
fn generate_installer_toml(interpreter: &str, name: &str) -> String {
    format!(
        r#"# Made by `bashrs installer from-bash`. The step runs an unchanged copy of the script.

[installer]
name = {}
version = "1.0.0"
description = "Converted from a bash script"

[[step]]
id = "script"
name = "Run script.sh"
action = "script"

[step.script]
interpreter = "{interpreter}"
content = "{interpreter} script.sh"
"#,
        toml::Value::String(name.to_string())
    )
}

include!("from_bash_generate.rs");
