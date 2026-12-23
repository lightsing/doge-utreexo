//! One prover per run. Notifications travel on a private pipe, so even an
//! abrupt producer exit closes the stream instead of leaving a polling job.
use super::Res;
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
};

#[derive(Default)]
pub(super) struct Options<'a> {
    pub prover: Option<&'a str>,
    pub archive: Option<&'a str>,
    pub output: Option<&'a str>,
    pub prefix: Option<&'a str>,
}

impl Options<'_> {
    pub fn command(&self, profile: &str, inputs: &Path, after: u32) -> Res<Option<Command>> {
        let (bin, tree, out) = match (self.prover, self.archive, self.output) {
            (None, None, None) if self.prefix.is_none() => return Ok(None),
            (Some(bin), Some(tree), Some(out)) => (bin, tree, out),
            _ => return Err("use --prove BIN --archive DIR --output NEW_DIR together".into()),
        };
        if (after != 0) != self.prefix.is_some() {
            return Err("streamed extension requires both --after HEIGHT and --prefix DIR".into());
        }
        if Path::new(out).try_exists()?
            || Path::new(out) == inputs
            || tree == out
            || Path::new(tree) == inputs
        {
            return Err("use distinct input, archive and fresh output directories".into());
        }
        let mut cmd = Command::new(bin);
        cmd.env_remove("DOGE_RPC_USER")
            .env_remove("DOGE_RPC_PASSWORD")
            .env_remove("DOGE_RPC_URL")
            .stdin(Stdio::piped())
            .args(["--archive", tree]);
        if let Some(prefix) = self.prefix {
            cmd.args(["extend-stream", profile, prefix]);
        } else {
            cmd.args(["prove-stream", profile]);
        }
        cmd.arg(inputs).arg(out);
        Ok(Some(cmd))
    }
}

pub(super) struct Prover(Child);

impl Prover {
    pub fn start(mut cmd: Command) -> Res<Self> {
        Ok(Self(
            cmd.spawn()
                .map_err(|e| format!("cannot start prover: {e}"))?,
        ))
    }

    pub fn check(&mut self) -> Res<()> {
        if let Some(status) = self.0.try_wait()? {
            return Err(format!("prover exited early: {status}").into());
        }
        Ok(())
    }

    pub fn ready(&mut self, count: u32) -> Res<()> {
        self.check()?;
        self.0
            .stdin
            .as_mut()
            .ok_or("prover input closed")?
            .write_all(&count.to_le_bytes())?;
        Ok(())
    }

    pub fn finish(mut self) -> Res<()> {
        let status = self.0.wait()?;
        if !status.success() {
            return Err(format!("prover failed: {status}").into());
        }
        Ok(())
    }
}

impl Drop for Prover {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
