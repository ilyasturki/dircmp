use std::process::Output;

#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    pub code: Option<i32>,
    pub out: String,
    pub errors: String,
}

impl From<Output> for Answer {
    fn from(output: Output) -> Self {
        Self {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).unwrap(),
            errors: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

impl Answer {
    pub fn lines(&self) -> Vec<String> {
        self.out.lines().map(without_colors).collect()
    }

    #[track_caller]
    pub fn assert(&self, code: i32, out: &str, errors: &str) {
        let shown = self.lines().join("\n");
        assert_eq!(
            (self.code, shown.as_str(), self.errors.trim_end()),
            (Some(code), out, errors)
        );
    }
}

fn without_colors(line: &str) -> String {
    let mut parts = line.split("\x1b[");
    let mut shown = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        shown += part.split_once('m').map_or(part, |(_, rest)| rest);
    }
    shown
}
