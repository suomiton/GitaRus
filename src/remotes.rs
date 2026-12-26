//! Configure remotes in this repository. Nothing here contacts a server.
use crate::branches::map_ref;
use crate::git::{Repo, Settings, label};
use crate::process::{Job, run_write};
use crate::url::{has_credentials, redact, validate};
use anyhow::{Context, Result, ensure};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// Effective URLs, after any url.<base>.insteadOf rewriting.
    pub fetch: Vec<String>,
    pub push: Vec<String>,
    /// Values as written in the configuration, for editing.
    pub urls: Vec<String>,
    pub push_urls: Vec<String>,
    settings: Settings,
    in_repository: bool,
}

fn setting<'a>(key: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let (section, variable) = key.split_at(key.iter().rposition(|&b| b == b'.')?);
    (section.strip_prefix(b"remote.")? == name.as_bytes()).then_some(&variable[1..])
}

fn values(settings: &Settings, name: &str, variable: &str) -> Vec<String> {
    let mut values = Vec::new();
    for (key, value) in settings {
        if setting(key, name) == Some(variable.as_bytes()) {
            if value.is_empty() {
                values.clear(); // An empty value resets the list.
            } else {
                values.push(String::from_utf8_lossy(value).into_owned());
            }
        }
    }
    values
}

// Apply url.<base>.insteadOf or pushInsteadOf. The longest match wins.
fn rewrite(settings: &Settings, url: &str, variable: &str) -> Option<String> {
    let mut best: Option<(&[u8], &[u8])> = None;
    for (key, prefix) in settings {
        if let Some(base) = key
            .strip_prefix(b"url.")
            .and_then(|key| key.strip_suffix(variable.as_bytes()))
            .and_then(|key| key.strip_suffix(b"."))
            && url.as_bytes().starts_with(prefix)
            && best.is_none_or(|(_, longest)| longest.len() < prefix.len())
        {
            best = Some((base, prefix));
        }
    }
    let (base, prefix) = best?;
    let bytes = [base, &url.as_bytes()[prefix.len()..]].concat();
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Where Git really fetches from and pushes to. pushInsteadOf only applies to
/// a remote without its own push URL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Destinations {
    fetch: Vec<String>,
    push: Vec<String>,
}

impl Destinations {
    fn new(settings: &Settings, urls: &[String], push_urls: &[String]) -> Self {
        let resolve = |urls: &[String]| {
            urls.iter()
                .map(|url| rewrite(settings, url, "insteadof").unwrap_or_else(|| url.clone()))
                .collect::<Vec<_>>()
        };
        // Git fetches from the first URL and pushes to all of them.
        let mut fetch = resolve(urls);
        let mut push = resolve(push_urls);
        if push_urls.is_empty() {
            push = urls
                .iter()
                .filter_map(|url| rewrite(settings, url, "pushinsteadof"))
                .collect();
            if push.is_empty() {
                push.clone_from(&fetch);
            }
        }
        fetch.truncate(1);
        Self { fetch, push }
    }
}

const REWRITES: &str = r"^url\..*\.(insteadof|pushinsteadof)$";

pub fn push_urls(repo: &Repo, job: &Job, name: &str) -> Result<Vec<String>> {
    let settings = repo.config(
        job,
        &[],
        r"^(remote\..*\.(url|pushurl)|url\..*\.(insteadof|pushinsteadof))$",
    )?;
    let of = |variable| values(&settings, name, variable);
    Ok(Destinations::new(&settings, &of("url"), &of("pushurl")).push)
}

/// Effective fetch URLs by remote name, from settings already read.
pub fn fetch_urls(settings: &Settings) -> std::collections::BTreeMap<String, String> {
    settings
        .iter()
        .filter_map(|(key, _)| {
            let name = key.strip_prefix(b"remote.")?.strip_suffix(b".url")?;
            let name = std::str::from_utf8(name).ok()?;
            let urls = values(settings, name, "url");
            let mut fetch = Destinations::new(settings, &urls, &[]).fetch;
            (!fetch.is_empty()).then(|| (name.to_owned(), fetch.swap_remove(0)))
        })
        .collect()
}

impl Remote {
    pub fn list(repo: &Repo, job: &Job) -> Result<Vec<Self>> {
        const PATTERN: &str = r"^remote\..*\..*$";
        let all = repo.config(job, &[], PATTERN)?;
        let local = repo.config(job, &["--local"], PATTERN)?;
        let rewrites = repo.config(job, &[], REWRITES)?;
        Ok(repo
            .remote_names(job)?
            .into_iter()
            .map(|name| {
                let urls = values(&all, &name, "url");
                let push_urls = values(&all, &name, "pushurl");
                // Global configuration can add settings such as prune to a
                // remote defined here. Its addresses must all be local.
                let in_repository = local.iter().any(|(key, _)| setting(key, &name).is_some())
                    && urls == values(&local, &name, "url")
                    && push_urls == values(&local, &name, "pushurl");
                let Destinations { fetch, push } = Destinations::new(&rewrites, &urls, &push_urls);
                Self {
                    fetch,
                    push,
                    settings: all
                        .iter()
                        .filter(|(key, _)| setting(key, &name).is_some())
                        .cloned()
                        .collect(),
                    urls,
                    push_urls,
                    in_repository,
                    name,
                }
            })
            .collect())
    }

