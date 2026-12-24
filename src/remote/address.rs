use std::ffi::OsStr;
use std::path::Path;

pub(super) fn parse(argument: &OsStr) -> Option<String> {
    if Path::new(argument).symlink_metadata().is_ok() {
        return None;
    }
    let argument = argument.to_str()?;
    if let Some(spec) = argument.strip_prefix("sftp://").and_then(sftp) {
        return Some(spec);
    }
    for (scheme, backend) in [("s3://", ":s3:"), ("gcs://", ":gcs:")] {
        if let Some(path) = argument
            .strip_prefix(scheme)
            .filter(|path| !path.is_empty())
        {
            return Some(format!("{backend}{path}"));
        }
    }
    let (name, path) = argument.split_once(':')?;
    let named = name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || matches!(char, '_' | '-'));
    let is_drive = name.len() == 1 && path.starts_with('\\');
    (named && !path.is_empty() && !is_drive).then(|| argument.to_owned())
}

fn sftp(rest: &str) -> Option<String> {
    let (user, rest) = match rest.split_once('@') {
        Some((user, rest)) => (Some(user).filter(|user| !user.is_empty()), rest),
        None => (None, rest),
    };
    let (address, path) = match rest.find('/') {
        Some(start) => rest.split_at(start),
        None => (rest, "/"),
    };
    let (host, port) = match address.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (address, None),
    };
    let is_number = |port: &str| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
    if host.is_empty() || !port.is_none_or(is_number) {
        return None;
    }
    let mut options = format!("host={host}");
    for (key, value) in [("user", user), ("port", port)] {
        if let Some(value) = value {
            options += &format!(",{key}={value}");
        }
    }
    Some(format!(":sftp,{options}:{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_what_rclone_expects() {
        let parse = |argument: &str| parse(argument.as_ref());
        let expected = [
            ("sftp://host", ":sftp,host=host:/"),
            (
                "sftp://me@host:22/var/www",
                ":sftp,host=host,user=me,port=22:/var/www",
            ),
            ("s3://bucket/prefix", ":s3:bucket/prefix"),
            ("gcs://bucket", ":gcs:bucket"),
            ("my-remote_2:path/to", "my-remote_2:path/to"),
        ];
        for (argument, spec) in expected {
            assert_eq!(parse(argument).as_deref(), Some(spec), "{argument}");
        }
        for local in ["folder", "./a:b", "C:\\folder", "remote:", "2x:path"] {
            assert_eq!(parse(local), None, "{local}");
        }
    }
}
