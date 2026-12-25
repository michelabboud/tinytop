//! Hides secrets in process command lines before they leave the daemon.
//!
//! Applied to every API, MCP and export response while `redactionDefault` is on
//! (ADR 0045). The database keeps the command as collected, so the setting also
//! covers history that was stored before it was switched on.
//!
//! This is a best effort on text: a collected command line has already lost its
//! argument boundaries, so a value that contains spaces is hidden only up to the
//! first one, and a secret passed as a bare word is not recognised. Short options
//! mean different things to different programs, so only a few well-known ones are
//! handled (see [`Program`]).

use tinytop_store::{HistorySample, SystemSnapshot};

const REDACTED: &str = "[redacted]";
const QUOTES: [char; 4] = ['"', '\'', '`', '{'];
const PAIR_SEPARATORS: [char; 4] = ['?', '&', ';', ','];

/// Words that mark a name as holding a secret, whole or as a suffix, so that
/// `PGPASSWORD` and `authtoken` match as well as `--db-password`.
const SECRET_SUFFIXES: [&str; 6] = [
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
];
const SECRET_WORDS: [&str; 5] = [
    "pass",
    "authorization",
    "credential",
    "credentials",
    "signature",
];
/// Endings that say the value describes the secret instead of being it, as in
/// `--password-file`.
const DESCRIPTIVE_ENDINGS: [&str; 11] = [
    "file", "path", "dir", "url", "uri", "name", "type", "ttl", "mode", "policy", "endpoint",
];
/// Options that take `user:password`, as in curl.
const LOGIN_OPTIONS: [&str; 4] = ["-u", "-U", "--user", "--proxy-user"];
const HARMLESS_KEYS: [&str; 5] = ["public", "primary", "foreign", "sort", "partition"];

pub(crate) fn redact_samples(samples: &mut [HistorySample]) {
    for sample in samples {
        redact_snapshot(&mut sample.snapshot);
    }
}

pub(crate) fn redact_snapshot(snapshot: &mut SystemSnapshot) {
    for process in &mut snapshot.processes {
        process.command = redact_command(&process.command);
    }
}

/// What the previous argument says about the next one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Plain,
    Secret,
    /// After `Authorization:`, where a scheme such as `Basic` comes first.
    Credentials,
    /// After an option that takes `user:password`.
    Login,
    /// After an option whose value says nothing about the next argument.
    Value,
}

/// A program that takes a password in a short option.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Program {
    /// `-u<user>:<password>`; the detached form is recognised everywhere.
    Curl,
    /// `-p<password>`; a detached `-p` asks for it instead.
    Mysql,
    /// `-a <password>`
    Redis,
    /// `-p <password>` or `-p<password>`, before the command that it runs.
    Sshpass,
}

impl Program {
    fn from_argument(argument: &str) -> Option<Self> {
        let name = argument
            .trim_matches(QUOTES)
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "curl" => Some(Self::Curl),
            "mysql" | "mysqladmin" | "mysqlbinlog" | "mysqlcheck" | "mysqldump" | "mysqlimport"
            | "mysqlshow" | "mysqlslap" | "mariadb" | "mariadb-admin" | "mariadb-binlog"
            | "mariadb-check" | "mariadb-dump" | "mariadb-import" | "mariadb-show"
            | "mariadb-slap" => Some(Self::Mysql),
            "redis-cli" | "valkey-cli" | "keydb-cli" => Some(Self::Redis),
            "sshpass" => Some(Self::Sshpass),
            _ => None,
        }
    }

    /// What one of this program's own options hides, or `None` for any other.
    fn redact_option(self, option: &str) -> Option<(String, Next)> {
        let keep = |next| Some((option.to_string(), next));
        match self {
            Self::Curl => {
                let login = option
                    .strip_prefix("-u")
                    .filter(|login| !login.is_empty())?;
                Some((format!("-u{}", redact_login(login)), Next::Plain))
            }
            Self::Mysql | Self::Sshpass if option.len() > 2 && option.starts_with("-p") => {
                Some((format!("-p{REDACTED}"), Next::Plain))
            }
            Self::Redis if option == "-a" => keep(Next::Secret),
            Self::Sshpass if option == "-p" => keep(Next::Secret),
            // The text of the prompt to wait for.
            Self::Sshpass if option == "-P" => keep(Next::Value),
            _ => None,
        }
    }
}