    pub fn find(repo: &Repo, job: &Job, name: &str) -> Result<Self> {
        Self::list(repo, job)?
            .into_iter()
            .find(|remote| remote.name == name)
            .with_context(|| format!("Remote {name} no longer exists. Review the remotes again."))
    }

    pub fn verify(&self, repo: &Repo, job: &Job) -> Result<()> {
        ensure!(
            Self::find(repo, job, &self.name)? == *self,
            "Remote {} changed. Review the remotes again.",
            self.name
        );
        Ok(())
    }

    /// Push destinations, unless they match the fetch URL.
    pub fn separate_push(&self) -> Option<&[String]> {
        (self.push != self.fetch).then_some(&self.push)
    }

    pub fn require_editable(&self) -> Result<()> {
        ensure!(
            self.in_repository,
            "Remote {} is defined outside .git/config. Edit the Git configuration file that defines it.",
            self.name
        );
        Ok(())
    }

    pub fn require_single_urls(&self) -> Result<()> {
        self.require_editable()?;
        ensure!(
            self.urls.len() <= 1 && self.push_urls.len() <= 1,
            "Remote {} has several URLs. Edit them with git remote set-url.",
            self.name
        );
        Ok(())
    }

    pub fn addresses(&self) -> Vec<String> {
        let mut lines = vec![format!("Fetch  {}", shown(&self.fetch))];
        if let Some(push) = self.separate_push() {
            lines.extend(push.iter().map(|url| format!("Push   {}", display(url))));
        }
        lines
    }
}

pub fn display(url: &str) -> String {
    label(&redact(url))
}

fn push_label(url: Option<&String>) -> String {
    url.map_or_else(|| "Git default".into(), |url| display(url))
}

