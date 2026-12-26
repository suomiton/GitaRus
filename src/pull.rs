//! Pull from a reviewed source. Only the configured upstream is preselected.
//! Another source applies once and leaves tracking alone.
use crate::branches::Branch;
use crate::changes::PullSource;
use crate::git::{Repo, Status, label};
use crate::process::Job;
use anyhow::{Context as _, Result, ensure};
use std::collections::BTreeMap;
use std::ffi::OsString;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strategy {
    #[default]
    Rebase,
    Merge,
    FastForward,
}

impl Strategy {
    pub const ALL: [Self; 3] = [Self::Rebase, Self::Merge, Self::FastForward];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rebase => "Rebase",
            Self::Merge => "Merge",
            Self::FastForward => "Fast-forward only",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    pub strategy: Strategy,
    keep_merges: bool,
    merge_commit: bool,
}

impl Defaults {
    // Follow git pull. pull.ff=only wins over a configured rebase, and setting
    // pull.ff alone selects a merge. With nothing configured, keep rebasing.
    pub fn new(rebase: Option<&[u8]>, pull_ff: Option<&[u8]>, merge_ff: Option<&[u8]>) -> Self {
        let off = |value: &[u8]| {
            ["false", "no", "off", "0", ""]
                .iter()
                .any(|name| value.eq_ignore_ascii_case(name.as_bytes()))
        };
        let strategy = match (rebase, pull_ff) {
            (_, Some(b"only")) => Strategy::FastForward,
            (Some(value), _) if off(value) => Strategy::Merge,
            (None, Some(_)) => Strategy::Merge,
            _ => Strategy::Rebase,
        };
        Self {
            strategy,
            keep_merges: matches!(rebase, Some(b"merges" | b"m")),
            merge_commit: pull_ff.or(merge_ff).is_some_and(off),
        }
    }
}

/// The checkout the pull was reviewed for.
#[derive(Clone)]
pub struct Checkout {
    local: OsString,
    tip: String,
    tracking: Option<String>,
    upstream: Option<PullSource>,
    fetch_urls: BTreeMap<String, String>,
    defaults: Defaults,
}

impl Checkout {
    pub fn review(status: &Status) -> Result<Self> {
        status.require_idle()?;
        Ok(Self {
            local: status
                .local_branch
                .clone()
                .context("Check out a local branch before pulling.")?,
            tip: status.oid.clone(),
            tracking: status.tracking.clone(),
            upstream: status.pull_source.clone(),
            fetch_urls: status.fetch_urls.clone(),
            defaults: status.pull_defaults,
        })
    }

    pub fn upstream_pull(&self) -> Option<Pull> {
        Some(Pull {
            strategy: self.defaults.strategy,
            source: self.upstream.clone()?,
            checkout: self.clone(),
        })
    }

    pub fn pull_from(self, branch: &Branch) -> Pull {
        let mut reference = OsString::from("refs/heads/");
        reference.push(&branch.name);
        let remote = branch.remote.clone().unwrap_or_else(|| ".".into());
        Pull {
            source: PullSource {
                local: self.local.clone(),
                url: self.fetch_urls.get(&remote).cloned(),
                remote: remote.into(),
                reference,
            },
            strategy: self.defaults.strategy,
            checkout: self,
        }
    }
}

#[derive(Clone)]
pub struct Pull {
    pub checkout: Checkout,
    pub source: PullSource,
    pub strategy: Strategy,
}

impl Pull {
    pub fn description(&self) -> String {
        format!(
            "Pull {} into {} at {:.10}",
            self.source.display(),
            label(&self.checkout.local.to_string_lossy()),
            self.checkout.tip
        )
    }

    pub fn address(&self) -> Option<String> {
        Some(crate::remotes::display(self.source.url.as_ref()?))
    }

    pub fn tracking_note(&self) -> String {
        match &self.checkout.upstream {
            Some(upstream) if *upstream == self.source => "Configured upstream.".into(),
            Some(upstream) => format!("One time only. The upstream stays {}.", upstream.display()),
            None => "One time only. No upstream will be set.".into(),
        }
    }

    pub fn effect(&self) -> &'static str {
        match self.strategy {
            Strategy::Rebase if self.checkout.defaults.keep_merges => {
                "Replay local commits onto the source and recreate local merges. Replayed commits get new IDs."
            }
            Strategy::Rebase => {
                "Replay local commits onto the source. Replayed commits get new IDs."
            }
            Strategy::Merge if self.checkout.defaults.merge_commit => {
                "Merge the source and always create a merge commit."
            }
            Strategy::Merge => "Merge the source. Create a merge commit if the branches diverged.",
            Strategy::FastForward => {
                "Move the branch only if it has no local commits missing from the source."
            }
        }
    }

    pub fn success_message(&self) -> String {
        let source = self.source.display();
        match self.strategy {
            Strategy::Rebase => format!("Pulled {source} with rebase"),
            Strategy::Merge => format!("Pulled {source} with merge"),
            Strategy::FastForward => format!("Pulled {source} with fast-forward only"),
        }
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let job = Job::default();
        let status = repo.status(&job)?;
        status.require_idle()?;
        ensure!(
            status.local_branch.as_ref() == Some(&self.checkout.local)
                && status.oid == self.checkout.tip,
            "The checked-out branch or its tip changed. Review the pull again."
        );
        ensure!(
            status.pull_source == self.checkout.upstream
                && status.tracking == self.checkout.tracking,
            "The upstream changed. Review the pull again."
        );
        // Git would read the name of a removed remote as a path.
        if self.checkout.upstream.as_ref() != Some(&self.source) {
            let remote = self.source.remote.to_string_lossy();
            ensure!(
                self.source.url.is_some()
                    && status.fetch_urls.get(&*remote) == self.source.url.as_ref(),
                "Remote {} changed or was removed. Review the pull again.",
                self.source.remote_label()
            );
        }
        status.require_clean("pulling")?;
        let mut cmd = repo.cmd(&["pull"]);
        match self.strategy {
            Strategy::Rebase if self.checkout.defaults.keep_merges => cmd.arg("--rebase=merges"),
            Strategy::Rebase => cmd.arg("--rebase"),
            // State the fast-forward rule so pull.ff=only cannot override the choice.
            Strategy::Merge if self.checkout.defaults.merge_commit => {
                cmd.args(["--no-rebase", "--no-edit", "--no-ff"])
            }
            Strategy::Merge => cmd.args(["--no-rebase", "--no-edit", "--ff"]),
            Strategy::FastForward => cmd.args(["--no-rebase", "--ff-only"]),
        };
        cmd.args(["--no-autostash", "--"])
            .arg(&self.source.remote)
            .arg(&self.source.reference);
        repo.run_integration_step(cmd)
    }
}