pub(crate) fn redact_command(command: &str) -> String {
    let mut next = Next::Plain;
    let mut program = None;
    let mut output = Vec::new();
    for argument in command.split(' ') {
        if argument.is_empty() {
            output.push(String::new());
            continue;
        }
        if next == Next::Credentials && is_auth_scheme(argument) {
            next = Next::Secret;
            output.push(argument.to_string());
            continue;
        }
        let expected = std::mem::replace(&mut next, Next::Plain);
        match expected {
            Next::Secret | Next::Credentials if !is_secret_flag(argument) => {
                output.push(REDACTED.to_string());
                continue;
            }
            Next::Login if !argument.starts_with('-') => {
                output.push(redact_login(argument));
                continue;
            }
            Next::Value => {
                output.push(argument.to_string());
                continue;
            }
            _ => {}
        }
        if argument.starts_with('-') {
            if let Some((text, following)) =
                program.and_then(|program: Program| program.redact_option(argument))
            {
                output.push(text);
                next = following;
                continue;
            }
        } else if let Some(started) = Program::from_argument(argument) {
            program = Some(started);
        } else if program == Some(Program::Sshpass) || is_shell_separator(argument) {
            program = None;
        }
        let (text, following) = redact_argument(argument);
        next = following;
        output.push(text);
    }
    output.join(" ")
}

fn redact_argument(argument: &str) -> (String, Next) {
    if argument
        .trim_start_matches(QUOTES)
        .eq_ignore_ascii_case("bearer")
        || is_secret_flag(argument)
    {
        return (argument.to_string(), Next::Secret);
    }
    if LOGIN_OPTIONS.contains(&argument) {
        return (argument.to_string(), Next::Login);
    }
    if let Some((name, login)) = argument.split_once('=')
        && LOGIN_OPTIONS.contains(&name)
    {
        return (format!("{name}={}", redact_login(login)), Next::Plain);
    }
    if let Some((name, value)) = argument.split_once('=')
        && !name.contains(PAIR_SEPARATORS)
        && !name.contains("://")
        && is_secret_name(name)
    {
        return hide_value(name, '=', value);
    }
    if let Some((name, value)) = argument.split_once(':')
        && !value.starts_with("//")
        && !name.contains(['/', '\\', '='])
        && is_secret_name(name)
    {
        if value.trim_matches(QUOTES).is_empty() {
            return (argument.to_string(), Next::Credentials);
        }
        return hide_value(name, ':', value);
    }
    (redact_pairs(&redact_url_logins(argument)), Next::Plain)
}

/// `user:password` keeps the user. Numeric pairs such as `1000:1000` are a user
/// and group id (`docker run --user`), and a URL or a Windows path is not a login.
fn redact_login(login: &str) -> String {
    let is_id = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match login.split_once(':') {
        Some((user, password))
            if !password.is_empty()
                && !password.starts_with("//")
                && !(user.len() == 1 && password.starts_with('\\'))
                && !(is_id(user) && is_id(password)) =>
        {
            format!("{user}:{REDACTED}")
        }
        _ => redact_pairs(&redact_url_logins(login)),
    }
}

fn is_shell_separator(argument: &str) -> bool {
    ["|", "||", "&&", ";", "&"].contains(&argument)
}

fn hide_value(name: &str, separator: char, value: &str) -> (String, Next) {
    if value.is_empty() {
        return (format!("{name}{separator}"), Next::Plain);
    }
    if is_auth_scheme(value) {
        return (format!("{name}{separator}{value}"), Next::Secret);
    }
    (format!("{name}{separator}{REDACTED}"), Next::Plain)
}

/// `scheme://user:secret@host` keeps the user. A login without a colon is hidden
/// for HTTP, where it is usually a token, and kept for `ssh://git@host`.
fn redact_url_logins(argument: &str) -> String {
    let mut output = String::with_capacity(argument.len());
    let mut rest = argument;
    while let Some(at) = rest.find("://") {
        let (scheme, tail) = rest.split_at(at + 3);
        output.push_str(scheme);
        let end = login_end(tail);
        let (login, remainder) = tail.split_at(end);
        match login.split_once(':') {
            _ if login.is_empty() => {}
            Some((user, _)) => {
                output.push_str(user);
                output.push(':');
                output.push_str(REDACTED);
            }
            None if is_http(scheme) => output.push_str(REDACTED),
            None => output.push_str(login),
        }
        rest = remainder;
    }
    output.push_str(rest);
    output
}