pub fn shown(urls: &[String]) -> String {
    if urls.is_empty() {
        return "No URL".into();
    }
    urls.iter()
        .map(|url| display(url))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Warn before Git writes a password to disk.
pub const STORED_CREDENTIALS: &str =
    "Git stores the credentials in this URL as plain text in .git/config.";

#[derive(Clone)]
pub enum Change {
    Add {
        name: String,
        fetch: String,
        push: Option<String>,
    },
    Edit {
        remote: Remote,
        fetch: String,
        push: Option<String>,
    },
    Rename {
        remote: Remote,
        name: String,
    },
    Remove(Remote),
}

/// What Git changes along with the remote itself.
#[derive(Clone, Default, PartialEq, Eq)]
struct Effects {
    destinations: Destinations,
    branches: Vec<(String, String)>,
    upstream_of: Vec<String>,
    push_remote_of: Vec<String>,
    default_push: bool,
}

impl Effects {
    fn read(repo: &Repo, job: &Job, name: &str, rename: bool) -> Result<Self> {
        let mut effects = Self::default();
        let own = format!("refs/remotes/{name}/");
        let settings = repo.config(
            job,
            &["--local"],
            r"^(branch\..*\.(remote|pushremote)|remote\..*\.fetch|remote\.pushdefault)$",
        )?;
        for (key, value) in &settings {
            if value != name.as_bytes() {
                continue;
            }
            if key == b"remote.pushdefault" {
                effects.default_push = true;
            } else if let Some(branch) = key.strip_prefix(b"branch.") {
                let text = |name: &[u8]| label(&String::from_utf8_lossy(name));
                if let Some(branch) = branch.strip_suffix(b".remote") {
                    effects.upstream_of.push(text(branch));
                } else if let Some(branch) = branch.strip_suffix(b".pushremote") {
                    effects.push_remote_of.push(text(branch));
                }
            }
        }
        // Git keeps tracking refs that another remote also maps.
        let shared = |reference: &[u8]| {
            settings.iter().any(|(key, value)| {
                let Some(remote) = key
                    .strip_prefix(b"remote.")
                    .and_then(|key| key.strip_suffix(b".fetch"))
                else {
                    return false;
                };
                let Some(colon) = value.iter().position(|&b| b == b':') else {
                    return false;
                };
                let source = value[..colon].strip_prefix(b"+").unwrap_or(&value[..colon]);
                remote != name.as_bytes()
                    && map_ref(&value[colon + 1..], source, reference).is_some()
            })
        };
        effects.branches = repo
            .branches(job)?
            .items
            .into_iter()
            .filter(|branch| {
                let reference = branch.reference.as_encoded_bytes();
                branch.remote.as_deref() == Some(name)
                    && if rename {
                        reference.starts_with(own.as_bytes())
                    } else {
                        reference.starts_with(b"refs/remotes/") && !shared(reference)
                    }
            })
            .map(|branch| (branch.display(), branch.oid))
            .collect();
        Ok(effects)
    }
}

#[derive(Clone)]
pub struct Operation {
    change: Change,
    effects: Effects,
}

fn valid_name(repo: &Repo, job: &Job, name: &str) -> Result<()> {
    let mut check = repo.cmd(&["check-ref-format"]);
    check.arg(format!("refs/remotes/{name}/branch"));
    ensure!(
        !name.is_empty() && !name.starts_with('-') && job.bytes(check).is_ok(),
        "Enter a valid remote name, such as origin or upstream."
    );
    ensure!(
        !repo
            .config(job, &["--local"], r"^remote\..*\..*$")?
            .iter()
            .any(|(key, _)| setting(key, name).is_some()),
        "Remote {name} already exists. Choose another name."
    );
    Ok(())
}

impl Operation {
    pub fn review(repo: &Repo, job: &Job, change: Change) -> Result<Self> {
        let mut effects = Effects::default();
        let destinations = |fetch: &String, push: &Option<String>| {
            Ok::<_, anyhow::Error>(Destinations::new(
                &repo.config(job, &[], REWRITES)?,
                std::slice::from_ref(fetch),
                push.as_slice(),
            ))
        };
        match &change {
            Change::Add { name, fetch, push } => {
                valid_name(repo, job, name)?;
                validate(fetch)?;
                push.as_deref().map_or(Ok(()), validate)?;
                effects.destinations = destinations(fetch, push)?;
            }
            Change::Edit {
                remote,
                fetch,
                push,
            } => {
                remote.verify(repo, job)?;
                remote.require_single_urls()?;
                validate(fetch)?;
                push.as_deref().map_or(Ok(()), validate)?;
                effects.destinations = destinations(fetch, push)?;
                ensure!(
                    remote.urls.first() != Some(fetch) || remote.push_urls.first() != push.as_ref(),
                    "Change a URL first."
                );
            }
            Change::Rename { remote, name } => {
                remote.verify(repo, job)?;
                remote.require_editable()?;
                ensure!(remote.name != *name, "Enter a different remote name.");
                valid_name(repo, job, name)?;
                effects = Effects::read(repo, job, &remote.name, true)?;
            }
            Change::Remove(remote) => {
                remote.verify(repo, job)?;
                remote.require_editable()?;
                effects = Effects::read(repo, job, &remote.name, false)?;
            }
        }
        Ok(Self { change, effects })
    }

    pub fn title(&self) -> &'static str {
        match self.change {
            Change::Add { .. } => "Add remote",
            Change::Edit { .. } => "Edit remote URLs",
            Change::Rename { .. } => "Rename remote",
            Change::Remove(_) => "Remove remote",
        }
    }

    pub fn description(&self) -> String {
        let mut lines = Vec::new();
        let list = |names: &[String]| names.join(", ");
        match &self.change {
            Change::Add { name, fetch, push } => {
                lines.push(format!("Add remote {name} to this repository."));
                lines.push(format!("Fetch  {}", display(fetch)));
                lines.push(format!("Push   {}", push_label(push.as_ref())));
                lines.extend(self.rewritten(fetch, push.as_ref()));
                lines.push("GitaRus contacts it only when you fetch, pull or push.".into());
            }
            Change::Edit {
                remote,
                fetch,
                push,
            } => {
                lines.push(format!("Change remote {} in this repository.", remote.name));
                let mut change = |kind: &str, changed: bool, old: String, new: String| {
                    if changed {
                        // Two URLs can differ only in the hidden credentials.
                        let note = if old == new {
                            " (credentials changed)"
                        } else {
                            ""
                        };
                        lines.push(format!("{kind}  {old}"));
                        lines.push(format!("    →  {new}{note}"));
                    } else {
                        lines.push(format!("{kind}  {new} (unchanged)"));
                    }
                };
                let old = remote.urls.first();
                change(
                    "Fetch",
                    old != Some(fetch),
                    old.map_or_else(|| "No URL".into(), |url| display(url)),
                    display(fetch),
                );
                let old = remote.push_urls.first();
                change(
                    "Push ",
                    old != push.as_ref(),
                    push_label(old),
                    push_label(push.as_ref()),
                );
                lines.extend(self.rewritten(fetch, push.as_ref()));
                lines.push("Fetched branches stay as they are until the next fetch.".into());
            }
            Change::Rename { remote, name } => {
                lines.push(format!(
                    "Rename remote {} to {name} in this repository.",
                    remote.name
                ));
                lines.extend(remote.addresses());
                if !self.effects.upstream_of.is_empty() {
                    lines.push(format!(
                        "The upstream follows for {}.",
                        list(&self.effects.upstream_of)
                    ));
                }
                if !self.effects.push_remote_of.is_empty() {
                    lines.push(format!(
                        "The push remote follows for {}.",
                        list(&self.effects.push_remote_of)
                    ));
                }
                if !self.effects.branches.is_empty() {
                    lines.push(format!(
                        "Renames {} under {name}/:",
                        crate::counted(self.effects.branches.len(), "fetched ref")
                    ));
                }
            }
            Change::Remove(remote) => {
                lines.push(format!(
                    "Remove remote {} from this repository. The server stays unchanged.",
                    remote.name
                ));
                lines.extend(remote.addresses());
                if !self.effects.upstream_of.is_empty() {
                    lines.push(format!(
                        "Clears the upstream of {}.",
                        list(&self.effects.upstream_of)
                    ));
                }
                if !self.effects.push_remote_of.is_empty() {
                    lines.push(format!(
                        "Clears the push remote of {}.",
                        list(&self.effects.push_remote_of)
                    ));
                }
                if self.effects.default_push {
                    lines.push("Clears the default push remote.".into());
                }
                lines.push(if self.effects.branches.is_empty() {
                    "No remote-tracking branches to delete.".into()
                } else {
                    format!(
                        "Deletes {} from this repository:",
                        crate::counted(self.effects.branches.len(), "remote-tracking ref")
                    )
                });
            }
        }
        lines.extend(
            self.effects
                .branches
                .iter()
                .map(|(name, oid)| format!("  {name}  {oid:.10}")),
        );
        if let Change::Add { fetch, push, .. } | Change::Edit { fetch, push, .. } = &self.change
            && std::iter::once(fetch)
                .chain(push)
                .any(|url| has_credentials(url))
        {
            lines.push(STORED_CREDENTIALS.into());
        }
        lines.join("\n")
    }

    // A blank push URL leaves the destination to Git, and either URL can be
    // rewritten by the configuration. Name the address Git will use.
    fn rewritten(&self, fetch: &str, push: Option<&String>) -> Vec<String> {
        let Destinations {
            fetch: from,
            push: to,
        } = &self.effects.destinations;
        let mut lines = Vec::new();
        if from.first().map(String::as_str) != Some(fetch) {
            lines.push(format!("Git rewrites the fetch URL to {}", shown(from)));
        }
        let rewritten = match push {
            Some(url) => to.first() != Some(url),
            None => to != from,
        };
        if rewritten {
            lines.push(format!("Git rewrites pushes to {}", shown(to)));
        } else if push.is_none() {
            lines.push("Pushes go to the fetch URL.".into());
        }
        lines
    }

    pub fn success_message(&self) -> String {
        match &self.change {
            Change::Add { name, .. } => format!("Added remote {name}"),
            Change::Edit { remote, .. } => format!("Updated remote {}", remote.name),
            Change::Rename { remote, name } => format!("Renamed remote {} to {name}", remote.name),
            Change::Remove(remote) => format!("Removed remote {}", remote.name),
        }
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let current = Self::review(repo, &Job::default(), self.change.clone())?;
        ensure!(
            current.effects == self.effects,
            "The branches or URL settings that apply to this remote changed. Review it again."
        );
        let set_push = |name: &str, url: &str| {
            run_write(repo.cmd(&["remote", "set-url", "--push", "--", name, url]))
        };
        match &self.change {
            Change::Add { name, fetch, push } => {
                run_write(repo.cmd(&["remote", "add", "--", name, fetch]))?;
                if let Some(url) = push {
                    set_push(name, url)
                        .with_context(|| format!("Added {name} without its push URL"))?;
                }
                Ok(())
            }
            Change::Edit {
                remote,
                fetch,
                push,
            } => {
                let name = &remote.name;
                let fetch_changed = remote.urls.first() != Some(fetch);
                if fetch_changed {
                    run_write(repo.cmd(&["remote", "set-url", "--", name, fetch]))?;
                }
                if remote.push_urls.first() != push.as_ref() {
                    let result = match push {
                        Some(url) => set_push(name, url),
                        None => {
                            let key = format!("remote.{name}.pushurl");
                            run_write(repo.cmd(&["config", "--local", "--unset-all", &key]))
                        }
                    };
                    return if fetch_changed {
                        result.context("Changed the fetch URL, but not the push URL")
                    } else {
                        result
                    };
                }
                Ok(())
            }
            Change::Rename { remote, name } => {
                run_write(repo.cmd(&["remote", "rename", "--", &remote.name, name]))
            }
            Change::Remove(remote) => {
                run_write(repo.cmd(&["remote", "remove", "--", &remote.name]))
            }
        }
    }
}
