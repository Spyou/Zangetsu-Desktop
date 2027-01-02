//! Lets Windows open `zangetsu://` links with this app.
//!
//! On Mac and Linux the installed app says so itself (task 20).

/// Never takes the links away from the Flutter app: only when nobody handles
/// them, or when the program that did is gone.
#[cfg(windows)]
pub fn register() {
    if let Err(error) = try_register() {
        eprintln!("links: could not register: {error}");
    }
}

#[cfg(not(windows))]
pub fn register() {}

#[cfg(windows)]
fn try_register() -> Result<(), Box<dyn std::error::Error>> {
    use windows_registry::CURRENT_USER;

    const KEY: &str = r"Software\Classes\zangetsu";
    let app = std::env::current_exe()?;
    let handler = CURRENT_USER
        .open(format!(r"{KEY}\shell\open\command"))
        .and_then(|key| key.get_string(""))
        .ok();
    if let Some(program) = handler.as_deref().and_then(program)
        && program != app
        && program.exists()
    {
        return Ok(());
    }
    let key = CURRENT_USER.create(KEY)?;
    key.set_string("", "URL:Zangetsu")?;
    key.set_string("URL Protocol", "")?;
    let command = key.create(r"shell\open\command")?;
    command.set_string("", format!("\"{}\" \"%1\"", app.display()))?;
    Ok(())
}

/// The program in a command such as `"C:\a b.exe" "%1"`.
#[cfg(any(windows, test))]
fn program(command: &str) -> Option<std::path::PathBuf> {
    let program = match command.trim().strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => command.split_whitespace().next()?,
    };
    Some(program.into())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn finds_the_program_that_has_the_links() {
        let found = program(r#""C:\a b\app.exe" "%1""#).unwrap();
        assert_eq!(found, Path::new(r"C:\a b\app.exe"));
        assert_eq!(program("app.exe %1").unwrap(), Path::new("app.exe"));
        assert_eq!(program(""), None);
    }
}
