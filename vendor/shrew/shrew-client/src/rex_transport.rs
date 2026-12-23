//! Open the existing Rex IPC endpoint without exposing a TCP listener.
use crate::{ClientError, endpoint::Io};
use serde_json::Value;
use std::{
    io,
    pin::Pin,
    process::Stdio,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    process::{Child, ChildStdin, ChildStdout, Command},
};

pub(crate) fn valid_alias(alias: &str) -> bool {
    alias
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && alias.len() <= 253
        && alias
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c.kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    c
}

fn primary(status: &Value, transport: &str) -> Result<String, ClientError> {
    status["listeners"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|l| l["primary"] == true && l["transport"] == transport)
        .and_then(|l| l["addresses"][0].as_str())
        .map(str::to_owned)
        .ok_or_else(|| ClientError::Protocol(format!("No primary Rex {transport} listener")))
}

async fn discover(alias: Option<&str>) -> Result<String, ClientError> {
    let mut rex = command("rex");
    rex.args(["--autostart=false", "--timeout", "6s"]);
    if let Some(host) = alias {
        rex.arg("-S").arg(format!("ssh://{host}"));
    } else {
        rex.env_remove("REX_SERVER");
    }
    let output = tokio::time::timeout(
        Duration::from_secs(8),
        rex.args(["api", "call", "server.status"]).output(),
    )
    .await
    .map_err(|_| ClientError::Timeout)??;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Rex discovery failed for {}. Check rex whoami and SSH access.",
            alias.unwrap_or("local")
        ))
        .into());
    }
    primary(
        &serde_json::from_slice(&output.stdout)?,
        if alias.is_some() {
            "unix"
        } else {
            "named_pipe"
        },
    )
}

fn remote_command(socket: &str) -> Result<String, ClientError> {
    if !socket.starts_with('/') || socket.chars().any(char::is_control) {
        return Err(ClientError::Protocol("Invalid Rex Unix socket".into()));
    }
    // OpenSSH executes a command via the remote user's shell, including on macOS.
    Ok(format!(
        "exec /usr/bin/nc -U '{}'",
        socket.replace('\'', "'\\''")
    ))
}

pub(crate) async fn ssh(alias: &str) -> Result<Box<dyn Io>, ClientError> {
    if !valid_alias(alias) {
        return Err(ClientError::BadEndpoint("Expected an SSH alias".into()));
    }
    let cmd = remote_command(&discover(Some(alias)).await?)?;
    let mut child = command("ssh")
        .args([
            "-T",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=6",
            "-oServerAliveInterval=10",
            "-oServerAliveCountMax=3",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "--",
            alias,
            &cmd,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    Ok(Box::new(Channel {
        reader: child.stdout.take().expect("piped stdout"),
        writer: child.stdin.take().expect("piped stdin"),
        _child: child,
    }))
}

// The socket owns the child. This also cleans up failed or cancelled handshakes.
struct Channel {
    reader: ChildStdout,
    writer: ChildStdin,
    _child: Child,
}
impl AsyncRead for Channel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.reader).poll_read(cx, buf)
    }
}
impl AsyncWrite for Channel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.writer).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_shutdown(cx)
    }
}

#[cfg(windows)]
pub(crate) async fn local() -> Result<Box<dyn Io>, ClientError> {
    let path = discover(None).await?;
    if !path.starts_with(r"\\.\pipe\rex-") {
        return Err(ClientError::Protocol("Unexpected Rex pipe".into()));
    }
    Ok(Box::new(
        tokio::net::windows::named_pipe::ClientOptions::new().open(path)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Endpoint;
    #[test]
    fn aliases() {
        for a in [
            "ssh://studio",
            "ssh://dev-box-01",
            "ssh://office.example",
            "rex-local://",
        ] {
            assert_eq!(Endpoint::parse(a).unwrap().display(), a);
        }
        for a in [
            "-F", "foo bar", "abc;sh", "me@host", "host:22", "a/b", "a?b", "",
        ] {
            assert!(Endpoint::parse(&format!("ssh://{a}")).is_err())
        }
    }
    #[test]
    fn socket_quoting() {
        assert_eq!(
            remote_command("/a b/o'neil").unwrap(),
            "exec /usr/bin/nc -U '/a b/o'\\''neil'"
        );
        assert!(remote_command("relative").is_err());
        assert!(remote_command("/x\ny").is_err());
    }
    #[test]
    fn only_primary() {
        let v = serde_json::json!({"listeners":[{"primary":false,"transport":"unix","addresses":["/old"]},{"primary":true,"transport":"unix","addresses":["/ok"]}]});
        assert_eq!(primary(&v, "unix").unwrap(), "/ok");
        assert!(primary(&v, "named_pipe").is_err());
    }
}