/// Length of the `user:secret` part that precedes `@`, or 0 without a login.
fn login_end(tail: &str) -> usize {
    let authority = tail.find(['/', '?', '#']).unwrap_or(tail.len());
    if let Some(at) = tail[..authority].rfind('@') {
        return at;
    }
    // An unescaped `/`, `?` or `#` inside the secret cuts the authority short.
    // What follows the colon is then not a port.
    let looks_like_login = !tail.starts_with('[')
        && tail[..authority]
            .split_once(':')
            .is_some_and(|(_, port)| !port.bytes().all(|byte| byte.is_ascii_digit()));
    if looks_like_login {
        tail.rfind('@').unwrap_or(0)
    } else {
        0
    }
}

fn is_http(scheme: &str) -> bool {
    let scheme = scheme.to_ascii_lowercase();
    scheme.ends_with("http://") || scheme.ends_with("https://")
}

/// Query strings and connection strings: `?token=x&y=1`, `Uid=a;Password=x`.
fn redact_pairs(argument: &str) -> String {
    argument
        .split_inclusive(PAIR_SEPARATORS)
        .map(|piece| {
            let body = piece.trim_end_matches(PAIR_SEPARATORS);
            match body.split_once('=') {
                Some((name, value)) if !value.is_empty() && is_secret_name(name) => {
                    format!("{name}={REDACTED}{}", &piece[body.len()..])
                }
                _ => piece.to_string(),
            }
        })
        .collect()
}

fn is_auth_scheme(value: &str) -> bool {
    let value = value.trim_matches(QUOTES);
    ["basic", "bearer", "digest", "token"]
        .iter()
        .any(|scheme| value.eq_ignore_ascii_case(scheme))
}

fn is_secret_flag(argument: &str) -> bool {
    argument.starts_with('-') && !argument.contains(['=', ':']) && is_secret_name(argument)
}

fn is_secret_name(name: &str) -> bool {
    let words = words(name);
    let Some(last) = words.last() else {
        return false;
    };
    if words[0] == "no" || DESCRIPTIVE_ENDINGS.contains(&last.as_str()) {
        return false;
    }
    if last == "key" {
        return !words
            .iter()
            .any(|word| HARMLESS_KEYS.contains(&word.as_str()));
    }
    words.iter().any(|word| {
        SECRET_WORDS.contains(&word.as_str())
            || SECRET_SUFFIXES.iter().any(|suffix| word.ends_with(suffix))
    })
}

