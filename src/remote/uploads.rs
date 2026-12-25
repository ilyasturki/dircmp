use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

const ANSWER_LIMIT: Duration = Duration::from_secs(5);

// Files rclone holds and has not sent yet. It uploads a file some seconds after its last write:
// at once, a rename arriving during the upload would be lost (seen with rclone 1.76).
#[derive(Clone)]
pub(super) struct Uploads {
    socket: PathBuf,
}

// The same twice: nothing moves.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct State {
    pub pending: u64,
    bytes: u64,
}

impl Uploads {
    // The socket is beside the mount point.
    pub fn beside(point: &Path) -> Self {
        Self {
            socket: point.with_file_name("rc"),
        }
    }

    // Whoever reaches the socket controls rclone: its folder must be private.
    pub fn options(&self) -> [OsString; 4] {
        let mut address = OsString::from("unix://");
        address.push(&self.socket);
        [
            "--rc".into(),
            "--rc-no-auth".into(),
            "--rc-addr".into(),
            address,
        ]
    }

    pub fn state(&self) -> Option<State> {
        let stats = self.ask("vfs/stats", &json!({})).ok()?;
        let cache = &stats["diskCache"];
        Some(State {
            pending: cache["uploadsInProgress"].as_u64()? + cache["uploadsQueued"].as_u64()?,
            bytes: self.ask("core/stats", &json!({})).ok()?["bytes"].as_u64()?,
        })
    }

    // None: rclone does not answer, or is from before 1.69 and does not say which.
    pub fn queued(&self) -> Option<Vec<PathBuf>> {
        let queue = self.ask("vfs/queue", &json!({})).ok()?;
        let files = queue["queue"].as_array()?.iter();
        files
            .map(|file| file["name"].as_str().map(PathBuf::from))
            .collect()
    }

    pub fn hurry(&self) {
        let queue = self.ask("vfs/queue", &json!({})).unwrap_or_default();
        for file in queue["queue"].as_array().into_iter().flatten() {
            let first_try = file["tries"].as_u64().unwrap_or_default() == 0;
            let waits = file["expiry"].as_f64().is_some_and(|expiry| expiry > 0.0);
            if first_try && waits {
                let now = json!({ "id": file["id"], "expiry": -1 });
                let _ = self.ask("vfs/queue-set-expiry", &now);
            }
        }
    }

    pub fn ask(&self, what: &str, with: &Value) -> io::Result<Value> {
        self.ask_within(ANSWER_LIMIT, what, with)
    }

    pub fn ask_within(&self, limit: Duration, what: &str, with: &Value) -> io::Result<Value> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_read_timeout(Some(limit))?;
        stream.set_write_timeout(Some(ANSWER_LIMIT))?;
        let body = with.to_string();
        let length = body.len();
        write!(
            stream,
            "POST /{what} HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}"
        )?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        Ok(serde_json::from_str(body)?)
    }
}
