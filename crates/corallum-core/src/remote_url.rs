//! Pure-string Git hosting remote URL parser and web link builder (zero
//! network requests, zero auth tokens).
//!
//! Recognizes GitHub, GitLab, Gitee, Bitbucket, and self-hosted GitLab/GitHub
//! Enterprise URLs using SSH (`git@host:owner/repo.git`), `ssh://`, or
//! `http(s)://` forms.

/// Recognized hosting platform flavor for URL formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostingKind {
    GitHub,
    GitLab,
    Gitee,
    Bitbucket,
    Generic,
}

/// Parsed web base metadata derived from a Git remote URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostingRemote {
    /// Platform flavor controlling path templates.
    pub kind: HostingKind,
    /// Scheme + host + optional port (e.g. `https://github.com`).
    pub origin: String,
    /// Repository path without leading/trailing slash or `.git` (e.g. `wtu-sos/Corallum`).
    pub repo_path: String,
}

impl HostingRemote {
    /// Parse a Git remote URL into a web [`HostingRemote`], returning `None`
    /// for local paths or unsupported schemes.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (scheme, host, path) = if let Some(rest) = trimmed
            .strip_prefix("https://")
            .or_else(|| trimmed.strip_prefix("http://"))
        {
            let scheme = if trimmed.starts_with("http://") {
                "http"
            } else {
                "https"
            };
            let (host_part, path_part) = rest.split_once('/')?;
            let host = host_part.rsplit('@').next()?;
            (scheme, host, path_part)
        } else if let Some(rest) = trimmed.strip_prefix("ssh://") {
            let (host_part, path_part) = rest.split_once('/')?;
            let host = host_part.rsplit('@').next()?;
            // Strip ssh port (e.g. `:22` or `:2222`) when deriving web origin.
            let host = host.split(':').next()?;
            ("https", host, path_part)
        } else {
            let after_at = trimmed.split_once('@').map(|(_, r)| r)?;
            let (host, path_part) = after_at.split_once(':')?;
            if host.is_empty() || host.contains('/') || host.contains('\\') {
                return None;
            }
            ("https", host, path_part)
        };

        let host_clean = host.trim();
        if host_clean.is_empty() || host_clean.contains(' ') {
            return None;
        }
        let repo_path = path
            .trim()
            .trim_matches('/')
            .strip_suffix(".git")
            .unwrap_or(path.trim().trim_matches('/'))
            .trim_matches('/');
        if repo_path.is_empty() || !repo_path.contains('/') {
            return None;
        }

        let lower_host = host_clean.to_ascii_lowercase();
        let kind = if lower_host.contains("github") {
            HostingKind::GitHub
        } else if lower_host.contains("gitlab") {
            HostingKind::GitLab
        } else if lower_host.contains("gitee") {
            HostingKind::Gitee
        } else if lower_host.contains("bitbucket") {
            HostingKind::Bitbucket
        } else {
            HostingKind::Generic
        };

        Some(Self {
            kind,
            origin: format!("{scheme}://{host_clean}"),
            repo_path: repo_path.to_string(),
        })
    }

    /// Canonical repository web URL.
    pub fn repo_url(&self) -> String {
        format!("{}/{}", self.origin, self.repo_path)
    }

    /// Browser URL for a commit OID.
    pub fn commit_url(&self, oid: &str) -> String {
        let oid = oid.trim();
        match self.kind {
            HostingKind::GitLab => format!("{}/-/commit/{oid}", self.repo_url()),
            HostingKind::Bitbucket => format!("{}/commits/{oid}", self.repo_url()),
            HostingKind::GitHub | HostingKind::Gitee | HostingKind::Generic => {
                format!("{}/commit/{oid}", self.repo_url())
            }
        }
    }

    /// Browser URL for a branch.
    pub fn branch_url(&self, branch: &str) -> String {
        let branch = branch.trim();
        match self.kind {
            HostingKind::GitLab => format!("{}/-/tree/{branch}", self.repo_url()),
            HostingKind::Bitbucket => format!("{}/src/{branch}", self.repo_url()),
            HostingKind::GitHub | HostingKind::Gitee | HostingKind::Generic => {
                format!("{}/tree/{branch}", self.repo_url())
            }
        }
    }

    /// Browser URL to open a new Pull / Merge Request for `branch`.
    pub fn pr_compare_url(&self, branch: &str) -> String {
        let branch = branch.trim();
        match self.kind {
            HostingKind::GitLab => {
                format!(
                    "{}/-/merge_requests/new?merge_request[source_branch]={branch}",
                    self.repo_url()
                )
            }
            HostingKind::Gitee => format!("{}/compare/master...{branch}", self.repo_url()),
            HostingKind::Bitbucket => {
                format!("{}/pull-requests/new?source={branch}", self.repo_url())
            }
            HostingKind::GitHub | HostingKind::Generic => {
                format!("{}/compare/{branch}?expand=1", self.repo_url())
            }
        }
    }

    /// Browser URL for an issue / PR number (e.g. `123`).
    pub fn issue_url(&self, number: &str) -> String {
        let num = number.trim().trim_start_matches('#');
        match self.kind {
            HostingKind::GitLab => format!("{}/-/issues/{num}", self.repo_url()),
            HostingKind::Bitbucket => format!("{}/issues/{num}", self.repo_url()),
            HostingKind::GitHub | HostingKind::Gitee | HostingKind::Generic => {
                format!("{}/issues/{num}", self.repo_url())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_ssh_and_https_remotes() {
        let ssh = HostingRemote::parse("git@github.com:wtu-sos/Corallum.git").expect("ssh");
        assert_eq!(ssh.kind, HostingKind::GitHub);
        assert_eq!(ssh.repo_url(), "https://github.com/wtu-sos/Corallum");
        assert_eq!(
            ssh.commit_url("abc123"),
            "https://github.com/wtu-sos/Corallum/commit/abc123"
        );
        assert_eq!(
            ssh.pr_compare_url("feat/x"),
            "https://github.com/wtu-sos/Corallum/compare/feat/x?expand=1"
        );

        let https = HostingRemote::parse("https://github.com/wtu-sos/Corallum.git").expect("https");
        assert_eq!(https, ssh);
    }

    #[test]
    fn parses_gitlab_gitee_bitbucket_and_rejects_local_paths() {
        let gl = HostingRemote::parse("ssh://git@gitlab.example.com:22/team/sub/app.git")
            .expect("gitlab");
        assert_eq!(gl.kind, HostingKind::GitLab);
        assert_eq!(
            gl.commit_url("deadbeef"),
            "https://gitlab.example.com/team/sub/app/-/commit/deadbeef"
        );
        assert_eq!(
            gl.branch_url("main"),
            "https://gitlab.example.com/team/sub/app/-/tree/main"
        );

        let gitee = HostingRemote::parse("https://gitee.com/org/proj.git").expect("gitee");
        assert_eq!(gitee.kind, HostingKind::Gitee);

        let bb = HostingRemote::parse("git@bitbucket.org:org/repo.git").expect("bb");
        assert_eq!(bb.kind, HostingKind::Bitbucket);

        assert!(HostingRemote::parse(r"D:\repos\local").is_none());
        assert!(HostingRemote::parse("/tmp/bare.git").is_none());
    }
}