/// Lower-case words of `--db-password`, `DB_PASSWORD` or `-DdbPassword`.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_lower = false;
    for character in name.chars() {
        let boundary = !character.is_alphanumeric() || (after_lower && character.is_uppercase());
        if boundary && words.last().is_some_and(|word| !word.is_empty()) {
            words.push(String::new());
        }
        if character.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(character.to_lowercase());
        }
        after_lower = character.is_lowercase() || character.is_numeric();
    }
    words.retain(|word| !word.is_empty());
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_and_the_rest_of_the_command_stays() {
        for (command, expected) in [
            // flags
            (
                "app --password=hunter2 --port 80",
                "app --password=[redacted] --port 80",
            ),
            (
                "app --password hunter2 --port 80",
                "app --password [redacted] --port 80",
            ),
            (
                "app --api-key k1 -token t1",
                "app --api-key [redacted] -token [redacted]",
            ),
            (
                "app --password --token t1",
                "app --password --token [redacted]",
            ),
            ("app --password -dash", "app --password [redacted]"),
            (
                "java -DdbPassword=x -jar a.jar",
                "java -DdbPassword=[redacted] -jar a.jar",
            ),
            ("app --password=a;b&c=d", "app --password=[redacted]"),
            // NAME=value
            ("env PGPASSWORD=x psql", "env PGPASSWORD=[redacted] psql"),
            (
                "env AWS_SECRET_ACCESS_KEY=x aws",
                "env AWS_SECRET_ACCESS_KEY=[redacted] aws",
            ),
            // headers
            (
                "curl -H Authorization: Bearer abc.def https://h",
                "curl -H Authorization: Bearer [redacted] https://h",
            ),
            (
                "sh -c curl -H 'Authorization: Basic dTpw' h",
                "sh -c curl -H 'Authorization: Basic [redacted] h",
            ),
            (
                "curl -H Authorization: abc h",
                "curl -H Authorization: [redacted] h",
            ),
            (
                "curl -H X-Api-Key: abc h",
                "curl -H X-Api-Key: [redacted] h",
            ),
            ("curl -H X-Api-Key:abc h", "curl -H X-Api-Key:[redacted] h"),
            // URLs
            (
                "psql postgres://me:s3cret@db:5432/app",
                "psql postgres://me:[redacted]@db:5432/app",
            ),
            (
                "worker --broker=amqp://me:a/b@mq/vhost",
                "worker --broker=amqp://me:[redacted]@mq/vhost",
            ),
            (
                "git clone https://ghp_abc@github.com/a/b",
                "git clone https://[redacted]@github.com/a/b",
            ),
            (
                "curl https://h/p?user=me&token=abc&x=1",
                "curl https://h/p?user=me&token=[redacted]&x=1",
            ),
            // connection strings
            (
                "app Server=db;Password=x;Uid=me",
                "app Server=db;Password=[redacted];Uid=me",
            ),
            // user:password logins
            (
                "curl -u alice:S3cret https://h",
                "curl -u alice:[redacted] https://h",
            ),
            (
                "curl --user alice:S3:cret https://h",
                "curl --user alice:[redacted] https://h",
            ),
            (
                "curl --user=alice:S3cret https://h",
                "curl --user=alice:[redacted] https://h",
            ),
            (
                "curl --proxy-user alice:S3cret -U bob:1234 h",
                "curl --proxy-user alice:[redacted] -U bob:[redacted] h",
            ),
            (
                "curl --proxy-user=alice:S3cret h",
                "curl --proxy-user=alice:[redacted] h",
            ),
            (
                "/usr/bin/curl -ualice:S3cret h",
                "/usr/bin/curl -ualice:[redacted] h",
            ),
            (
                "sh -c curl -u 'alice:S3cret' h",
                "sh -c curl -u 'alice:[redacted] h",
            ),
            // short options of particular programs
            (
                "mysql -u root -pS3cret app",
                "mysql -u root -p[redacted] app",
            ),
            (
                "sudo /usr/bin/mysqldump -uroot -pS3cret app",
                "sudo /usr/bin/mysqldump -uroot -p[redacted] app",
            ),
            (
                "redis-cli -h db -a S3cret ping",
                "redis-cli -h db -a [redacted] ping",
            ),
            (
                "sshpass -p S3cret ssh -p 2222 me@h",
                "sshpass -p [redacted] ssh -p 2222 me@h",
            ),
            (
                "sshpass -pS3cret ssh -p 2222 me@h",
                "sshpass -p[redacted] ssh -p 2222 me@h",
            ),
            (
                "sshpass -P word: -p S3cret ssh h",
                "sshpass -P word: -p [redacted] ssh h",
            ),
        ] {
            assert_eq!(redact_command(command), expected);
        }
    }

    #[test]
    fn ordinary_commands_are_left_alone() {
        for command in [
            "",
            "/usr/bin/python3 -m http.server 8080",
            "chrome --type=renderer --max-tokens 100",
            "nginx: worker process",
            "ssh ssh://git@example.com:22/repo",
            "node server.js http://127.0.0.1:4274/mcp http://[::1]:4274/a@b",
            "app --password-file /run/secrets/db --no-password --public-key abc",
            "C:\\Program Files\\Token\\app.exe  --monkey=1",
            "docker run registry/token:latest",
            "docker run --user 1000:1000 -p 8080:80 nginx",
            "sqlmap -u https://h/p?id=1",
            "python3 -u -m app:main",
            "tool -u C:\\data\\in.txt",
            "mysql -u root -p app",
            "mysqldump app | nc -p80 h",
            "sshpass -e ssh -p 2222 me@h",
            "sshpass -f file ssh -p 2222 me@h",
            "ls -a /srv",
            "ssh -p 2222 me@h",
        ] {
            assert_eq!(redact_command(command), command);
        }
    }

    #[test]
    fn redacting_twice_changes_nothing_more() {
        for command in [
            "app --password hunter2 --api-key=k",
            "curl -H Authorization: Bearer abc https://u:p@h/?token=x",
            "curl -u a:b h",
            "mysql -pS3cret",
            "sshpass -p S3cret redis-cli -a S3cret",
        ] {
            let once = redact_command(command);
            assert_eq!(redact_command(&once), once);
        }
    }
}
