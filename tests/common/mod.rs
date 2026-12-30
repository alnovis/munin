use std::process::Command;

pub fn munin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_munin"));
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"MUNIN_") {
            command.env_remove(name);
        }
    }
    command
}
